use super::{incident, source, CrashError, CrashIncident, CrashSourceStatus};
use jarvis_protocol::CrashModuleCandidate;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        fs::{FileExt, MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
};
use windows_sys::{
    core::w,
    Win32::{Storage::FileSystem::*, System::Registry::*},
};

type Result<T> = std::result::Result<T, CrashError>;
fn invalid() -> CrashError {
    CrashError::Invalid("不支持的转储格式、头部损坏或数据越界".into())
}
fn unsafe_path() -> CrashError {
    CrashError::Invalid("仅支持本地磁盘上的常规 .dmp 文件，拒绝重解析点和设备路径".into())
}

fn registry_dir(raw: &[u16], root: &str) -> Option<PathBuf> {
    // Expansion can leave bytes from the longer, unexpanded registry string after NUL.
    let end = raw.iter().position(|n| *n == 0).unwrap_or(raw.len());
    let dir = String::from_utf16(&raw[..end]).ok()?;
    (!dir.is_empty()).then(|| PathBuf::from(dir.replace("%SystemRoot%", root)))
}

fn configured_dir() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut buf = vec![0u16; 32768];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: RegGetValue expands REG_EXPAND_SZ and writes at most bytes into buf.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\CrashControl"),
            w!("MinidumpDir"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if rc == 0 {
        if let Some(dir) = registry_dir(&buf[..bytes as usize / 2], &root) {
            return dir;
        }
    }
    PathBuf::from(root).join("Minidump")
}

fn check_path(path: &Path, dir: bool) -> Result<()> {
    let mut parts = path.components();
    let Some(Component::Prefix(p)) = parts.next() else {
        return Err(unsafe_path());
    };
    let Prefix::Disk(letter) = p.kind() else {
        return Err(unsafe_path());
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(unsafe_path());
    }
    let root = [letter as u16, 58, 92, 0];
    // SAFETY: root is a nul-terminated drive root. Accept removable, fixed and RAM drives.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
        return Err(unsafe_path());
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(unsafe_path());
        };
        let name = name.to_string_lossy();
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().count() == 1
            && stem.ends_with([
                '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³',
            ]))
            || name.contains([':', '\0'])
            || name.ends_with([' ', '.'])
        {
            return Err(unsafe_path());
        }
    }
    for p in path
        .ancestors()
        .filter(|p| p.parent().is_some())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let meta = fs::symlink_metadata(p)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (p == path && meta.is_dir() != dir)
        {
            return Err(unsafe_path());
        }
    }
    Ok(())
}

fn is_dump(p: &Path) -> bool {
    p.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
}

fn open(path: &Path) -> Result<File> {
    if !is_dump(path) {
        return Err(unsafe_path());
    }
    check_path(path, false)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    let h = file.as_raw_handle();
    // SAFETY: file owns h for both calls. The final name is checked before reading any data.
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || unsafe { GetFileType(h) } != FILE_TYPE_DISK
    {
        return Err(unsafe_path());
    }
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    if n == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if n >= buf.len() {
        return Err(unsafe_path());
    }
    let actual = String::from_utf16_lossy(&buf[..n]);
    let expected = format!(r"\\?\{}", path.display().to_string().replace('/', r"\"));
    if !actual.eq_ignore_ascii_case(&expected) {
        return Err(unsafe_path());
    }
    Ok(file)
}

fn failure(name: &str, e: CrashError) -> CrashSourceStatus {
    match e {
        CrashError::Invalid(reason) => source(name, "unsupported", reason),
        CrashError::Io(e) => match e.kind() {
            io::ErrorKind::PermissionDenied => source(
                name,
                "denied",
                "普通用户可能可列目录但无法读取内核转储。可提权重启程序或导入已复制的转储副本。",
            ),
            io::ErrorKind::NotFound => source(name, "absent", "未找到转储目录或文件"),
            _ => source(
                name,
                "error",
                format!("读取转储失败，系统错误码 {:?}", e.raw_os_error()),
            ),
        },
    }
}

fn read(path: &Path, now: u64) -> Result<CrashIncident> {
    let file = open(path)?;
    let mut i = parse(&file, now)?;
    if i.occurred_at_ms == 0 {
        i.occurred_at_ms = file
            .metadata()?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        i.time_range_label = "转储头时间不可用，文件修改时间仅供参考".into();
    }
    i.dump_path = Some(path.to_string_lossy().into_owned());
    Ok(i)
}

fn scan(
    dir: &Path,
    now: u64,
    age: u64,
    out: &mut Vec<CrashIncident>,
    found: &mut usize,
) -> Result<CrashSourceStatus> {
    const NAME: &str = "minidump_dir";
    check_path(dir, true)?;
    let mut errors = None;
    let mut files = std::collections::BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if is_dump(&entry.path()) && !entry.file_type()?.is_dir() {
            *found += 1;
            files.insert((
                entry.metadata().and_then(|m| m.modified()).ok(),
                entry.path(),
            ));
            if files.len() > 60 {
                files.pop_first();
            }
        }
    }
    let start = out.len();
    for (_, path) in files.into_iter().rev() {
        match read(&path, now) {
            Ok(mut i) if (now.saturating_sub(age)..=now).contains(&i.occurred_at_ms) => {
                i.id = format!("dump-{}-{}", i.occurred_at_ms, out.len());
                out.push(i)
            }
            Ok(_) => {}
            Err(e) => {
                let issue = failure(NAME, e);
                if errors.is_none() || issue.status == "denied" {
                    errors = Some(issue)
                }
            }
        }
    }
    let n = out.len() - start;
    let mut status =
        errors.unwrap_or_else(|| source(NAME, if n == 0 { "no_match" } else { "ok" }, ""));
    status.detail.push_str(&format!(
        "发现 {found} 个转储，最多解析最新 60 个，时间范围内可用 {n} 个。"
    ));
    Ok(status)
}

pub(super) fn collect(
    custom: Option<&str>,
    now: u64,
    age: u64,
    out: &mut Vec<CrashIncident>,
    sources: &mut Vec<CrashSourceStatus>,
) -> (String, usize) {
    let dir = configured_dir();
    let mut found = 0;
    sources
        .push(scan(&dir, now, age, out, &mut found).unwrap_or_else(|e| failure("minidump_dir", e)));
    if let Some(path) = custom.filter(|p| !p.trim().is_empty()) {
        sources.push(match read(Path::new(path), now) {
            Ok(mut i) => {
                i.id = format!("custom-{}", i.occurred_at_ms);
                i.source_channel = "custom_dump".into();
                if let Some(index) = out.iter().position(|j| {
                    j.dump_path
                        .as_deref()
                        .is_some_and(|p| p.eq_ignore_ascii_case(path))
                }) {
                    out[index] = i;
                } else {
                    out.push(i)
                }
                source("custom_dump", "ok", "已读取指定转储，不受回溯天数限制")
            }
            Err(e) => failure("custom_dump", e),
        })
    }
    (dir.display().to_string(), found)
}

// Bound both declared ranges and actual reads. Unknown streams are never loaded.
struct Reader<'a> {
    file: &'a File,
    len: u64,
    budget: usize,
}
impl Reader<'_> {
    fn range(&self, offset: u64, n: usize) -> Result<()> {
        offset
            .checked_add(n as u64)
            .filter(|end| *end <= self.len)
            .map(|_| ())
            .ok_or_else(invalid)
    }
    fn bytes(&mut self, offset: u64, n: usize) -> Result<Vec<u8>> {
        self.range(offset, n)?;
        self.budget = self.budget.checked_sub(n).ok_or_else(invalid)?;
        let mut buf = vec![0; n];
        let mut pos = 0;
        while pos < n {
            let got = self.file.seek_read(
                &mut buf[pos..],
                offset.checked_add(pos as u64).ok_or_else(invalid)?,
            )?;
            if got == 0 {
                return Err(invalid());
            }
            pos += got;
        }
        Ok(buf)
    }
}
fn word<const N: usize>(buf: &[u8], pos: usize) -> Result<[u8; N]> {
    buf.get(pos..)
        .and_then(|b| b.get(..N))
        .and_then(|b| b.try_into().ok())
        .ok_or_else(invalid)
}
fn u32at(b: &[u8], p: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(word(b, p)?))
}
fn u64at(b: &[u8], p: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(word(b, p)?))
}

pub(super) fn parse(file: &File, now: u64) -> Result<CrashIncident> {
    let mut r = Reader {
        file,
        len: file.metadata()?.len(),
        budget: 2 * 1024 * 1024,
    };
    let h = r.bytes(0, 32)?;
    if h.starts_with(b"PAGEDU64") {
        let b = r.bytes(0, 0x2000)?;
        let build = u32at(&b, 12)?;
        let code = u32at(&b, 0x38)?;
        if u32at(&b, 0x30)? != 0x8664
            || !matches!(u32at(&b, 0xf98)?, 1 | 2 | 4 | 5 | 6 | 7 | 8)
            || !(1..=65535).contains(&build)
            || code == 0
        {
            return Err(invalid());
        }
        let ms = (u64at(&b, 0xfa8)? / 10000)
            .checked_sub(11_644_473_600_000)
            .filter(|t| *t <= now)
            .unwrap_or(0);
        let mut i = incident(
            "bsod",
            ms,
            "minidump_dir",
            "PAGEDU64",
            None,
            "AMD64 内核转储头，未解析调用栈或驱动表",
        );
        i.build_version = Some(build.to_string());
        i.code_hex = Some(format!("0x{code:08X}"));
        for p in (0x40..0x60).step_by(8) {
            i.params_hex.push(format!("0x{:016X}", u64at(&b, p)?))
        }
        return Ok(i);
    }
    if !h.starts_with(b"MDMP") || u32at(&h, 4)? & 0xffff != 0xa793 {
        return Err(invalid());
    }
    let count = u32at(&h, 8)? as usize;
    let directory = u32at(&h, 12)? as u64;
    if !(1..=128).contains(&count) || directory < 32 {
        return Err(invalid());
    }
    let ms = u64::from(u32at(&h, 20)?) * 1000;
    let mut i = incident(
        "minidump",
        if ms <= now { ms } else { 0 },
        "minidump_dir",
        "MDMP",
        None,
        "用户态转储，未记录异常流",
    );
    let mut address = None;
    let mut modules = vec![];
    let mut seen = std::collections::HashSet::new();
    for d in r
        .bytes(directory, count.checked_mul(12).ok_or_else(invalid)?)?
        .as_chunks::<12>()
        .0
    {
        let kind = u32at(d, 0)?;
        let size = u32at(d, 4)? as usize;
        let offset = u32at(d, 8)? as u64;
        r.range(offset, size)?;
        if !matches!(kind, 4 | 6 | 7) {
            continue;
        }
        if !seen.insert(kind) || offset < 32 {
            return Err(invalid());
        }
        match kind {
            7 if size >= 16 => {
                i.build_version = Some(u32at(&r.bytes(offset, 16)?, 12)?.to_string())
            }
            6 if size >= 168 => {
                let b = r.bytes(offset, 168)?;
                let code = u32at(&b, 8)?;
                let addr = u64at(&b, 24)?;
                address = Some(addr);
                i.kind = "app_crash".into();
                i.summary = format!("用户态异常，异常地址 0x{addr:016X}，不代表系统停止码");
                i.code_hex = Some(format!("0x{code:08X}"));
                if code == 0xc0000005 {
                    i.code_name = Some("ACCESS_VIOLATION".into())
                }
                let n = u32at(&b, 32)? as usize;
                if n > 15 {
                    return Err(invalid());
                }
                for j in 0..n {
                    i.params_hex
                        .push(format!("0x{:016X}", u64at(&b, 40 + j * 8)?))
                }
            }
            4 if size >= 4 => {
                let n = u32at(&r.bytes(offset, 4)?, 0)? as usize;
                let bytes = n.checked_mul(108).ok_or_else(invalid)?;
                if n > 1024 || bytes > size - 4 {
                    return Err(invalid());
                }
                modules = r.bytes(offset + 4, bytes)?;
            }
            _ => return Err(invalid()),
        }
    }
    if seen.is_empty() {
        return Err(invalid());
    }
    for m in modules.as_chunks::<108>().0 {
        i.modules.push(module(&mut r, m, address)?);
    }
    i.modules
        .sort_by_key(|m| (!m.likely_culprit, !super::rules::anticheat(&m.name)));
    i.modules.truncate(32);
    Ok(i)
}

fn module(r: &mut Reader<'_>, m: &[u8], address: Option<u64>) -> Result<CrashModuleCandidate> {
    let base = u64at(m, 0)?;
    let size = u32at(m, 8)? as u64;
    let end = base.checked_add(size).ok_or_else(invalid)?;
    let likely_culprit = address.is_some_and(|a| (base..end).contains(&a));
    let rva = u32at(m, 20)? as u64;
    let n = u32at(&r.bytes(rva, 4)?, 0)? as usize;
    if rva < 32 || n == 0 || n > 4096 || n & 1 != 0 {
        return Err(invalid());
    }
    let wide = r
        .bytes(rva + 4, n)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    let name = String::from_utf16_lossy(&wide)
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim_end_matches('\0')
        .chars()
        .take(160)
        .collect();
    let version = if u32at(m, 24)? == 0xfeef04bd {
        let (a, b) = (u32at(m, 32)?, u32at(m, 36)?);
        Some(format!(
            "{}.{}.{}.{}",
            a >> 16,
            a & 65535,
            b >> 16,
            b & 65535
        ))
    } else {
        None
    };
    Ok(CrashModuleCandidate {
        name,
        base_hex: Some(format!("0x{base:016X}")),
        size_bytes: Some(size),
        version,
        likely_culprit,
        note: likely_culprit.then(|| "异常地址位于该模块内，仍需栈证据验证".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expanded_registry_string_ends_at_first_nul() {
        let value = "C:\\Windows\\Minidump\0p"
            .encode_utf16()
            .collect::<Vec<_>>();
        assert_eq!(
            registry_dir(&value, "").unwrap(),
            Path::new(r"C:\Windows\Minidump")
        );
    }
    #[test]
    fn access_denied_is_not_missing() {
        for (kind, status) in [
            (io::ErrorKind::PermissionDenied, "denied"),
            (io::ErrorKind::NotFound, "absent"),
        ] {
            assert_eq!(
                failure("minidump_dir", io::Error::from(kind).into()).status,
                status
            );
        }
    }
}
