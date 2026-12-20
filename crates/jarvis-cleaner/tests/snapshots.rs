use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jarvis_cleaner::{CleanerEngine, CleanerError};
use jarvis_protocol::{CleanDeleteMode, CleanExecuteRequest};

#[cfg(windows)]
const CATEGORY: &str = "win_user_temp";
#[cfg(not(windows))]
const CATEGORY: &str = "caches";

fn old_file(path: &Path) {
    fs::write(path, b"data").unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))
        .unwrap();
}

// Redirect default rules only in a child test process, never in parallel tests.
#[test]
fn snapshot_across_default_engines() {
    if let Some(home) = std::env::var_os("JARVIS_TEST_SNAPSHOT_HOME") {
        check_snapshot(&PathBuf::from(home));
        return;
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("jarvis-scan-{unique}"));
    fs::create_dir(&home).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "snapshot_across_default_engines", "--nocapture"])
        .env("JARVIS_TEST_SNAPSHOT_HOME", &home)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("TEMP", home.join("Library").join("Caches"))
        .env("LOCALAPPDATA", home.join("local"))
        .env("APPDATA", home.join("roaming"))
        .env("PROGRAMDATA", home.join("programdata"))
        .env("WINDIR", home.join("windows"))
        .status();
    fs::remove_dir_all(home).unwrap();
    assert!(result.unwrap().success());
}

fn check_snapshot(home: &Path) {
    let cache = home.join("Library").join("Caches");
    fs::create_dir(home.join("Library")).unwrap();
    fs::create_dir(&cache).unwrap();
    for i in 0..12 {
        old_file(&cache.join(i.to_string()));
    }
    let scan = CleanerEngine::new_default().unwrap().scan_all().unwrap();
    let category = scan.categories.iter().find(|c| c.id == CATEGORY).unwrap();
    assert_eq!((category.file_count, category.top_items.len()), (12, 10));
    assert_eq!(category.matched_roots.len(), 1);
    assert_eq!(
        fs::canonicalize(&category.matched_roots[0]).unwrap(),
        cache.canonicalize().unwrap()
    );

    let mut req = CleanExecuteRequest {
        scan_id: Some(scan.scan_id),
        category_ids: vec![CATEGORY.into()],
        extra_paths: vec![],
        mode: CleanDeleteMode::DryRun,
    };
    let engine = CleanerEngine::new_default().unwrap();
    let preview = engine.execute(&req).unwrap();
    assert_eq!(
        (
            preview.total_deleted_files,
            preview.total_freed_bytes,
            preview.total_skipped_files
        ),
        (12, 48, 0)
    );
    assert!(cache.join("0").exists());

    // Even a replacement with the original length and modification time must be skipped.
    fs::rename(cache.join("0"), home.join("original")).unwrap();
    old_file(&cache.join("0"));
    old_file(&cache.join("new"));
    fs::remove_file(cache.join("1")).unwrap();
    fs::create_dir(cache.join("1")).unwrap();
    old_file(&cache.join("1").join("child"));
    req.mode = CleanDeleteMode::Permanent;
    req.extra_paths
        .push(cache.join("new").display().to_string());
    assert!(matches!(
        engine.execute(&req),
        Err(CleanerError::SnapshotMismatch)
    ));
    req.extra_paths.clear();
    let result = engine.execute(&req).unwrap();
    assert_eq!(
        (
            result.total_deleted_files,
            result.total_freed_bytes,
            result.total_skipped_files
        ),
        (10, 40, 2)
    );
    assert!(cache.join("1").join("child").is_file());
    for name in ["0", "new"] {
        assert!(cache.join(name).is_file());
    }

    for _ in 0..8 {
        engine.scan_all().unwrap();
    }
    assert!(matches!(
        engine.execute(&req),
        Err(CleanerError::SnapshotExpired)
    ));
    assert!(cache.join("new").is_file());

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::symlink;
        let logs = home.join("Library/Logs");
        fs::create_dir(&logs).unwrap();
        old_file(&logs.join("unselected"));
        let trash = home.join(".Trash");
        fs::create_dir(&trash).unwrap();
        req.scan_id = Some(engine.scan_all().unwrap().scan_id);
        req.mode = CleanDeleteMode::RecycleBin;
        fs::rename(cache.join("1"), home.join("outside")).unwrap();
        symlink(home.join("outside"), cache.join("1")).unwrap();
        let moved = engine.execute(&req).unwrap();
        assert_eq!(
            (
                moved.total_deleted_files,
                moved.total_freed_bytes,
                moved.total_skipped_files
            ),
            (2, 8, 1)
        );
        assert!(logs.join("unselected").exists());
        assert!(home.join("outside/child").exists());
        assert_eq!(fs::read_dir(trash).unwrap().count(), 2);

        req.scan_id = None;
        req.mode = CleanDeleteMode::DryRun;
        old_file(&cache.join("legacy"));
        let legacy = engine.execute(&req).unwrap();
        assert_eq!(
            (legacy.total_deleted_files, legacy.total_freed_bytes),
            (1, 4)
        );
        assert!(cache.join("legacy").exists());
    }
}

#[test]
fn unknown_or_empty_scan_never_falls_back_to_rules() {
    let engine = CleanerEngine::new_default().unwrap();
    for id in ["missing", ""] {
        let req = CleanExecuteRequest {
            scan_id: Some(id.into()),
            category_ids: vec![CATEGORY.into()],
            extra_paths: vec![],
            mode: CleanDeleteMode::DryRun,
        };
        assert!(matches!(
            engine.execute(&req),
            Err(CleanerError::SnapshotExpired)
        ));
    }
}
