use super::{Ordering, PlatformError, CONSOLE_STOP};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub use crate::named_pipe::socket_path::data_dir;
fn home() -> io::Result<PathBuf> {
    std::env::home_dir().ok_or_else(|| io::Error::other("HOME unavailable"))
}
pub fn random_bytes<const N: usize>() -> Result<[u8; N], PlatformError> {
    let mut b = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}
pub fn atomic_rename(src: &Path, dst: &Path, replace: bool) -> io::Result<()> {
    if replace {
        fs::rename(src, dst)
    } else {
        fs::hard_link(src, dst)?;
        fs::remove_file(src)
    }
}
pub fn protect_user_path(p: &Path) -> Result<(), PlatformError> {
    let m = p.symlink_metadata()?;
    if m.is_symlink() {
        return Err(PlatformError::Invalid("symlink refused".into()));
    }
    fs::set_permissions(
        p,
        fs::Permissions::from_mode(if m.is_dir() { 0o700 } else { 0o600 }),
    )?;
    Ok(())
}
pub fn install_console_stop_handler() -> Result<(), PlatformError> {
    extern "C" fn stop(_: i32) {
        CONSOLE_STOP.store(true, Ordering::Relaxed);
    }
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    for sig in [2, 15] {
        // SIGINT/SIGTERM handler only stores to a lock-free atomic.
        if unsafe { signal(sig, stop) } == usize::MAX {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}
pub mod privilege {
    use super::*;
    pub fn current_user_sid() -> Result<String, PlatformError> {
        static UID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        if let Some(s) = UID.get() {
            return Ok(s.clone());
        }
        let out = Command::new("/usr/bin/id").arg("-u").output()?;
        let uid = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u32>()
            .map_err(|_| PlatformError::Invalid("invalid uid".into()))?;
        Ok(UID.get_or_init(|| uid.to_string()).clone())
    }
    pub fn try_is_elevated() -> Result<bool, PlatformError> {
        Ok(current_user_sid()? == "0")
    }
    pub fn is_elevated() -> bool {
        try_is_elevated().unwrap_or(false)
    }
    pub fn is_in_blocking_job() -> bool {
        false
    }
}
pub mod instance {
    use super::*;
    pub struct SingleInstanceGuard(File);
    pub struct ShowPanelSignal(PathBuf);
    fn path() -> io::Result<PathBuf> {
        Ok(data_dir()?.join("daemon.lock"))
    }
    impl SingleInstanceGuard {
        pub fn acquire() -> Result<Option<Self>, PlatformError> {
            use std::io::Write;
            fs::create_dir_all(data_dir()?)?;
            protect_user_path(&data_dir()?)?;
            let mut file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path()?)?;
            match file.try_lock() {
                Ok(()) => (),
                Err(fs::TryLockError::WouldBlock) => return Ok(None),
                Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            }
            file.set_len(0)?;
            writeln!(file, "{}", std::process::id())?;
            Ok(Some(Self(file)))
        }
        pub fn show_panel_signal(&self) -> Result<ShowPanelSignal, PlatformError> {
            Ok(ShowPanelSignal(data_dir()?.join("show.panel")))
        }
    }
    // Keep the lock inode stable across launches. Closing the fd releases the OS lock.
    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            let _ = self.0.set_len(0);
        }
    }
    impl ShowPanelSignal {
        pub fn notify() -> Result<(), PlatformError> {
            if fs::read_to_string(path()?)?.is_empty() {
                return Err(io::Error::other("daemon stopped").into());
            }
            fs::write(data_dir()?.join("show.panel"), [])?;
            Ok(())
        }
        pub fn poll(&self) -> Result<bool, PlatformError> {
            match fs::remove_file(&self.0) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e.into()),
            }
        }
    }
    impl Drop for ShowPanelSignal {
        fn drop(&mut self) {
            let _ = self.poll();
        }
    }
}
pub mod user_launch {
    use super::*;
    pub fn launch_unelevated(exe: &Path) -> Result<(), PlatformError> {
        let mut c = Command::new(exe).spawn()?;
        std::thread::spawn(move || c.wait());
        Ok(())
    }
    pub fn launch_elevated_self(_: &Path, _: Option<&str>) -> Result<(), PlatformError> {
        Err(PlatformError::Invalid(
            "macOS does not support Windows elevation".into(),
        ))
    }
}
pub mod tray {
    use super::*;
    #[derive(Clone, Copy, Debug)]
    pub enum TrayAction {
        OpenPanel,
        ScanCleaner,
        Quit,
    }
    pub fn run(
        _actions: std::sync::mpsc::Sender<TrayAction>,
        stop: impl Fn() -> bool,
    ) -> Result<(), PlatformError> {
        while !stop() {
            std::thread::sleep(Duration::from_millis(100))
        }
        Ok(())
    }
}
pub mod autostart {
    use super::*;
    const LABEL: &str = "com.koala973.jarvis-neural-ops";
    fn path() -> io::Result<PathBuf> {
        Ok(home()?
            .join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist")))
    }
    pub fn query_args() -> [&'static str; 3] {
        ["launchctl", "list", LABEL]
    }
    pub fn install_args(xml: &Path) -> Vec<std::ffi::OsString> {
        vec!["load".into(), xml.into()]
    }
    pub fn uninstall_args() -> [&'static str; 4] {
        ["/usr/bin/env", "/bin/launchctl", "remove", LABEL]
    }
    pub fn trigger_args() -> [&'static str; 3] {
        ["launchctl", "start", LABEL]
    }
    pub fn task_xml(exe: &Path, _: &str) -> Result<String, PlatformError> {
        let exe = exe
            .to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key><string>{LABEL}</string><key>ProgramArguments</key><array><string>{exe}</string><string>--autostart</string></array><key>RunAtLoad</key><true/></dict></plist>"#
        ))
    }
    pub fn is_autostart_task_installed() -> bool {
        path()
            .and_then(fs::read_to_string)
            .is_ok_and(|s| s.contains(LABEL))
    }
    fn ctl(op: &str) -> Result<(), PlatformError> {
        let domain = format!("gui/{}", privilege::current_user_sid()?);
        let mut cmd = Command::new("/bin/launchctl");
        cmd.arg(op);
        if op == "bootstrap" {
            cmd.arg(domain).arg(path()?);
        } else {
            cmd.arg(format!("{domain}/{LABEL}"));
        }
        if !cmd.status()?.success() {
            return Err(io::Error::other(format!("launchctl {op} failed")).into());
        }
        Ok(())
    }
    pub fn install_autostart_task(exe: &Path) -> Result<(), PlatformError> {
        let p = path()?;
        fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        use std::io::Write;
        let mut f = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(task_xml(exe, "")?.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, p)?;
        let _ = ctl("bootout");
        ctl("bootstrap")
    }
    pub fn uninstall_autostart_task() -> Result<(), PlatformError> {
        let _ = ctl("bootout");
        if path()?.try_exists()? {
            fs::remove_file(path()?)?
        }
        Ok(())
    }
    pub fn trigger_autostart_task() -> Result<(), PlatformError> {
        ctl("kickstart")
    }
}
