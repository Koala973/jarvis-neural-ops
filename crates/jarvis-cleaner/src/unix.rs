use super::*;
use crate::snapshot::{FileStamp, Snapshot};
use jarvis_protocol::*;
use std::time::UNIX_EPOCH;
use std::{collections::BTreeMap, fs, io, os::unix::fs::MetadataExt};
const RULES: [(&str, &str, &str); 5] = [
    ("caches", "应用缓存", "Library/Caches"),
    ("logs", "应用日志", "Library/Logs"),
    (
        "xcode",
        "Xcode 构建缓存",
        "Library/Developer/Xcode/DerivedData",
    ),
    ("brew", "Homebrew 下载缓存", "Library/Caches/Homebrew"),
    ("npm", "npm 下载缓存", ".npm/_cacache"),
];
fn home() -> io::Result<PathBuf> {
    std::env::home_dir().ok_or_else(|| io::Error::other("HOME unavailable"))
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn safe(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
        && path
            .ancestors()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .all(|p| p.symlink_metadata().is_ok_and(|m| !m.is_symlink()))
}
fn walk(root: &Path, exclude_brew: bool, mut visit: impl FnMut(&Path, &fs::Metadata)) -> u64 {
    let mut skipped = 0;
    let mut dirs = vec![root.to_owned()];
    if !safe(root) {
        return 1;
    }
    let Ok(meta) = root.symlink_metadata() else {
        return 0;
    };
    while let Some(dir) = dirs.pop() {
        if !safe(&dir) {
            skipped += 1;
            continue;
        }
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(m) = p.symlink_metadata() else {
                continue;
            };
            if m.dev() != meta.dev() || m.is_symlink() {
                skipped += 1;
                continue;
            }
            if exclude_brew && dir == root && e.file_name() == "Homebrew" {
                continue;
            }
            if m.is_dir() {
                dirs.push(p)
            } else if m.is_file() && m.nlink() == 1 {
                visit(&p, &m)
            }
        }
    }
    skipped
}
fn old(m: &fs::Metadata) -> bool {
    m.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d.as_secs() >= 7 * 86400)
}
pub struct CleanerEngine {
    pub(super) execution: Mutex<()>,
}
impl CleanerEngine {
    pub fn new_default() -> Result<Self, CleanerError> {
        Ok(Self {
            execution: Mutex::new(()),
        })
    }
    pub fn from_rules_file(_: impl AsRef<Path>) -> Result<Self, CleanerError> {
        Err(CleanerError::RulesLoad("macOS 仅允许内置路径".into()))
    }
    pub fn rules_path(&self) -> Option<&Path> {
        None
    }
    pub fn scan_all(&self) -> Result<CleanScanResult, CleanerError> {
        let start = Instant::now();
        let home = home()?;
        let mut scans = vec![];
        let budget = snapshot::ScanBudget::default();
        for (id, name, rel) in RULES {
            let root = home.join(rel);
            let mut top = Vec::new();
            let mut files = Vec::new();
            let mut file_count = 0;
            let mut total_bytes = 0;
            let skipped_reparse_count = walk(&root, id == "caches", |p, m| {
                if !old(m) {
                    return;
                }
                let Some(stamp) = FileStamp::read(m) else {
                    return;
                };
                file_count += 1;
                if budget.reserve() {
                    files.push((p.to_owned(), stamp));
                }
                total_bytes += m.len();
                top.push(CleanItemPreview {
                    path: p.display().to_string(),
                    size_bytes: m.len(),
                    modified_epoch_secs: m.mtime().max(0) as u64,
                });
                top.sort_by_key(|i| std::cmp::Reverse(i.size_bytes));
                top.truncate(10);
            });
            scans.push((
                CleanCategorySummary {
                    id: id.into(),
                    name: name.into(),
                    group: "macOS".into(),
                    description: "仅处理七天前的普通文件".into(),
                    risk: CleanRiskLevel::Moderate,
                    default_selected: false,
                    file_count,
                    total_bytes,
                    skipped_reparse_count,
                    matched_roots: if safe(&root) {
                        vec![root.display().to_string()]
                    } else {
                        vec![]
                    },
                    top_items: top,
                },
                files,
            ));
        }
        snapshot::publish(start, scans)
    }
    pub fn scan_large_files(
        &self,
        root: &Path,
        min_size_mb: u64,
        limit: usize,
    ) -> Result<LargeFileScanResult, CleanerError> {
        let start = Instant::now();
        let home_dir = home()?;
        let expanded: PathBuf;
        let root = if root == Path::new("~") {
            home_dir.as_path()
        } else if let Ok(rel) = root.strip_prefix("~") {
            expanded = home_dir.join(rel);
            expanded.as_path()
        } else {
            root
        };
        if !safe(root) || !root.is_dir() || !root.starts_with(&home_dir) {
            return Err(CleanerError::BlockedPath(root.display().to_string()));
        }
        let mut entries = vec![];
        let mut scanned_files = 0;
        walk(root, false, |p, m| {
            scanned_files += 1;
            if m.len() < min_size_mb.saturating_mul(1048576) {
                return;
            }
            entries.push(LargeFileEntry {
                path: p.display().to_string(),
                size_bytes: m.len(),
                extension: p.extension().unwrap_or_default().to_string_lossy().into(),
                modified_epoch_secs: m.mtime().max(0) as u64,
            });
            entries.sort_by_key(|i| std::cmp::Reverse(i.size_bytes));
            entries.truncate(limit.min(1000));
        });
        Ok(LargeFileScanResult {
            root_path: root.display().to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
            scanned_files,
            entries,
        })
    }
    pub(super) fn execute_inner(
        &self,
        req: &CleanExecuteRequest,
        snapshot: Option<&Snapshot>,
    ) -> Result<CleanExecuteResult, CleanerError> {
        if !req.extra_paths.is_empty()
            || req
                .category_ids
                .iter()
                .any(|v| !RULES.iter().any(|r| r.0 == v))
        {
            return Err(CleanerError::BlockedPath("仅允许内置缓存目录".into()));
        }
        let start = Instant::now();
        let home = home()?;
        let mut outcomes = vec![];
        for (id, _, rel) in RULES {
            if !req.category_ids.iter().any(|v| v == id) {
                continue;
            }
            let mut o = CleanCategoryOutcome {
                category_id: id.into(),
                deleted_files: 0,
                freed_bytes: 0,
                skipped_files: 0,
                errors: vec![],
            };
            let root = home.join(rel);
            let mut clean = |p: &Path, expected: &FileStamp| {
                if !p.starts_with(&root) || !safe(p) {
                    o.skipped_files += 1;
                    return;
                }
                let Ok(current) = p.symlink_metadata() else {
                    o.skipped_files += 1;
                    return;
                };
                if !old(&current) || FileStamp::read(&current).as_ref() != Some(expected) {
                    o.skipped_files += 1;
                    return;
                }
                let destination = if req.mode == CleanDeleteMode::RecycleBin {
                    let trash = home.join(".Trash");
                    if !safe(&trash) {
                        o.skipped_files += 1;
                        return;
                    }
                    Some(trash.join(format!(
                        "jarvis-{}-{}-{}",
                        now(),
                        current.ino(),
                        p.file_name().unwrap().to_string_lossy()
                    )))
                } else {
                    None
                };
                if req.mode != CleanDeleteMode::DryRun {
                    if let Err(e) = remove_checked(p, destination.as_deref(), expected) {
                        o.skipped_files += 1;
                        if o.errors.len() < 20 {
                            o.errors.push(e.to_string());
                        }
                        return;
                    }
                }
                o.deleted_files += 1;
                o.freed_bytes = o.freed_bytes.saturating_add(current.len());
            };
            if let Some(snapshot) = snapshot {
                for (path, stamp) in &snapshot[id] {
                    clean(path, stamp);
                }
            } else {
                let skipped = walk(&root, id == "caches", |p, m| {
                    if let Some(stamp) = FileStamp::read(m) {
                        clean(p, &stamp);
                    }
                });
                o.skipped_files += skipped;
            }
            outcomes.push(o)
        }
        Ok(CleanExecuteResult {
            mode: req.mode,
            duration_ms: start.elapsed().as_millis() as u64,
            total_deleted_files: outcomes.iter().map(|o| o.deleted_files).sum(),
            total_freed_bytes: outcomes.iter().map(|o| o.freed_bytes).sum(),
            total_skipped_files: outcomes.iter().map(|o| o.skipped_files).sum(),
            outcomes,
        })
    }
    pub fn disk_slim_summary() -> DiskSlimSummary {
        let mut count = 0;
        let mut bytes = 0;
        if let Ok(h) = home() {
            walk(&h.join("Downloads"), false, |p, m| {
                if matches!(p.extension().and_then(|e| e.to_str()), Some("dmg" | "pkg")) {
                    count += 1;
                    bytes += m.len()
                }
            });
        }
        let (total_bytes, available_bytes) = std::process::Command::new("/bin/df")
            .args(["-kP", "/"])
            .output()
            .ok()
            .and_then(|o| {
                let text = String::from_utf8_lossy(&o.stdout);
                let mut cols = text.lines().nth(1)?.split_whitespace();
                let total = cols.nth(1)?.parse::<u64>().ok()?;
                let free = cols.nth(1)?.parse::<u64>().ok()?;
                Some((total.saturating_mul(1024), free.saturating_mul(1024)))
            })
            .unwrap_or_default();
        DiskSlimSummary {
            total_bytes,
            available_bytes,
            hiberfil_bytes: 0,
            pagefile_bytes: 0,
            winsxs_bytes: 0,
            downloads_installers_bytes: bytes,
            downloads_installers_count: count,
            hibernation_enabled: false,
        }
    }
    pub fn list_installed_apps() -> InstalledAppsReport {
        let start = Instant::now();
        let mut apps = BTreeMap::new();
        for dir in std::iter::once(PathBuf::from("/Applications"))
            .chain(home().map(|h| h.join("Applications")))
        {
            if !safe(&dir) {
                continue;
            }
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.extension().is_none_or(|s| s != "app")
                    || !e.file_type().is_ok_and(|t| t.is_dir())
                {
                    continue;
                }
                let name = p.file_stem().unwrap().to_string_lossy().to_string();
                apps.insert(
                    name.to_lowercase(),
                    InstalledAppEntry {
                        id: p.display().to_string(),
                        name,
                        publisher: String::new(),
                        version: String::new(),
                        install_location: p.display().to_string(),
                        estimated_size_kb: 0,
                        uninstall_string: String::new(),
                        quiet_uninstall_string: String::new(),
                        registry_hive: String::new(),
                        registry_key: String::new(),
                        is_protected: true,
                        protected_reason: Some("请使用访达管理应用".into()),
                    },
                );
            }
        }
        InstalledAppsReport {
            apps: apps.into_values().collect(),
            duration_ms: start.elapsed().as_millis() as u64,
            generated_at_ms: now(),
        }
    }
    pub fn scan_registry_hygiene() -> RegistryHygieneReport {
        RegistryHygieneReport {
            generated_at_ms: now(),
            duration_ms: 0,
            entries: vec![],
        }
    }
    pub fn clean_registry_entries(
        _: &[String],
        _: impl FnMut(&RegistryBackup) -> Result<String, String>,
    ) -> Result<RegistryCleanResult, CleanerError> {
        Err(blocked())
    }
    pub fn launch_app_uninstaller(_: &str) -> Result<String, CleanerError> {
        Err(blocked())
    }
    pub fn scan_app_leftovers(_: &str) -> Result<AppLeftoverReport, CleanerError> {
        Err(blocked())
    }
    pub fn clean_app_leftovers(
        _: &str,
        _: &[String],
        _: &[String],
        _: CleanDeleteMode,
        _: impl FnMut(&RegistryBackup) -> Result<String, String>,
    ) -> Result<AppLeftoverCleanResult, CleanerError> {
        Err(blocked())
    }
}
fn blocked() -> CleanerError {
    CleanerError::BlockedPath("macOS 不支持 Windows 注册表或卸载程序".into())
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RegistryBackup {
    hive: String,
    path: String,
    value_name: Option<String>,
    tree: toml::Value,
}
impl RegistryBackup {
    pub fn target(&self) -> String {
        format!("cleaner_reg:{}:{}", self.hive, self.path)
    }
}
pub fn rollback_registry_hygiene_backup(
    _: &str,
    _: &RegistryBackup,
) -> Result<String, CleanerError> {
    Err(blocked())
}

#[test]
fn ignores_links_and_rejects_extra_paths() {
    use std::os::unix::fs::symlink;
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("jarvis-clean-links-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("ok"), b"data").unwrap();
    symlink(&dir, dir.join("loop")).unwrap();
    symlink(dir.join("ok"), dir.join("alias")).unwrap();
    let mut files = vec![];
    assert_eq!(walk(&dir, false, |p, _| files.push(p.to_owned())), 2);
    assert_eq!(files, [dir.join("ok")]);
    let req = CleanExecuteRequest {
        scan_id: None,
        category_ids: vec![],
        extra_paths: vec![dir.display().to_string()],
        mode: CleanDeleteMode::Permanent,
    };
    assert!(CleanerEngine::new_default().unwrap().execute(&req).is_err());
    assert!(dir.join("ok").exists());
    fs::remove_dir_all(dir).unwrap()
}

fn remove_checked(path: &Path, dest: Option<&Path>, expected: &FileStamp) -> io::Result<()> {
    use std::{
        ffi::{c_char, CString},
        os::{fd::AsRawFd, unix::ffi::OsStrExt},
    };

    unsafe extern "C" {
        fn jarvis_remove_checked_at(
            dir: i32,
            name: *const c_char,
            trash: i32,
            dest: *const c_char,
            expected: *const FileStamp,
        ) -> i32;
    }

    fn parent(p: &Path) -> io::Result<(fs::File, CString)> {
        let dir = p.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let name = CString::new(p.file_name().ok_or(io::ErrorKind::InvalidInput)?.as_bytes())?;
        let mut options = fs::File::options();
        options.read(true);
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            const O_DIRECTORY: i32 = 0x00100000;
            const O_NOFOLLOW_ANY: i32 = 0x20000000;
            options.custom_flags(O_DIRECTORY | O_NOFOLLOW_ANY);
        }
        Ok((options.open(dir)?, name))
    }

    let (dir, name) = parent(path)?;
    let target = dest.map(parent).transpose()?;
    let (trash, new_name) = target
        .as_ref()
        .map_or((-1, std::ptr::null()), |(fd, leaf)| {
            (fd.as_raw_fd(), leaf.as_ptr())
        });
    // SAFETY: both parents, the NUL-terminated leaf names and the stamp live
    // through the fd-relative fstatat check and the immediately following mutation.
    if unsafe {
        jarvis_remove_checked_at(dir.as_raw_fd(), name.as_ptr(), trash, new_name, expected)
    } == 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[test]
fn final_fd_check_rejects_same_inode_overwrite_with_restored_mtime() {
    use std::time::Duration;
    let path = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("jarvis-stamp-check-{}", std::process::id()));
    let modified = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    let file = fs::File::create_new(&path).unwrap();
    fs::write(&path, b"old").unwrap();
    file.set_modified(modified).unwrap();
    let before = file.metadata().unwrap();
    let stamp = FileStamp::read(&before).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    fs::write(&path, b"new").unwrap();
    file.set_modified(modified).unwrap();
    let after = file.metadata().unwrap();
    assert_eq!(before.ino(), after.ino());
    assert_eq!(before.len(), after.len());
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    assert!(remove_checked(&path, None, &stamp).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"new");
    remove_checked(&path, None, &FileStamp::read(&after).unwrap()).unwrap();
}

#[test]
fn final_fd_check_rejects_replacements_and_preserves_destinations() {
    use std::os::unix::fs::symlink;
    let dir = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("jarvis-final-check-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("cache");
    let original = dir.join("original");
    let trash = dir.join("trash");
    fs::write(&path, b"old").unwrap();
    let stamp = FileStamp::read(&path.symlink_metadata().unwrap()).unwrap();
    fs::rename(&path, &original).unwrap();
    fs::write(&path, b"new").unwrap();
    for dest in [None, Some(trash.as_path())] {
        assert!(remove_checked(&path, dest, &stamp).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(!trash.exists());
    }
    fs::remove_file(&path).unwrap();
    symlink(&original, &path).unwrap();
    assert!(remove_checked(&path, None, &stamp).is_err());
    assert!(path.is_symlink());
    assert_eq!(fs::read(&original).unwrap(), b"old");
    let current = FileStamp::read(&original.symlink_metadata().unwrap()).unwrap();
    fs::write(&trash, b"existing").unwrap();
    assert!(remove_checked(&original, Some(&trash), &current).is_err());
    assert_eq!(fs::read(&trash).unwrap(), b"existing");
    assert!(original.exists());
    fs::remove_dir_all(dir).unwrap();
}
