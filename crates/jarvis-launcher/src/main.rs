#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::ptr;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::Duration;
#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::ShellExecuteW;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, SW_HIDE};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Locate `jarvis-daemon.exe` in portable `app/` layout first, then same-directory `dist/` layout.
#[cfg(windows)]
pub(crate) fn resolve_daemon_path(launcher_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        launcher_dir.join("app").join("jarvis-daemon.exe"),
        launcher_dir.join("jarvis-daemon.exe"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn is_process_running(image_name: &str) -> bool {
    let filter = format!("IMAGENAME eq {image_name}");
    Command::new("tasklist")
        .args(["/FI", &filter, "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .is_some_and(|out| {
            let text = String::from_utf8_lossy(&out.stdout);
            text.to_ascii_lowercase()
                .contains(&image_name.to_ascii_lowercase())
        })
}

#[cfg(windows)]
fn maybe_start_local_gateway() {
    let Ok(local_app_data) = std::env::var("LOCALAPPDATA") else {
        return;
    };
    let script = PathBuf::from(local_app_data)
        .join("JarvisGateway")
        .join("run-gateway.ps1");
    if !script.is_file() || is_process_running("jarvis-gateway.exe") {
        return;
    }
    let script_dir = script
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let _ = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script)
        .current_dir(script_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    thread::sleep(Duration::from_millis(550));
}

#[cfg(windows)]
fn shell_launch(verb: &str, exe: &Path, work_dir: &Path) -> bool {
    let verb_w = to_wide_null(OsStr::new(verb));
    let exe_w = to_wide_null(exe.as_os_str());
    let dir_w = to_wide_null(work_dir.as_os_str());
    let hinst = unsafe {
        ShellExecuteW(
            ptr::null_mut() as HWND,
            verb_w.as_ptr(),
            exe_w.as_ptr(),
            ptr::null(),
            dir_w.as_ptr(),
            SW_HIDE,
        )
    };
    (hinst as usize) > 32
}

#[cfg(windows)]
fn show_error(message: &str) {
    let title = to_wide_null(OsStr::new("JARVIS // NEURAL OPS"));
    let body = to_wide_null(OsStr::new(message));
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
fn main() {
    let Ok(self_exe) = std::env::current_exe() else {
        show_error("无法解析 Jarvis.exe 当前路径。");
        return;
    };
    let Some(launcher_dir) = self_exe.parent() else {
        show_error("无法定位 Jarvis 运行目录。");
        return;
    };
    let Some(daemon_exe) = resolve_daemon_path(launcher_dir) else {
        show_error(
            "未找到核心守护程序 jarvis-daemon.exe。\n请确保完整解压压缩包（保持 Jarvis.exe 与 app\\ 目录同级）。",
        );
        return;
    };
    let daemon_dir = daemon_exe.parent().unwrap_or(launcher_dir);

    maybe_start_local_gateway();

    // Default to elevated Admin launch; fall back gracefully to standard user if UAC is declined.
    if !shell_launch("runas", &daemon_exe, daemon_dir)
        && !shell_launch("open", &daemon_exe, daemon_dir)
    {
        show_error("启动 Jarvis 守护内核失败，请检查安全软件拦截或文件完整性。");
    }
}

#[cfg(not(windows))]
#[path = "../../jarvis-platform-win/src/socket_path.rs"]
mod socket_path;
#[cfg(not(windows))]
fn main() {
    fn launch() -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().unwrap();
        let running = socket_path::connect("jarvis-daemon-v1").is_ok();
        let name = if running {
            "jarvis-ui"
        } else {
            "jarvis-daemon"
        };
        let path = [dir.join(name), dir.join("app").join(name)]
            .into_iter()
            .find(|p| p.is_file() && (running || p.with_file_name("jarvis-ui").is_file()))
            .ok_or_else(|| std::io::Error::other(name))?;
        let mut cmd = Command::new(path);
        if !running {
            cmd.arg("--no-tray");
        }
        cmd.spawn()?;
        Ok(())
    }
    if launch().is_err() {
        let _=Command::new("/usr/bin/osascript").args(["-e",r#"display alert "Jarvis" message "无法启动，请检查 jarvis-daemon 和 jarvis-ui 是否完整。""#]).status();
    }
}

#[cfg(windows)]
#[cfg(test)]
mod tests {
    use super::resolve_daemon_path;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("jarvis-launcher-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prefers_portable_app_subdir_over_sibling_exe() {
        let root = temp_dir("portable");
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        let app_daemon = app.join("jarvis-daemon.exe");
        let root_daemon = root.join("jarvis-daemon.exe");
        fs::write(&app_daemon, b"stub").unwrap();
        fs::write(&root_daemon, b"stub").unwrap();

        assert_eq!(resolve_daemon_path(&root), Some(app_daemon));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn falls_back_to_same_dir_and_none_when_missing() {
        let root = temp_dir("flat");
        assert_eq!(resolve_daemon_path(&root), None);
        let root_daemon = root.join("jarvis-daemon.exe");
        fs::write(&root_daemon, b"stub").unwrap();
        assert_eq!(resolve_daemon_path(&root), Some(root_daemon));
        let _ = fs::remove_dir_all(&root);
    }
}
