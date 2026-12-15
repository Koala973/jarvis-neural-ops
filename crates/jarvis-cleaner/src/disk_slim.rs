use crate::{safety, CleanerEngine};
use jarvis_protocol::DiskSlimSummary;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

fn size(path: &Path) -> u64 {
    safety::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}

// Visit a component as soon as it is enumerated. A wide first level can
// otherwise consume the entire time budget without counting a single file.
fn component_bytes(path: &Path, depth: u8, start: Instant, remaining: &mut usize, bytes: &mut u64) {
    if !safety::metadata(path).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries {
        if *remaining == 0 || start.elapsed() >= Duration::from_millis(650) {
            break;
        }
        *remaining -= 1;
        let Ok(item) = entry else { continue };
        let Ok(m) = item.metadata() else { continue };
        if m.is_file() {
            *bytes = bytes.saturating_add(m.len())
        } else if depth > 0 && m.is_dir() {
            component_bytes(&item.path(), depth - 1, start, remaining, bytes)
        }
    }
}

// A slow filter driver can block a single read beyond the budget. Limit this
// worker to one in flight even when another summary is requested.
fn component_store(root: PathBuf) -> u64 {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        return 0;
    }
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    if std::thread::Builder::new()
        .spawn(move || {
            let mut bytes = 0u64;
            let mut remaining = 50000;
            component_bytes(&root, 2, start, &mut remaining, &mut bytes);
            BUSY.store(false, Ordering::Release);
            let _ = tx.send(bytes);
        })
        .is_err()
    {
        BUSY.store(false, Ordering::Release);
        return 0;
    }
    rx.recv_timeout(Duration::from_millis(750).saturating_sub(start.elapsed()))
        .unwrap_or(0)
}

fn summary(drive: &Path, windows: &Path, downloads: Option<PathBuf>) -> DiskSlimSummary {
    let hiberfil_bytes = size(&drive.join("hiberfil.sys"));
    let mut result = DiskSlimSummary {
        hiberfil_bytes,
        hibernation_enabled: hiberfil_bytes > 0,
        pagefile_bytes: size(&drive.join("pagefile.sys")),
        winsxs_bytes: component_store(windows.join("WinSxS")),
        downloads_installers_count: 0,
        downloads_installers_bytes: 0,
    };
    let mut stack: Vec<_> = downloads.into_iter().map(|p| (p, true)).collect();
    while let Some((path, top)) = stack.pop() {
        if !safety::metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for item in entries.flatten() {
            let p = item.path();
            let Ok(m) = safety::metadata(&p) else {
                continue;
            };
            if m.is_dir() && top {
                stack.push((p, false))
            } else if m.is_file()
                && p.extension().is_some_and(|e| {
                    ["exe", "msi", "msix"]
                        .iter()
                        .any(|s| e.eq_ignore_ascii_case(s))
                })
            {
                result.downloads_installers_count += 1;
                result.downloads_installers_bytes =
                    result.downloads_installers_bytes.saturating_add(m.len());
            }
        }
    }
    result
}
impl CleanerEngine {
    pub fn disk_slim_summary() -> DiskSlimSummary {
        let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        summary(
            Path::new(&format!("{drive}\\")),
            Path::new(&env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into())),
            env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")),
        )
    }
}

#[test]
fn only_two_download_levels() {
    let root = env::temp_dir().join(format!("disk-summary-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(root.join("downloads/one/two")).unwrap();
    fs::create_dir_all(root.join("WinSxS/pkg")).unwrap();
    for file in [
        "hiberfil.sys",
        "downloads/a.EXE",
        "downloads/one/b.msi",
        "downloads/one/c.msix",
        "downloads/one/two/d.exe",
        "downloads/data.zip",
        "WinSxS/pkg/dll",
    ] {
        fs::write(root.join(file), b"12").unwrap();
    }
    let r = summary(&root, &root, Some(root.join("downloads")));
    assert!(r.hibernation_enabled);
    assert_eq!(
        (
            r.hiberfil_bytes,
            r.pagefile_bytes,
            r.winsxs_bytes,
            r.downloads_installers_count,
            r.downloads_installers_bytes
        ),
        (2, 0, 2, 3, 6)
    );
    assert_eq!(fs::read(root.join("hiberfil.sys")).unwrap(), b"12");
    fs::remove_dir_all(root).unwrap();
}
