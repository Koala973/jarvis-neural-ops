#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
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
mod unix_host {
    use super::socket_path;
    #[cfg(target_os = "macos")]
    use std::ffi::CString;
    use std::fs::{self, OpenOptions};
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitCode, Stdio};
    use std::sync::{mpsc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    #[cfg(target_os = "macos")]
    unsafe extern "C" {
        fn jarvis_macos_runtime_check() -> i32;
        fn jarvis_macos_show_alert(title: *const std::ffi::c_char, message: *const std::ffi::c_char);
        fn jarvis_macos_run_app(
            boot_url: *const std::ffi::c_char,
            on_terminate: Option<extern "C" fn()>,
        ) -> i32;
    }

    struct Supervised {
        ui: Child,
        daemon: Option<Child>,
        daemon_exe: PathBuf,
    }

    static SUPERVISED: Mutex<Option<Supervised>> = Mutex::new(None);

    fn stop_children(mut sup: Supervised) {
        let _ = sup.ui.kill();
        let _ = sup.ui.wait();
        if let Some(mut daemon) = sup.daemon.take() {
            // Ask daemon to flush ledger & exit cleanly first.
            let _ = Command::new(&sup.daemon_exe)
                .arg("--stop")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match daemon.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    _ => {
                        let _ = daemon.kill();
                        let _ = daemon.wait();
                        break;
                    }
                }
            }
        }
    }

    fn cleanup_supervised() {
        let taken = SUPERVISED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(sup) = taken {
            stop_children(sup);
        }
    }

    #[cfg(target_os = "macos")]
    extern "C" fn on_macos_terminate() {
        cleanup_supervised();
    }

    fn resolve_sibling(dir: &Path, name: &str) -> io::Result<PathBuf> {
        [dir.join(name), dir.join("app").join(name)]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("missing {name}")))
    }

    fn open_log_stdio(filename: &str) -> Stdio {
        let Some(home) = std::env::home_dir() else {
            return Stdio::null();
        };
        let log_dir = home.join("Library/Logs/Jarvis");
        if fs::create_dir_all(&log_dir).is_err() {
            return Stdio::null();
        }
        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_dir.join(filename))
        {
            Ok(file) => Stdio::from(file),
            Err(_) => Stdio::null(),
        }
    }

    fn token_ready() -> bool {
        let Ok(dir) = socket_path::data_dir() else {
            return false;
        };
        fs::read_to_string(dir.join("ipc.token"))
            .is_ok_and(|s| s.trim().len() == 64)
    }

    fn daemon_ready() -> bool {
        socket_path::connect("jarvis-daemon-v1").is_ok() && token_ready()
    }

    fn ensure_daemon(daemon_exe: &Path) -> io::Result<Option<Child>> {
        if daemon_ready() {
            return Ok(None);
        }
        let mut child = Command::new(daemon_exe)
            .args(["--no-tray", "--no-auto-ui"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(open_log_stdio("daemon.log"))
            .spawn()?;

        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if daemon_ready() {
                return Ok(Some(child));
            }
            if let Some(status) = child.try_wait()? {
                return Err(io::Error::other(format!(
                    "jarvis-daemon 启动后立即退出（状态码 {status}），请查看 ~/Library/Logs/Jarvis/daemon.log"
                )));
            }
            thread::sleep(Duration::from_millis(40));
        }

        let _ = child.kill();
        let _ = child.wait();
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "等待 jarvis-daemon 就绪超时，请查看 ~/Library/Logs/Jarvis/daemon.log",
        ))
    }

    fn start_ui_bridge(ui_exe: &Path) -> io::Result<(Child, String)> {
        let mut child = Command::new(ui_exe)
            .args(["--bridge-only", "--port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(open_log_stdio("ui.log"))
            .spawn()?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("jarvis-ui stdout unavailable"))?;

        let (tx, rx) = mpsc::channel::<String>();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut sent = false;
            for line in reader.lines().map_while(Result::ok) {
                if !sent {
                    if let Some(url) = line.strip_prefix("JARVIS_UI_BOOT_URL=") {
                        let _ = tx.send(url.trim().to_string());
                        sent = true;
                    }
                }
            }
        });

        match rx.recv_timeout(Duration::from_secs(8)) {
            Ok(boot_url) if !boot_url.is_empty() => Ok((child, boot_url)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "等待 jarvis-ui 本地桥接端口超时，请查看 ~/Library/Logs/Jarvis/ui.log",
                ))
            }
        }
    }

    fn parse_loopback_host_port(boot_url: &str) -> io::Result<String> {
        let rest = boot_url
            .strip_prefix("http://")
            .ok_or_else(|| io::Error::other("invalid boot url scheme"))?;
        let authority = rest.split('/').next().unwrap_or("");
        if authority.is_empty() {
            return Err(io::Error::other("missing boot url host"));
        }
        Ok(authority.to_string())
    }

    fn verify_bridge_health(boot_url: &str) -> io::Result<String> {
        let host_port = parse_loopback_host_port(boot_url)?;
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut last_body = String::new();
        while Instant::now() < deadline {
            if let Ok(mut stream) = TcpStream::connect(&host_port) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let req = format!(
                    "GET /api/health HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
                );
                if stream.write_all(req.as_bytes()).is_ok() {
                    let mut raw = String::new();
                    if stream.read_to_string(&mut raw).is_ok() {
                        if let Some((_, body)) = raw.split_once("\r\n\r\n") {
                            last_body = body.trim().to_string();
                            if last_body.contains("\"daemon_reachable\":true") {
                                return Ok(last_body);
                            }
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(60));
        }
        Err(io::Error::other(format!(
            "本地桥接健康检查未就绪（最近响应：{last_body}）"
        )))
    }

    fn show_startup_error(msg: &str, interactive: bool) {
        eprintln!("Jarvis: {msg}");
        #[cfg(target_os = "macos")]
        if interactive {
            if let (Ok(title), Ok(body)) = (CString::new("JARVIS // NEURAL OPS"), CString::new(msg)) {
                unsafe {
                    jarvis_macos_show_alert(title.as_ptr(), body.as_ptr());
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = interactive;
    }

    pub fn run() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let self_check = args.iter().any(|a| a == "--self-check");
        let interactive = !self_check;

        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                show_startup_error(&format!("无法解析 Jarvis 路径：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };
        let Some(dir) = exe.parent() else {
            show_startup_error("无法定位 Jarvis.app 运行目录。", interactive);
            return ExitCode::FAILURE;
        };

        let daemon_exe = match resolve_sibling(dir, "jarvis-daemon") {
            Ok(p) => p,
            Err(e) => {
                show_startup_error(&format!("未找到 jarvis-daemon：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };
        let ui_exe = match resolve_sibling(dir, "jarvis-ui") {
            Ok(p) => p,
            Err(e) => {
                show_startup_error(&format!("未找到 jarvis-ui：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };

        #[cfg(target_os = "macos")]
        let cocoa_ready = unsafe { jarvis_macos_runtime_check() == 1 };
        #[cfg(not(target_os = "macos"))]
        let cocoa_ready = false;

        let daemon = match ensure_daemon(&daemon_exe) {
            Ok(d) => d,
            Err(e) => {
                show_startup_error(&format!("核心守护进程启动失败：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };

        let (ui, boot_url) = match start_ui_bridge(&ui_exe) {
            Ok(pair) => pair,
            Err(e) => {
                if let Some(mut d) = daemon {
                    let _ = Command::new(&daemon_exe).arg("--stop").status();
                    let _ = d.kill();
                    let _ = d.wait();
                }
                show_startup_error(&format!("本地桥接服务启动失败：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };

        let health_json = match verify_bridge_health(&boot_url) {
            Ok(body) => body,
            Err(e) => {
                stop_children(Supervised {
                    ui,
                    daemon,
                    daemon_exe,
                });
                show_startup_error(&format!("本地桥接无法连接守护进程：{e}"), interactive);
                return ExitCode::FAILURE;
            }
        };

        if self_check {
            stop_children(Supervised {
                ui,
                daemon,
                daemon_exe,
            });
            println!(
                "{{\"ok\":true,\"cocoa_webkit_linked\":{cocoa_ready},\"health\":{health_json}}}"
            );
            return if cfg!(target_os = "macos") && !cocoa_ready {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }

        *SUPERVISED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Supervised {
            ui,
            daemon,
            daemon_exe,
        });

        #[cfg(target_os = "macos")]
        {
            let Ok(c_url) = CString::new(boot_url.as_str()) else {
                cleanup_supervised();
                show_startup_error("启动地址格式异常。", interactive);
                return ExitCode::FAILURE;
            };
            let code = unsafe { jarvis_macos_run_app(c_url.as_ptr(), Some(on_macos_terminate)) };
            cleanup_supervised();
            return if code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = Command::new("/usr/bin/open").arg(&boot_url).status();
            cleanup_supervised();
            ExitCode::SUCCESS
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    unix_host::run()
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
