use crate::{
    executor,
    registry_clean::{local, now_ms},
    registry_io::{wide, Key},
    safety, CleanerEngine, CleanerError, RegistryBackup,
};
use jarvis_protocol::{
    AppLeftoverCleanResult as ResultStats, AppLeftoverItem as Item, AppLeftoverReport,
    CleanDeleteMode as Mode, InstalledAppEntry as App, InstalledAppsReport,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env, fs, io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::LocalFree, System::SystemInformation::GetSystemDirectoryW,
    UI::Shell::CommandLineToArgvW,
};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const WOW: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
pub(crate) fn uninstall_roots() -> [(&'static str, &'static str, &'static str); 4] {
    [
        ("hklm64", "HKLM", UNINSTALL),
        ("hklm32", "HKLM", WOW),
        ("hkcu", "HKCU", UNINSTALL),
        ("hkcu32", "HKCU", WOW),
    ]
}

pub(crate) fn protected(text: &str) -> bool {
    let s = text
        .to_lowercase()
        .replace(['®', '™'], "")
        .replace("(r)", "")
        .replace("(tm)", "");
    [
        "visual c++",
        "vc++",
        ".net",
        "windows sdk",
        "windows software development kit",
        "microsoft edge",
        "webview2",
        "windows security",
        "defender",
        "nvidia",
        "amd software",
        "radeon",
        "chipset",
        "realtek",
        "cindy",
        "jarvis",
        "antigravity",
        "orca",
        "codex",
        "claude",
    ]
    .iter()
    .any(|x| s.contains(x))
        || (s.contains("intel") && (s.contains("graphic") || s.contains("显卡")))
        || s.split(|c: char| !c.is_alphanumeric())
            .any(|word| matches!(word, "git" | "edge" | "dotnet" | "msedge"))
}
fn blocked(s: &str) -> CleanerError {
    CleanerError::BlockedPath(s.into())
}
fn ensure_allowed(app: &App) -> Result<(), CleanerError> {
    if app.is_protected || protected(&app.name) {
        return Err(blocked(&app.name));
    }
    Ok(())
}
fn read_app(prefix: &str, hive: &str, path: &str, sub: &str, key: &Key) -> Option<App> {
    if key.number("SystemComponent").ok()? == 1 {
        return None;
    }
    let name = key.string("DisplayName").ok()?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let get = |n| key.string(n).unwrap_or_default();
    let publisher = get("Publisher");
    let install_location = get("InstallLocation");
    let uninstall_string = get("UninstallString");
    let is_protected = [&name, &publisher, &install_location, &uninstall_string, sub]
        .iter()
        .any(|s| protected(s))
        || !matches!(key.number("NoRemove"), Ok(0));
    Some(App {
        id: format!("{prefix}:{sub}"),
        name,
        publisher,
        version: get("DisplayVersion"),
        install_location,
        estimated_size_kb: key.number("EstimatedSize").unwrap_or(0) as u64,
        uninstall_string,
        quiet_uninstall_string: get("QuietUninstallString"),
        registry_hive: hive.into(),
        registry_key: format!(r"{path}\{sub}"),
        is_protected,
        protected_reason: is_protected.then(|| "系统组件、驱动、受保护软件或禁止卸载项".into()),
    })
}
fn installed() -> BTreeMap<String, App> {
    let mut apps = BTreeMap::new();
    for (prefix, hive, path) in uninstall_roots() {
        let Ok(root) = Key::open(hive, path) else {
            continue;
        };
        let Ok(names) = root.names(false) else {
            continue;
        };
        for sub in names {
            if let Some(app) = root
                .sub(&sub)
                .ok()
                .and_then(|k| read_app(prefix, hive, path, &sub, &k))
            {
                let prior = apps
                    .entry(app.name.to_lowercase())
                    .or_insert_with(|| app.clone());
                if app.is_protected {
                    *prior = app
                }
            }
        }
    }
    apps
}
fn argv(cmd: &str) -> Option<Vec<String>> {
    if cmd.is_empty()
        || cmd.contains(['\0', '\r', '\n'])
        || !cmd.matches('"').count().is_multiple_of(2)
    {
        return None;
    }
    let mut count = 0;
    // CommandLineToArgvW allocates one block for the array and all strings.
    unsafe {
        let ptr = CommandLineToArgvW(wide(cmd).as_ptr(), &mut count);
        if ptr.is_null() {
            return None;
        }
        let result = std::slice::from_raw_parts(ptr, count as usize)
            .iter()
            .map(|p| {
                let mut len = 0;
                while *p.add(len) != 0 {
                    len += 1
                }
                String::from_utf16(std::slice::from_raw_parts(*p, len)).ok()
            })
            .collect();
        LocalFree(ptr.cast());
        result
    }
}
fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 260) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16(&buf[..n]).ok()?))
}
fn guid(s: &str) -> bool {
    s.len() == 38
        && s.bytes().enumerate().all(|(i, b)| match i {
            0 => b == b'{',
            37 => b == b'}',
            9 | 14 | 19 | 24 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}
struct Launch {
    exe: PathBuf,
    args: Vec<String>,
    command: String,
}
fn parse_uninstall(cmd: &str) -> Option<Launch> {
    let command = cmd.trim();
    let mut args = argv(command)?;
    let program = args.first()?.to_lowercase();
    let original = args.remove(0);
    let sys = system_dir()?;
    let msi = sys.join("msiexec.exe");
    if matches!(program.as_str(), "msiexec" | "msiexec.exe") || program == safety::path_key(&msi) {
        let flag = args.first()?.get(..2)?.to_ascii_lowercase();
        if !matches!(flag.as_str(), "/x" | "/i") {
            return None;
        }
        let code = match args.as_slice() {
            [arg] => arg.get(2..)?,
            [arg, code] if arg.len() == 2 => code,
            _ => return None,
        };
        if !guid(code) {
            return None;
        }
        return Some(Launch {
            command: format!(r#""{}" /X {code}"#, msi.display()),
            exe: msi,
            args: vec!["/X".into(), code.into()],
        });
    }
    let exe = local(&original)?;
    if !program.ends_with(".exe")
        || program.starts_with(&safety::path_key(sys.parent()?))
        || matches!(
            Path::new(&program).file_stem()?.to_str()?,
            "cmd"
                | "powershell"
                | "pwsh"
                | "rundll32"
                | "mshta"
                | "cscript"
                | "wscript"
                | "reg"
                | "regsvr32"
                | "explorer"
                | "msiexec"
                | "conhost"
                | "wmic"
                | "schtasks"
                | "bash"
                | "wsl"
        )
    {
        return None;
    }
    Some(Launch {
        exe,
        args,
        command: command.into(),
    })
}

// Never give user-writable uninstall strings the daemon's elevated token.
fn launch(plan: Launch) -> Result<(), CleanerError> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Security::{
            GetTokenInformation, TokenElevation, TokenLinkedToken, TOKEN_ELEVATION,
            TOKEN_LINKED_TOKEN, TOKEN_QUERY,
        },
        System::Threading::{
            CreateProcessWithTokenW, GetCurrentProcess, OpenProcessToken, PROCESS_INFORMATION,
            STARTUPINFOW,
        },
    };
    let checked = safety::inspect(&plan.exe).map_err(|_| blocked("卸载程序路径无法验证"))?;
    if !checked.metadata.is_file() || safety::path_key(&checked.path) != safety::path_key(&plan.exe)
    {
        return Err(blocked("卸载程序路径不匹配"));
    }
    let dir = plan.exe.parent().ok_or_else(|| blocked("卸载目录"))?;
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let current = OwnedHandle::from_raw_handle(token);
        let mut elevation: TOKEN_ELEVATION = zeroed();
        let mut len = 0;
        if GetTokenInformation(
            current.as_raw_handle(),
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        if elevation.TokenIsElevated == 0 {
            std::process::Command::new(&plan.exe)
                .args(plan.args)
                .current_dir(dir)
                .spawn()?;
            return Ok(());
        }
        let mut linked: TOKEN_LINKED_TOKEN = zeroed();
        if GetTokenInformation(
            current.as_raw_handle(),
            TokenLinkedToken,
            (&mut linked as *mut TOKEN_LINKED_TOKEN).cast(),
            size_of::<TOKEN_LINKED_TOKEN>() as u32,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let limited = OwnedHandle::from_raw_handle(linked.LinkedToken);
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..zeroed()
        };
        let mut child: PROCESS_INFORMATION = zeroed();
        if CreateProcessWithTokenW(
            limited.as_raw_handle(),
            0,
            wide(&plan.exe.to_string_lossy()).as_ptr(),
            wide(&plan.command).as_mut_ptr(),
            0,
            null(),
            wide(&dir.to_string_lossy()).as_ptr(),
            &startup,
            &mut child,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let _process = OwnedHandle::from_raw_handle(child.hProcess);
        let _thread = OwnedHandle::from_raw_handle(child.hThread);
    }
    Ok(())
}
type Scans = HashMap<String, (App, Vec<Item>)>;
// Official uninstallers can remove their own key before a follow-up scan.
static LAUNCHED: LazyLock<Mutex<HashMap<String, App>>> = LazyLock::new(Default::default);
static SCANNED: LazyLock<Mutex<Scans>> = LazyLock::new(Default::default);

impl CleanerEngine {
    pub fn list_installed_apps() -> InstalledAppsReport {
        let start = Instant::now();
        let apps = installed().into_values().collect();
        InstalledAppsReport {
            generated_at_ms: now_ms(),
            duration_ms: start.elapsed().as_millis() as u64,
            apps,
        }
    }
    pub fn launch_app_uninstaller(id: &str) -> Result<String, CleanerError> {
        let app = installed()
            .into_values()
            .find(|a| a.id == id)
            .ok_or_else(|| blocked(id))?;
        ensure_allowed(&app)?;
        let plan = parse_uninstall(&app.uninstall_string)
            .ok_or_else(|| blocked("无法验证官方卸载命令"))?;
        launch(plan)?;
        let message = format!(
            "已启动 {} 的官方卸载程序，请完成卸载后再扫描残留。",
            app.name
        );
        LAUNCHED.lock().unwrap().insert(id.into(), app);
        Ok(message)
    }
}

fn precise(name: &str) -> bool {
    let lower = name.to_lowercase();
    name == name.trim()
        && name.chars().filter(|c| c.is_alphanumeric()).count() >= 4
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains(['\\', '/', ':', '\0', '*', '?', '"', '<', '>', '|', '%', '~'])
        && !protected(name)
        && !safety::sensitive(&lower)
        && !lower.contains("microsoft")
        && !lower.contains("windows")
        && !matches!(
            lower.as_str(),
            "common"
                | "common files"
                | "system"
                | "system32"
                | "adobe"
                | "intel"
                | "nvidia"
                | "temp"
                | "data"
                | "cache"
                | "app"
                | "apps"
                | "bin"
                | "lib"
                | "program"
                | "programs"
                | "policies"
                | "classes"
                | "clsid"
                | "interface"
                | "typelib"
                | "app paths"
                | "uninstall"
                | "startup"
                | "software"
                | "users"
                | "appdata"
                | "programdata"
                | "local"
                | "roaming"
                | "packages"
                | "public"
                | "desktop"
                | "documents"
                | "downloads"
                | "default"
                | "start menu"
                | "credentials"
                | "wow6432node"
                | "clients"
                | "registeredapplications"
                | "mozilla"
                | "google"
                | "apple"
                | "drivers"
                | "package cache"
                | "environment"
                | "application data"
                | "fonts"
                | "installshield installation information"
        )
}
fn trusted_root(var: &str) -> Option<PathBuf> {
    let base = local(&env::var(var).ok()?)?;
    let leaf = base.file_name()?.to_str()?.to_lowercase();
    match var {
        "APPDATA" | "LOCALAPPDATA" => {
            let profile = local(&env::var("USERPROFILE").ok()?)?;
            let expected =
                profile
                    .join("AppData")
                    .join(if var == "APPDATA" { "Roaming" } else { "Local" });
            if safety::path_key(&expected) != safety::path_key(&base) {
                return None;
            }
        }
        "PROGRAMDATA" if leaf == "programdata" && base.parent()?.parent().is_none() => (),
        "ProgramFiles" | "ProgramFiles(x86)" | "ProgramW6432"
            if matches!(leaf.as_str(), "program files" | "program files (x86)")
                && base.parent()?.parent().is_none() => {}
        _ => return None,
    }
    Some(base)
}
fn roots() -> Vec<(PathBuf, bool)> {
    let mut paths = vec![];
    for (var, admin) in [
        ("APPDATA", false),
        ("LOCALAPPDATA", false),
        ("PROGRAMDATA", true),
    ] {
        let Some(base) = trusted_root(var) else {
            continue;
        };
        paths.push((base.clone(), admin));
        if var != "LOCALAPPDATA" {
            paths.push((base.join(r"Microsoft\Windows\Start Menu\Programs"), admin))
        }
    }
    paths
}
fn install_dir(app: &App) -> Option<(PathBuf, bool)> {
    let path = local(app.install_location.trim().trim_matches('"'))?;
    let leaf = path.file_name()?.to_str()?;
    if !precise(leaf) || !leaf.eq_ignore_ascii_case(&app.name) {
        return None;
    }
    let parent = path.parent()?;
    for (var, admin) in [
        ("ProgramFiles", true),
        ("ProgramFiles(x86)", true),
        ("ProgramW6432", true),
        ("LOCALAPPDATA", false),
    ] {
        let Some(mut base) = trusted_root(var) else {
            continue;
        };
        if !admin {
            base.push("Programs")
        }
        if safety::path_key(parent) == safety::path_key(&base)
            || (precise(&app.publisher)
                && safety::path_key(parent) == safety::path_key(&base.join(&app.publisher)))
        {
            return Some((path, admin));
        }
    }
    None
}
fn inspect(path: &Path) -> Result<safety::InspectedPath, CleanerError> {
    let reject = || blocked(&path.to_string_lossy());
    let seen = safety::inspect(path).map_err(|_| reject())?;
    if safety::path_key(&seen.path) != safety::path_key(path) {
        return Err(reject());
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(reject)?
        .to_lowercase();
    if safety::sensitive(&name)
        || protected(&name)
        || matches!(name.as_str(), "windows" | "users" | "appdata" | "system32")
    {
        return Err(reject());
    }
    Ok(seen)
}
// Pin ancestors throughout each operation. Recurse only through checked
// children, and remove directories non-recursively after releasing their pin.
fn visit(
    path: &Path,
    depth: usize,
    mode: Mode,
    stats: &mut ResultStats,
) -> Result<(), CleanerError> {
    if depth > 64 {
        return Err(blocked("残留目录过深"));
    }
    let seen = inspect(path)?;
    if seen.metadata.is_file() {
        match mode {
            Mode::DryRun => (),
            Mode::RecycleBin => executor::recycle_file(path)?,
            Mode::Permanent => fs::remove_file(path)?,
        }
        stats.freed_bytes = stats.freed_bytes.saturating_add(seen.metadata.len());
        stats.deleted_files += 1;
    } else if seen.metadata.is_dir() {
        for child in fs::read_dir(path)? {
            visit(&child?.path(), depth + 1, mode, stats)?
        }
        if mode != Mode::DryRun {
            seen.remove_empty()?;
        }
        stats.deleted_dirs += 1;
    } else {
        return Err(blocked(&path.to_string_lossy()));
    }
    Ok(())
}
fn empty() -> ResultStats {
    ResultStats {
        deleted_files: 0,
        deleted_dirs: 0,
        deleted_registry_keys: 0,
        freed_bytes: 0,
        skipped_count: 0,
        ledger_entry_ids: vec![],
        errors: vec![],
    }
}
fn file_candidates(app: &App) -> Vec<(PathBuf, bool)> {
    let mut paths: Vec<_> = roots()
        .into_iter()
        .map(|(p, a)| (p.join(&app.name), a))
        .collect();
    paths.extend(install_dir(app));
    paths
}
fn registry_candidates(app: &App) -> Vec<(String, String)> {
    let mut keys = vec![];
    for hive in ["HKCU", "HKLM"] {
        let path = format!(r"Software\{}", app.name);
        if Key::open(hive, &path).is_ok() {
            keys.push((hive.into(), path))
        }
    }
    if Key::open(&app.registry_hive, &app.registry_key).is_ok() {
        keys.push((app.registry_hive.clone(), app.registry_key.clone()))
    }
    keys
}
fn validate_current(app: &App) -> Result<(), CleanerError> {
    ensure_allowed(app)?;
    if !precise(&app.name) {
        return Err(blocked(&app.name));
    }
    match installed().get(&app.name.to_lowercase()) {
        Some(current) if current == app => Ok(()),
        None if matches!(Key::open(&app.registry_hive,&app.registry_key),Err(e) if e.kind()==io::ErrorKind::NotFound) => {
            Ok(())
        }
        _ => Err(blocked("软件信息已变化，请重新扫描")),
    }
}
impl CleanerEngine {
    pub fn scan_app_leftovers(id: &str) -> Result<AppLeftoverReport, CleanerError> {
        let start = Instant::now();
        let app = installed()
            .into_values()
            .find(|a| a.id == id)
            .or_else(|| LAUNCHED.lock().unwrap().get(id).cloned())
            .ok_or_else(|| blocked(id))?;
        validate_current(&app)?;
        let mut items = vec![];
        let mut total = 0u64;
        for (path, admin) in file_candidates(&app) {
            let Ok(seen) = inspect(&path) else { continue };
            let mut stats = empty();
            if visit(&path, 0, Mode::DryRun, &mut stats).is_err() {
                continue;
            }
            total = total.saturating_add(stats.freed_bytes);
            items.push(Item {
                kind: if seen.metadata.is_dir() {
                    "dir"
                } else {
                    "file"
                }
                .into(),
                path: path.to_string_lossy().into_owned(),
                size_bytes: stats.freed_bytes,
                reason: "软件同名数据或安装目录，请确认已完成卸载".into(),
                requires_admin: admin,
            });
        }
        for (hive, path) in registry_candidates(&app) {
            items.push(Item {
                kind: "registry".into(),
                path: format!(r"{hive}\{path}"),
                size_bytes: 0,
                reason: "软件同名注册表项或卸载信息".into(),
                requires_admin: hive == "HKLM",
            });
        }
        SCANNED
            .lock()
            .unwrap()
            .insert(app.name.clone(), (app.clone(), items.clone()));
        Ok(AppLeftoverReport {
            app_id: id.into(),
            app_name: app.name,
            duration_ms: start.elapsed().as_millis() as u64,
            items,
            total_file_bytes: total,
        })
    }
    pub fn clean_app_leftovers(
        name: &str,
        files: &[String],
        keys: &[String],
        mode: Mode,
        mut record: impl FnMut(&RegistryBackup) -> Result<String, String>,
    ) -> Result<ResultStats, CleanerError> {
        let (app, items) = SCANNED
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .ok_or_else(|| blocked("请先扫描软件残留"))?;
        validate_current(&app)?;
        let mut stats = empty();
        let mut selected = HashSet::new();
        let roots = file_candidates(&app);
        let allowed = registry_candidates(&app);
        for (is_key, list) in [(false, files), (true, keys)] {
            for target in list {
                if !selected.insert(target) {
                    stats.skipped_count += 1;
                    continue;
                }
                let mut clean = || -> Result<(), CleanerError> {
                    let item = items
                        .iter()
                        .find(|i| i.path == *target && (i.kind == "registry") == is_key)
                        .ok_or_else(|| blocked(target))?;
                    if is_key {
                        let (hive, path) = allowed
                            .iter()
                            .find(|(h, p)| format!(r"{h}\{p}") == *target)
                            .ok_or_else(|| blocked(target))?;
                        let backup = RegistryBackup::capture(hive, path, None)?;
                        validate_current(&app)?;
                        if mode != Mode::DryRun {
                            backup.delete(&mut record, &mut stats.ledger_entry_ids)?
                        }
                        stats.deleted_registry_keys += 1;
                    } else {
                        let (path, _) = roots
                            .iter()
                            .find(|(p, _)| p.to_str() == Some(target))
                            .ok_or_else(|| blocked(target))?;
                        let mut preview = empty();
                        visit(path, 0, Mode::DryRun, &mut preview)?;
                        if preview.freed_bytes != item.size_bytes
                            || (preview.deleted_dirs > 0) != (item.kind == "dir")
                        {
                            return Err(blocked(target));
                        }
                        visit(path, 0, mode, &mut stats)?;
                    }
                    Ok(())
                };
                if let Err(e) = clean() {
                    stats.skipped_count += 1;
                    stats.errors.push(format!("{target}: {e}"))
                }
            }
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str) -> App {
        App {
            id: String::new(),
            name: name.into(),
            publisher: String::new(),
            version: String::new(),
            install_location: String::new(),
            estimated_size_kb: 0,
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            registry_hive: "HKCU".into(),
            registry_key: String::new(),
            is_protected: false,
            protected_reason: None,
        }
    }
    #[test]
    fn protects_hosts_and_runtimes() {
        for name in [
            "Microsoft Visual C++ 2022",
            "Microsoft .NET",
            "Windows SDK",
            "Edge",
            "Microsoft WebView2",
            "Windows Security",
            "Windows Defender",
            "NVIDIA Graphics Driver",
            "AMD Software",
            "Intel(R) UHD Graphics",
            "Chipset",
            "Realtek",
            "Cindy",
            "Jarvis.D",
            "Antigravity",
            "Orca",
            "Codex",
            "Claude",
            "Git version 2",
        ] {
            assert!(ensure_allowed(&app(name)).is_err(), "{name}");
        }
        assert!(ensure_allowed(&app("SamplePlayer")).is_ok())
    }
    #[test]
    fn direct_commands_only() {
        for cmd in [
            "cmd /c erase",
            r"C:\Windows\System32\cmd.exe /c anything",
            r"C:\Tools\cmd.exe /c foo",
            "msiexec /x {bad}",
            r"\\server\foo.exe",
            r"C:\Tools\bad.bat",
            "msiexec /x {11223344-1234-1234-1234-1234567890ab} & foo",
        ] {
            assert!(parse_uninstall(cmd).is_none(), "{cmd}");
        }
        let plan = parse_uninstall("msiexec.exe /X{11223344-1234-1234-1234-1234567890ab}").unwrap();
        assert_eq!(plan.exe, system_dir().unwrap().join("msiexec.exe"));
        let plan =
            parse_uninstall(r#""C:\Program Files\Sample\remove.exe" /uninstall "with space""#)
                .unwrap();
        assert_eq!(plan.args, ["/uninstall", "with space"]);
    }
    #[test]
    fn reject_shared_names_and_roots() {
        for name in [
            "app",
            "bin",
            "common",
            "Cache",
            "DATA",
            "Policies",
            "Classes",
            "System",
            "Jarvis",
            "..\\path",
            ".ssh",
            "Program Files",
            "Microsoft",
        ] {
            assert!(!precise(name), "{name}")
        }
        let mut item = app("SamplePlayer");
        for path in [
            r"C:\",
            r"C:\Program Files",
            r"C:\Windows",
            r"C:\Users",
            r"C:\Users\Other\AppData\Local\SamplePlayer",
            r"C:\Program Files\Other",
        ] {
            item.install_location = path.to_string();
            assert!(install_dir(&item).is_none());
        }
        assert!(CleanerEngine::clean_app_leftovers(
            "Unscanned",
            &["C:\\".into()],
            &[],
            Mode::Permanent,
            |_| panic!()
        )
        .is_err());
    }
    #[test]
    fn post_uninstall_cleanup_only_accepts_scanned_targets() {
        let name = format!("CleanupFixture-{}-{}", std::process::id(), now_ms());
        let mut fixture = app(&name);
        fixture.id = format!("hkcu:{name}");
        fixture.registry_key = format!(r"{UNINSTALL}\{name}");
        let id = fixture.id.clone();
        LAUNCHED.lock().unwrap().insert(id.clone(), fixture);
        let path = trusted_root("LOCALAPPDATA").unwrap().join(&name);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("test.dat"), b"fixture").unwrap();
        let report = CleanerEngine::scan_app_leftovers(&id).unwrap();
        let target = path.to_str().unwrap().to_owned();
        assert!(report.items.iter().any(|item| item.path == target));
        let preview = CleanerEngine::clean_app_leftovers(
            &name,
            &[target.clone(), r"C:\Program Files".into()],
            &[r"HKCU\Software\Microsoft".into()],
            Mode::DryRun,
            |_| panic!(),
        )
        .unwrap();
        assert_eq!(
            (
                preview.skipped_count,
                preview.deleted_files,
                preview.freed_bytes
            ),
            (2, 1, 7)
        );
        assert!(path.exists());
        let result = CleanerEngine::clean_app_leftovers(
            &name,
            &[target],
            &[],
            Mode::Permanent,
            |_| panic!(),
        )
        .unwrap();
        assert_eq!((result.deleted_dirs, result.deleted_files), (1, 1));
        assert!(!path.exists());
        SCANNED.lock().unwrap().remove(&name);
        LAUNCHED.lock().unwrap().remove(&id);
    }
    #[test]
    fn temporary_tree_preview_and_remove() {
        let canonical = fs::canonicalize(env::temp_dir()).unwrap_or_else(|_| env::temp_dir());
        let base = safety::absolute_path(&canonical).unwrap_or(canonical);
        let root = base.join(format!("SamplePlayer-{}-{}", std::process::id(), now_ms()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join(".ssh")).unwrap();
        assert!(visit(&root, 0, Mode::DryRun, &mut empty()).is_err());
        fs::remove_dir(root.join(".ssh")).unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("sub/file"), b"content").unwrap();
        let mut preview = empty();
        visit(&root, 0, Mode::DryRun, &mut preview).unwrap();
        assert!(root.join("sub/file").exists());
        let mut actual = empty();
        visit(&root, 0, Mode::Permanent, &mut actual).unwrap();
        assert_eq!(actual, preview);
        assert_eq!(
            (
                actual.deleted_dirs,
                actual.deleted_files,
                actual.freed_bytes
            ),
            (2, 1, 7)
        );
        assert!(!root.exists())
    }
}
