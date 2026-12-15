#[cfg(windows)]
use std::ffi::OsStr;
use std::fs;
use std::io;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(windows)]
use std::ptr::{null, null_mut};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::ShellExecuteW;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchMethod {
    EdgeApp(PathBuf),
    DefaultBrowser,
}

/// Locate the built `frontend/dist` directory using CLI override, executable neighbors,
/// current working directory, and workspace ancestors.
pub fn resolve_dist_dir(override_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = override_dir {
        if dir.join("index.html").is_file() {
            return Some(dir.to_path_buf());
        }
    }

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            #[cfg(not(windows))]
            for dir in exe_dir.ancestors().take(3) {
                candidates.push(dir.join("Resources/frontend/dist"))
            }
            candidates.push(exe_dir.join("frontend").join("dist"));
            candidates.push(exe_dir.join("dist"));
            for ancestor in exe_dir.ancestors().skip(1).take(5) {
                candidates.push(ancestor.join("frontend").join("dist"));
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("frontend").join("dist"));
        candidates.push(cwd.join("dist"));
    }

    let manifest_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("frontend")
        .join("dist");
    candidates.push(manifest_dist);

    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

#[cfg(windows)]
pub fn edge_profile_dir() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local_app_data)
            .join("Jarvis")
            .join("ui-profile");
    }
    std::env::temp_dir().join("jarvis-ui-profile")
}

#[cfg(windows)]
pub fn find_edge_executable() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
    ];

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("Edge")
                .join("Application")
                .join("msedge.exe"),
        );
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("msedge.exe"));
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

pub fn build_edge_app_args(url: &str, profile_dir: &Path) -> Vec<String> {
    vec![
        format!("--app={url}"),
        "--window-size=1380,880".to_string(),
        format!("--user-data-dir={}", profile_dir.display()),
        "--disable-extensions".to_string(),
        "--disable-features=msEdgeMiniMenu".to_string(),
        "--disable-background-mode".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
    ]
}

#[cfg(windows)]
fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn quote_win_arg(arg: &str) -> String {
    if arg.is_empty() || arg.contains([' ', '\t', '"']) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

#[cfg(windows)]
fn shell_open_visible(target: &Path, args: &[String]) -> bool {
    let verb = to_wide_null(OsStr::new("open"));
    let file = to_wide_null(target.as_os_str());
    let joined = args
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let params = to_wide_null(OsStr::new(&joined));
    let ret = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            if joined.is_empty() {
                null()
            } else {
                params.as_ptr()
            },
            null(),
            SW_SHOWNORMAL,
        )
    };
    (ret as isize) > 32
}

/// Launch the unelevated Jarvis desktop cockpit window via Edge App Mode,
/// falling back to the system default browser if Edge is unavailable.
/// Uses ShellExecuteW(SW_SHOWNORMAL) so the cockpit window always appears visibly
/// even when parent processes started hidden.
#[cfg(windows)]
pub fn launch_desktop_window(url: &str) -> io::Result<LaunchMethod> {
    if let Some(edge) = find_edge_executable() {
        let profile = edge_profile_dir();
        let _ = fs::create_dir_all(&profile);
        let args = build_edge_app_args(url, &profile);
        if shell_open_visible(&edge, &args) {
            return Ok(LaunchMethod::EdgeApp(edge));
        }
        Command::new(&edge).args(&args).spawn()?;
        return Ok(LaunchMethod::EdgeApp(edge));
    }

    let url_path = Path::new(url);
    if !shell_open_visible(url_path, &[]) {
        Command::new("cmd").args(["/C", "start", "", url]).spawn()?;
    }
    Ok(LaunchMethod::DefaultBrowser)
}

#[cfg(not(windows))]
pub fn launch_desktop_window(url: &str) -> io::Result<LaunchMethod> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("HOME unavailable"))?;
    for app in ["Google Chrome", "Microsoft Edge", "Brave Browser"] {
        for root in [PathBuf::from("/Applications"), home.join("Applications")] {
            let exe = root.join(format!("{app}.app/Contents/MacOS/{app}"));
            if exe.is_file() {
                let profile = home.join("Library/Application Support/Jarvis/ui-profile");
                fs::create_dir_all(&profile)?;
                if Command::new(&exe)
                    .args(build_edge_app_args(url, &profile))
                    .spawn()
                    .is_ok()
                {
                    return Ok(LaunchMethod::EdgeApp(exe));
                }
            }
        }
    }
    if !Command::new("/usr/bin/open").arg(url).status()?.success() {
        return Err(io::Error::other("browser unavailable"));
    }
    Ok(LaunchMethod::DefaultBrowser)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_args_include_app_window_size_and_profile() {
        let profile = PathBuf::from(r"C:\Users\Demo\AppData\Local\Jarvis\ui-profile");
        let args = build_edge_app_args("http://127.0.0.1:41234", &profile);
        assert_eq!(
            args,
            vec![
                "--app=http://127.0.0.1:41234",
                "--window-size=1380,880",
                r"--user-data-dir=C:\Users\Demo\AppData\Local\Jarvis\ui-profile",
                "--disable-extensions",
                "--disable-features=msEdgeMiniMenu",
                "--disable-background-mode",
                "--no-first-run",
                "--no-default-browser-check",
            ]
        );
    }

    #[test]
    #[cfg(windows)]
    fn quote_win_arg_wraps_spaces_cleanly() {
        assert_eq!(
            quote_win_arg("--window-size=1380,880"),
            "--window-size=1380,880"
        );
        assert_eq!(
            quote_win_arg(r"--user-data-dir=C:\My Folder\Jarvis"),
            r#""--user-data-dir=C:\My Folder\Jarvis""#
        );
    }
}
