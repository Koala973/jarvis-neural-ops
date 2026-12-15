use crate::{registry, AuditError};
use std::{
    ffi::OsString,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::Command,
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::{
    Foundation::{CloseHandle, MAX_PATH},
    Globalization::{GetOEMCP, MultiByteToWideChar},
    Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS},
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK},
        Ndis::IfOperStatusUp,
    },
    System::{
        ProcessStatus::{EmptyWorkingSet, GetPerformanceInfo, PERFORMANCE_INFORMATION},
        SystemInformation::GetSystemDirectoryW,
        Threading::{
            OpenProcess, CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
        },
    },
    UI::Shell::{
        SHGetFolderPathW, CSIDL_COMMON_STARTUP, CSIDL_FLAG_DONT_VERIFY, CSIDL_STARTUP,
        SHGFP_TYPE_CURRENT,
    },
};

pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
pub const SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
pub const HIGH: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryTimerResolution(coarsest: *mut u32, finest: *mut u32, current: *mut u32) -> i32;
}

pub fn timer_resolution() -> Result<(u32, u32, u32), AuditError> {
    let (mut coarsest, mut finest, mut current) = (0, 0, 0);
    let status = unsafe { NtQueryTimerResolution(&mut coarsest, &mut finest, &mut current) };
    if status < 0 || finest == 0 || !(finest..=coarsest).contains(&current) {
        return Err(AuditError::System(format!(
            "NtQueryTimerResolution {status:#x} · {finest}/{current}/{coarsest}"
        )));
    }
    Ok((finest, current, coarsest))
}

pub fn primary_display() -> Option<(u32, u32, u32, u32)> {
    let mode = |index| {
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let ok = unsafe { EnumDisplaySettingsW(std::ptr::null(), index, &mut dm) };
        (ok != 0).then_some((dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency))
    };
    let (width, height, current) = mode(ENUM_CURRENT_SETTINGS)?;
    // 0 and 1 represent the hardware default, not a measured frequency.
    if width == 0 || height == 0 || current <= 1 {
        return None;
    }
    let highest = (0..2048)
        .map_while(mode)
        .filter(|&(w, h, hz)| w == width && h == height && hz > 1)
        .map(|(_, _, hz)| hz)
        .max()?;
    Some((width, height, current, highest.max(current)))
}

fn run(name: &str, args: &[&str]) -> Result<String, AuditError> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(AuditError::System("无法定位系统目录".into()));
    }
    let dir = PathBuf::from(OsString::from_wide(&buf[..n]));
    let output = Command::new(dir.join(name))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| AuditError::System(format!("{name}: {e}")))?;
    if !output.status.success() {
        return Err(AuditError::System(format!(
            "{name} {} 执行失败 ({})",
            args.join(" "),
            output.status
        )));
    }
    Ok(decode(&output.stdout, unsafe { GetOEMCP() }))
}

fn decode(bytes: &[u8], oem_code_page: u32) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    // Redirected powercfg output uses the OEM code page (936/GBK on Chinese Windows).
    let mut buf = vec![0u16; bytes.len()];
    let n = unsafe {
        MultiByteToWideChar(
            oem_code_page,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    String::from_utf16_lossy(&buf[..n as usize])
}

pub fn guid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn schemes(output: &str) -> impl Iterator<Item = &str> {
    output
        .split(|c: char| !c.is_ascii_hexdigit() && c != '-')
        .filter(|s| guid(s))
}

fn parse_active(output: &str) -> Result<(String, Option<&str>), AuditError> {
    for line in output.lines() {
        if let Some(id) = schemes(line).next() {
            let name = line
                .split_once(id)
                .and_then(|(_, tail)| tail.split_once('('))
                .and_then(|(_, rest)| rest.rsplit_once(')'))
                .map(|(name, _)| name.trim())
                .filter(|name| !name.is_empty() && !name.contains('\u{fffd}'));
            return Ok((id.to_ascii_lowercase(), name));
        }
    }
    Err(AuditError::System("未识别当前电源计划 GUID".into()))
}

pub fn active_plan() -> Result<(String, String), AuditError> {
    let output = run("powercfg.exe", &["/getactivescheme"])?;
    let (id, name) = parse_active(&output)?;
    let name = name
        .map(str::to_owned)
        .or_else(|| {
            let path =
                format!(r"HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\{id}");
            match registry::read(&path, "FriendlyName").ok()? {
                value @ (registry::Value::Sz(_) | registry::Value::ExpandSz(_)) => {
                    let name = value.display();
                    let name = name.trim();
                    // Built-in names can be indirect resource references such as @%SystemRoot%...
                    (!name.is_empty() && !name.starts_with('@')).then(|| name.to_owned())
                }
                _ => None,
            }
        })
        .unwrap_or_else(|| match id.as_str() {
            SAVER => "节能".into(),
            BALANCED => "平衡".into(),
            HIGH => "高性能".into(),
            ULTIMATE => "卓越性能".into(),
            _ => id.clone(),
        });
    Ok((id, name))
}

pub fn active() -> Result<String, AuditError> {
    active_plan().map(|(id, _)| id)
}

pub fn performance() -> Result<&'static str, AuditError> {
    let output = run("powercfg.exe", &["/list"])?;
    [HIGH, ULTIMATE]
        .into_iter()
        .find(|id| schemes(&output).any(|s| s.eq_ignore_ascii_case(id)))
        .ok_or_else(|| AuditError::System("系统没有可用的高性能或卓越性能计划".into()))
}

pub fn activate(id: &str) -> Result<(), AuditError> {
    if !guid(id) {
        return Err(AuditError::System("电源计划 GUID 无效".into()));
    }
    run("powercfg.exe", &["/setactive", id])?;
    if !active()?.eq_ignore_ascii_case(id) {
        return Err(AuditError::System("电源计划切换后校验失败".into()));
    }
    Ok(())
}

pub fn flush() -> Result<String, AuditError> {
    run("ipconfig.exe", &["/flushdns"])?;
    Ok("已刷新 DNS 解析缓存".into())
}

fn startup_file(name: &str) -> bool {
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "lnk"
            | "url"
            | "exe"
            | "com"
            | "bat"
            | "cmd"
            | "ps1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
    )
}

pub fn startup_files(common: bool) -> Result<Vec<String>, AuditError> {
    // Ask the shell for redirected folders as well. A missing folder is empty.
    let folder = if common {
        CSIDL_COMMON_STARTUP
    } else {
        CSIDL_STARTUP
    };
    let mut buf = [0u16; MAX_PATH as usize];
    let hr = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            (folder | CSIDL_FLAG_DONT_VERIFY) as i32,
            std::ptr::null_mut(),
            SHGFP_TYPE_CURRENT as u32,
            buf.as_mut_ptr(),
        )
    };
    if hr != 0 || buf[0] == 0 {
        return Err(AuditError::System(format!("无法定位启动目录 ({hr:#x})")));
    }
    let len = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
    let dir = PathBuf::from(OsString::from_wide(&buf[..len]));
    let error = |e| AuditError::System(format!("读取启动目录 {} 失败 ({e})", dir.display()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(error(e)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(error)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if startup_file(&name) && entry.file_type().map_err(error)?.is_file() {
            files.push(name);
        }
    }
    Ok(files)
}

pub fn processes() -> System {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    sys
}

const PROTECTED_PROCS: &[&str] = &[
    "system",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "svchost",
    "dwm",
    "explorer",
    "jarvis-daemon",
    "jarvis-ui",
    "cindy",
    "agy",
    "antigravity",
    "orca",
    "codex",
    "codex-windows-sandbox-service",
    "claude",
    "vgc",
    "vgtray",
    "sguard64",
    "sguardsvc64",
    "easyanticheat",
    "easyanticheat_eos",
    "beservice",
];

pub fn is_trim_protected(pid: u32, name: &str) -> bool {
    if pid <= 4 || pid == std::process::id() {
        return true;
    }
    let lower = name.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    PROTECTED_PROCS.contains(&stem)
}

pub fn trim() -> Result<String, AuditError> {
    let mut sys = processes();
    sys.refresh_memory();
    let before = sys.available_memory();
    let mut trimmed = 0;
    for (pid, proc_info) in sys.processes() {
        if is_trim_protected(pid.as_u32(), &proc_info.name().to_string_lossy()) {
            continue;
        }
        unsafe {
            let handle = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                0,
                pid.as_u32(),
            );
            if !handle.is_null() {
                trimmed += usize::from(EmptyWorkingSet(handle) != 0);
                CloseHandle(handle);
            }
        }
    }
    if trimmed == 0 {
        return Err(AuditError::System("没有可清理的进程工作集".into()));
    }
    sys.refresh_memory();
    Ok(format!(
        "已清理 {trimmed} 个进程工作集，可用内存从 {} MiB 变为 {} MiB",
        before >> 20,
        sys.available_memory() >> 20
    ))
}

pub fn performance_info() -> std::io::Result<PERFORMANCE_INFORMATION> {
    unsafe {
        let mut p = std::mem::zeroed();
        if GetPerformanceInfo(
            &mut p,
            std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(p)
    }
}

pub fn interfaces() -> std::io::Result<usize> {
    unsafe {
        let mut table = std::ptr::null_mut();
        let code = GetIfTable2(&mut table);
        if code != 0 {
            return Err(std::io::Error::from_raw_os_error(code as i32));
        }
        // GetIfTable2 allocates NumEntries consecutive rows following the count.
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table)
                .cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let n = rows
            .iter()
            .filter(|r| r.OperStatus == IfOperStatusUp && r.Type != IF_TYPE_SOFTWARE_LOOPBACK)
            .count();
        FreeMibTable(table.cast());
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_folder_includes_shortcuts_and_scripts_but_skips_metadata() {
        for name in ["应用.LNK", "run.cmd", "start.vbs", "launch.PS1", "app.exe"] {
            assert!(startup_file(name));
        }
        for name in [
            "Desktop.ini",
            "desktop.ini",
            "Thumbs.db",
            "readme.txt",
            "no_extension",
        ] {
            assert!(!startup_file(name));
        }
    }

    #[test]
    fn real_timer_bounds() {
        let (finest, current, coarsest) = timer_resolution().unwrap();
        assert!(0 < finest && finest <= current && current <= coarsest);
    }
    #[test]
    fn trim_protects_host_agents_and_self() {
        assert!(is_trim_protected(std::process::id(), "anything.exe"));
        for name in [
            "Cindy.exe",
            "agy.exe",
            "Antigravity.exe",
            "codex.exe",
            "claude.exe",
            "orca.exe",
            "jarvis-daemon.exe",
            "jarvis-ui.exe",
            "explorer.exe",
        ] {
            assert!(is_trim_protected(12345, name), "must exempt {name}");
        }
        assert!(!is_trim_protected(12345, "notepad.exe"));
    }
    #[test]
    fn localized_powercfg() {
        let output = format!("电源方案 GUID: {BALANCED} (平衡) *\r\nPower Scheme GUID: {{{HIGH}}}");
        assert_eq!(schemes(&output).collect::<Vec<_>>(), [BALANCED, HIGH]);
        assert!(schemes("GUID: ???").next().is_none());
        assert!(!guid(&format!("{HIGH} /delete")));
        assert!(!guid(&HIGH.replace('-', "a")));
    }

    #[test]
    fn active_name_preserves_case_nested_parentheses_and_chinese() {
        let custom = "01234567-89ab-cdef-0123-456789abcdef";
        let output = format!(
            "电源方案 GUID: {{{}}}  (三角洲优化 · 卓越性能 (AC)) *\r\n",
            custom.to_ascii_uppercase()
        );
        let text = decode(output.as_bytes(), 936);
        assert_eq!(
            parse_active(&text).unwrap(),
            (custom.into(), Some("三角洲优化 · 卓越性能 (AC)"))
        );
        let mut gbk = format!("Power Scheme GUID: {custom} (").into_bytes();
        gbk.extend_from_slice(b"\xb8\xdf\xd0\xd4\xc4\xdc)");
        assert_eq!(parse_active(&decode(&gbk, 936)).unwrap().1, Some("高性能"));
        assert_eq!(parse_active(&format!("{custom} ()")).unwrap().1, None);
        assert!(parse_active("no plan").is_err());
    }
}
