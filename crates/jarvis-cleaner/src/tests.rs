use std::collections::HashSet;
use std::env;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jarvis_protocol::{CleanDeleteMode, CleanExecuteRequest, CleanRiskLevel};

use crate::{rules, safety, CleanerEngine, CleanerError};

const MIB: u64 = 1024 * 1024;
static NEXT_SANDBOX: AtomicU64 = AtomicU64::new(0);

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_SANDBOX.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "jarvis-cleaner-{}-{now}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create isolated test directory");
        Self(safety::absolute_path(&path.canonicalize().unwrap()).unwrap())
    }

    fn dir(&self, relative: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn file(&self, relative: &str, size: u64) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create(&path).unwrap().set_len(size).unwrap();
        path
    }

    fn engine(&self, paths: &[&Path], min_age_secs: u64) -> CleanerEngine {
        let config = self.0.join("rules.toml");
        let paths: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
        fs::write(
            &config,
            format!(
                r#"
[[rules]]
id = "sample"
name = "Sandbox test"
group = "test"
description = "Isolated data"
risk = "safe"
default_selected = true
min_age_secs = {min_age_secs}
paths = {paths:?}
"#
            ),
        )
        .unwrap();
        let engine = CleanerEngine::from_rules_file(&config).unwrap();
        assert_eq!(engine.rules_path(), Some(config.as_path()));
        engine
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            if !std::thread::panicking() {
                panic!("failed to clean {}: {error}", self.0.display());
            }
        }
    }
}

fn request(mode: CleanDeleteMode, extra_paths: &[&Path]) -> CleanExecuteRequest {
    CleanExecuteRequest {
        scan_id: None,
        category_ids: vec!["sample".to_owned()],
        extra_paths: extra_paths
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        mode,
    }
}

#[test]
fn same_size_overwrite_with_restored_last_write_time_is_blocked() {
    use crate::snapshot::FileStamp;
    let sandbox = Sandbox::new();
    let path = sandbox.file("cache/item", 4);
    age_file(&path);
    let initial = path.symlink_metadata().unwrap();
    let stamp = FileStamp::read(&path, &initial).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    fs::write(&path, b"next").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(initial.modified().unwrap())
        .unwrap();
    let changed = path.symlink_metadata().unwrap();
    assert_eq!(initial.len(), changed.len());
    assert_eq!(initial.modified().unwrap(), changed.modified().unwrap());
    let new_stamp = FileStamp::read(&path, &changed).unwrap();
    assert!(new_stamp != stamp);
    assert!(crate::executor::delete_by_handle(&path, &changed, Some(&stamp)).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"next");
    assert!(crate::executor::delete_by_handle(&path, &changed, Some(&new_stamp)).is_ok());
    assert!(!path.exists());
}

#[test]
fn snapshot_rechecks_current_rule_and_metadata() {
    let sandbox = Sandbox::new();
    let root = sandbox.dir("cache");
    let original = sandbox.file("cache/original", 7);
    let changed = sandbox.file("cache/changed", 4);
    let scan = sandbox.engine(&[&root], 0).scan_all().unwrap();
    let mut req = request(CleanDeleteMode::Permanent, &[]);
    req.scan_id = Some(scan.scan_id);
    let other = sandbox.dir("other");
    assert_eq!(
        sandbox
            .engine(&[&other], 0)
            .execute(&req)
            .unwrap()
            .total_deleted_files,
        0
    );
    assert!(original.exists());
    fs::write(&changed, b"updated").unwrap();
    let result = sandbox.engine(&[&root], 0).execute(&req).unwrap();
    assert_eq!(
        (result.total_deleted_files, result.total_skipped_files),
        (1, 1)
    );
    assert!(!original.exists());
    assert!(changed.exists());
}

#[test]
fn default_rules_parse_and_expand() {
    let sandbox = Sandbox::new();
    let rules = rules::parse(rules::EMBEDDED_RULES).unwrap();
    assert_eq!(rules.len(), 17);
    let ids: HashSet<_> = rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(ids.len(), 17);
    assert!(rules
        .iter()
        .filter(|rule| rule.risk == CleanRiskLevel::Caution)
        .all(|rule| !rule.default_selected));
    let base = sandbox.0.to_str().unwrap();
    assert_eq!(
        rules::expand_env(r"%LOCALAPPDATA%\Chrome\*\Cache\%SECOND%", |key| match key {
            "LOCALAPPDATA" => Some(base.to_string()),
            "SECOND" => Some("data".to_string()),
            _ => None,
        }),
        Some(format!(r"{base}\Chrome\*\Cache\data")),
    );
    assert_eq!(rules::expand_env("%NOT_FOUND%", |_| None), None);
    assert_eq!(
        rules::expand_env("%UNCLOSED", |_| Some(base.to_string())),
        None
    );
    let duplicate = format!("{0}\n{0}", rules::EMBEDDED_RULES);
    assert!(matches!(
        rules::parse(&duplicate),
        Err(CleanerError::RulesLoad(_))
    ));
    assert_eq!(CleanerEngine::new_default().unwrap().rules.len(), 17);
}

#[test]
fn parallel_scan_counts_bytes_and_top_items_across_wildcard_roots() {
    let sandbox = Sandbox::new();
    let first = sandbox.dir("profiles/Default/Cache/Cache_Data");
    sandbox.dir("profiles/Profile 1/Cache/Cache_Data");
    for i in 1..=17 {
        let profile = if i % 2 == 0 { "Default" } else { "Profile 1" };
        sandbox.file(
            &format!("profiles/{profile}/Cache/Cache_Data/nested/{i}.bin"),
            i,
        );
    }
    sandbox.file("profiles/Default/Cache/other.bin", 100);
    sandbox.file("profiles/Default/Cookies", 200);
    let pattern = sandbox.0.join("profiles/*/Cache/Cache_Data");
    let engine = sandbox.engine(&[&first, &pattern], 0);
    let scan = engine.scan_all().unwrap();
    let category = &scan.categories[0];
    assert_eq!((scan.total_files, scan.total_bytes), (17, 153));
    assert_eq!((category.file_count, category.total_bytes), (17, 153));
    assert_eq!(category.skipped_reparse_count, 0);
    assert_eq!(category.matched_roots.len(), 2);
    assert_ne!(scan.scan_id, engine.scan_all().unwrap().scan_id);
    let sizes: Vec<_> = category
        .top_items
        .iter()
        .map(|item| item.size_bytes)
        .collect();
    assert_eq!(sizes, (8..=17).rev().collect::<Vec<_>>());
}

#[cfg(windows)]
#[test]
fn blocks_system_and_personal_targets_including_aliases() {
    let sandbox = Sandbox::new();
    let profile = env::var_os("USERPROFILE").unwrap();
    let documents = PathBuf::from(profile).join("Documents");
    for path in [
        Path::new(r"C:\"),
        Path::new(r"C:\Windows"),
        Path::new(r"C:\Windows\System32"),
        Path::new(r"\\?\C:\Windows\SysWOW64\file.bin"),
        Path::new(r"C:\Program Files"),
        Path::new(r"C:\Program Files (x86)\tool.exe"),
        Path::new(r"C:\Users"),
        Path::new(r"C:\Windows\SoftwareDistribution"),
        documents.as_path(),
        &documents.join("report.bin"),
        Path::new(r"C:\Users\alice\AppData\Local\Temp\cindy-agy-account-mh9DaS\cwd\state.json"),
        Path::new(r"C:\Users\alice\AppData\Roaming\Cindy\config.json"),
        Path::new(r"C:\Users\alice\AppData\Local\Jarvis\ai_config.json"),
        Path::new(r"C:\Users\alice\AppData\Local\Temp\jarvis-cargo-target\debug\app.exe"),
        Path::new(r"C:\Users\alice\.claude\settings.json"),
        Path::new(r"C:\Users\alice\.gemini\antigravity-cli\brain\notes.md"),
    ] {
        assert!(
            matches!(
                safety::validate_safe_target(path),
                Err(CleanerError::BlockedPath(_))
            ),
            "{}",
            path.display()
        );
    }

    let cache = Path::new(r"C:\Windows\Temp\cache.bin");
    assert!(safety::validate_safe_target(cache).is_ok());
    let outside = sandbox.file("standalone.bin", 7);
    age_file(&outside);
    let engine = sandbox.engine(&[&sandbox.0.join("missing")], 0);
    let result = engine
        .execute(&request(
            CleanDeleteMode::Permanent,
            &[&sandbox.0, &documents, &outside],
        ))
        .unwrap();
    assert_eq!(result.total_deleted_files, 1);
    assert_eq!(result.total_skipped_files, 2);
    assert!(sandbox.0.exists());
    assert!(!outside.exists());
}

#[cfg(windows)]
#[test]
fn junction_is_counted_and_never_followed_by_scan_or_delete() {
    let sandbox = Sandbox::new();
    let cache = sandbox.dir("cache");
    let outside = Sandbox::new();
    let protected = outside.file("protected.bin", 99);
    let junction = cache.join("junction");
    let output = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside.0)
        .output()
        .expect("invoke mklink /J");
    assert!(
        output.status.success(),
        "mklink failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _junction_cleanup = JunctionCleanup(&junction);

    let inside = sandbox.file("cache/inside.bin", 10);
    let engine = sandbox.engine(&[&cache], 0);
    let scan = engine.scan_all().unwrap();
    assert_eq!(scan.categories[0].skipped_reparse_count, 1);
    assert_eq!((scan.total_files, scan.total_bytes), (1, 10));
    let wildcard = cache.join("*");
    let through_junction = junction.join("protected.bin");
    let wildcard_engine = sandbox.engine(&[&wildcard, &through_junction], 0);
    let wildcard_scan = wildcard_engine.scan_all().unwrap();
    assert_eq!(wildcard_scan.categories[0].skipped_reparse_count, 1);
    assert_eq!(wildcard_scan.total_files, 1);
    let large = engine.scan_large_files(&cache, 0, 10).unwrap();
    assert_eq!((large.scanned_files, large.entries.len()), (1, 1));
    assert!(matches!(
        engine.scan_large_files(&junction, 0, 10),
        Err(CleanerError::BlockedPath(_))
    ));
    let result = engine
        .execute(&request(CleanDeleteMode::Permanent, &[&through_junction]))
        .unwrap();
    assert_eq!(
        (
            result.total_deleted_files,
            result.total_freed_bytes,
            result.total_skipped_files
        ),
        (1, 10, 2)
    );
    assert!(result
        .outcomes
        .iter()
        .all(|outcome| outcome.errors[0].contains("reparse point")));
    assert!(junction.exists());
    assert!(cache.exists());
    assert!(!inside.exists());
    assert_eq!(fs::metadata(protected).unwrap().len(), 99);
}

#[cfg(windows)]
struct JunctionCleanup<'a>(&'a Path);

#[cfg(windows)]
impl Drop for JunctionCleanup<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir(self.0);
    }
}

#[test]
fn dry_run_agrees_with_permanent_and_preserves_roots_and_recent_files() {
    let sandbox = Sandbox::new();
    let cache = sandbox.dir("cache");
    let nested_root = sandbox.dir("cache/retained");
    let old_a = sandbox.file("cache/old/deep/old-a", 23);
    let old_b = sandbox.file("cache/retained/old-b", 42);
    let recent = sandbox.file("cache/recent", 127);
    let extra = sandbox.file("extra.bin", 1000);
    for path in [&old_a, &old_b, &extra] {
        age_file(path);
    }
    let engine = sandbox.engine(&[&cache, &nested_root], 60);
    let preview = engine.scan_all().unwrap();
    assert_eq!((preview.total_files, preview.total_bytes), (2, 65));
    let dry = engine
        .execute(&request(CleanDeleteMode::DryRun, &[&old_a, &extra, &extra]))
        .unwrap();
    assert_eq!(
        (
            dry.total_deleted_files,
            dry.total_freed_bytes,
            dry.total_skipped_files
        ),
        (3, 1065, 1)
    );
    assert!([&old_a, &old_b, &recent, &extra]
        .into_iter()
        .all(|path| path.is_file()));

    let permanent = engine
        .execute(&request(
            CleanDeleteMode::Permanent,
            &[&old_a, &extra, &extra],
        ))
        .unwrap();
    assert_eq!(dry.outcomes, permanent.outcomes);
    assert!([&old_a, &old_b, &extra]
        .into_iter()
        .all(|path| !path.exists()));
    assert!(!cache.join("old").exists());
    assert!(nested_root.is_dir());
    assert!(recent.is_file());
}

#[test]
fn large_files_filter_and_sort_with_bounded_limit() {
    let sandbox = Sandbox::new();
    let root = sandbox.dir("root");
    sandbox.file("root/a.bin", 3 * MIB);
    sandbox.file("root/b.dat", 5 * MIB);
    sandbox.file("root/nested/c.zip", 2 * MIB);
    sandbox.file("root/nested/d.bin", 20);
    let engine = sandbox.engine(&[&root], 0);
    let scan = engine.scan_large_files(&root, 1, 2).unwrap();
    assert_eq!(scan.scanned_files, 4);
    let results: Vec<_> = scan
        .entries
        .iter()
        .map(|item| (item.size_bytes, item.extension.as_str()))
        .collect();
    assert_eq!(results, [(5 * MIB, "dat"), (3 * MIB, "bin")]);
    assert_eq!(
        engine
            .scan_large_files(&root, 1, usize::MAX)
            .unwrap()
            .entries
            .len(),
        3
    );
    assert_eq!(
        engine
            .scan_large_files(&root, 2, usize::MAX)
            .unwrap()
            .entries
            .len(),
        2
    );
    assert!(engine
        .scan_large_files(&root, u64::MAX, usize::MAX)
        .unwrap()
        .entries
        .is_empty());
    assert!(engine
        .scan_large_files(&root, 0, 0)
        .unwrap()
        .entries
        .is_empty());
    for i in 0..1_000 {
        sandbox.file(&format!("root/bulk/{i}.bin"), 1);
    }
    let scan = engine.scan_large_files(&root, 0, usize::MAX).unwrap();
    assert_eq!(scan.scanned_files, 1_004);
    assert_eq!(scan.entries.len(), 1_000);
    assert_eq!(scan.entries[0].size_bytes, 5 * MIB);
}

#[cfg(windows)]
#[test]
fn skips_an_in_use_file_and_continues() {
    use std::os::windows::fs::OpenOptionsExt;
    let sandbox = Sandbox::new();
    let cache = sandbox.dir("cache");
    let locked = sandbox.file("cache/locked.bin", 5);
    let available = sandbox.file("cache/available.bin", 15);
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();
    let engine = sandbox.engine(&[&cache], 0);
    let result = engine
        .execute(&request(CleanDeleteMode::Permanent, &[]))
        .unwrap();
    assert_eq!(
        (
            result.total_deleted_files,
            result.total_freed_bytes,
            result.total_skipped_files
        ),
        (1, 15, 1)
    );
    assert!(result.outcomes[0].errors[0].contains("locked.bin"));
    assert!(!available.exists());
    drop(handle);
    assert!(locked.exists());
}

#[cfg(windows)]
#[test]
fn pinned_ancestors_cannot_be_renamed_during_file_inspection() {
    let sandbox = Sandbox::new();
    let cache = sandbox.dir("cache");
    let file = sandbox.file("cache/subdir/test.bin", 1);
    let inspected = safety::inspect(&file).unwrap_or_else(|_| panic!("inspect the sandbox file"));
    let replacement = sandbox.0.join("renamed");
    assert!(fs::rename(&cache, &replacement).is_err());
    drop(inspected);
    fs::rename(&cache, &replacement).unwrap();
    assert!(replacement.join("subdir/test.bin").is_file());
}

fn age_file(path: &Path) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(600)))
        .unwrap();
}

#[test]
fn defaults_ignore_working_directory_and_its_parents() {
    // Run in a child to avoid changing the working directory of other tests.
    const CHILD: &str = "JARVIS_CLEANER_CWD_TEST";
    if env::var_os(CHILD).is_some() {
        assert_eq!(CleanerEngine::new_default().unwrap().rules.len(), 17);
        return;
    }
    let sandbox = Sandbox::new();
    for dir in ["rules/cleaner", "nested/rules/cleaner"] {
        fs::write(sandbox.dir(dir).join("default_rules.toml"), "invalid!").unwrap();
    }
    let output = std::process::Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::defaults_ignore_working_directory_and_its_parents",
        ])
        .current_dir(sandbox.0.join("nested"))
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

#[test]
fn executable_overlay_only_restricts_embedded_rules() {
    let sandbox = Sandbox::new();
    let executable = sandbox.0.join("app.exe");
    let config = sandbox.dir("rules/cleaner").join("default_rules.toml");
    let load = || CleanerEngine::defaults_for_executable(&executable);
    assert!(load().unwrap().rules_path().is_none());
    fs::write(&config, rules::EMBEDDED_RULES).unwrap();
    assert_eq!(load().unwrap().rules.len(), 17);

    for injection in [
        "id='injected'\npaths=['D:\\data']",
        "id='win_user_temp'\npaths=['D:\\data']",
        "id='win_user_temp'\npaths=['%TEMP%', 'D:\\data']",
        "id='win_user_temp'\nmin_age_secs=59",
        "id='win_update_cache'\nrisk='safe'",
        "id='win_crash_dumps'\nrisk='moderate'",
        "id='win_thumb_cache'\nfiles_only=false",
        "id='win_update_cache'\ndefault_selected=true",
        "id='win_user_temp'\nrisk='caution'\ndefault_selected=true",
        "id='win_user_temp'\n[[rules]]\nid='win_user_temp'",
    ] {
        fs::write(&config, format!("[[rules]]\n{injection}")).unwrap();
        assert!(
            matches!(load(), Err(CleanerError::RulesLoad(_))),
            "{injection}"
        );
    }

    fs::write(
        &config,
        r#"
[[rules]]
id = "win_user_temp"
default_selected = false
min_age_secs = 600
risk = "moderate"
[[rules]]
id = "win_system_temp"
risk = "caution"
"#,
    )
    .unwrap();
    let engine = load().unwrap();
    assert_eq!(engine.rules.len(), 17);
    assert_eq!(engine.rules_path(), Some(config.as_path()));
    let temp = engine
        .rules
        .iter()
        .find(|rule| rule.id == "win_user_temp")
        .unwrap();
    assert!(!temp.default_selected);
    assert_eq!(temp.min_age_secs, 600);
    assert_eq!(temp.risk, CleanRiskLevel::Moderate);
    let system = engine
        .rules
        .iter()
        .find(|rule| rule.id == "win_system_temp")
        .unwrap();
    assert_eq!(system.risk, CleanRiskLevel::Caution);
    assert!(!system.default_selected);

    fs::write(&config, "[[rules]]\nid='win_user_temp'\nenabled=false").unwrap();
    let engine = load().unwrap();
    assert_eq!(engine.rules.len(), 16);
    assert!(engine.rules.iter().all(|rule| rule.id != "win_user_temp"));
    // A rule file in a parent of the executable is never consulted.
    let nested = sandbox.dir("bin").join("app.exe");
    let engine = CleanerEngine::defaults_for_executable(&nested).unwrap();
    assert!(engine.rules_path().is_none());
    assert_eq!(engine.rules.len(), 17);
}

#[test]
fn extra_files_require_age_and_exclude_sensitive_locations() {
    let sandbox = Sandbox::new();
    let engine = sandbox.engine(&[&sandbox.0.join("missing")], 0);
    let recent = sandbox.file("new.bin", 1);
    let old = sandbox.file("old.bin", 2);
    age_file(&old);
    let under_minimum = sandbox.file("recent.bin", 3);
    fs::OpenOptions::new()
        .write(true)
        .open(&under_minimum)
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(45)))
        .unwrap();
    let mut protected = vec![recent, under_minimum, sandbox.dir("empty")];
    for name in [
        ".SsH/id",
        ".aws/key",
        ".gnupg/key",
        ".kube/config",
        ".docker/config.json",
        ".git-credentials",
        ".npmrc",
        ".pypirc",
        "JarvisGateway/settings",
        "Start Menu/Programs/Startup/run",
        "Microsoft/Protect/key",
        "Microsoft/Credentials/key",
        "ProgramData/config",
        "Windows/Temp/file",
        "Program Files (x86)/lib",
    ] {
        let path = sandbox.file(name, 5);
        age_file(&path);
        protected.push(path);
    }
    let mut paths: Vec<_> = protected.iter().map(PathBuf::as_path).collect();
    paths.push(&old);
    let result = engine
        .execute(&request(CleanDeleteMode::Permanent, &paths))
        .unwrap();
    assert_eq!(result.total_deleted_files, 1);
    assert_eq!(result.total_skipped_files, protected.len() as u64);
    assert!(!old.exists());
    assert!(protected.iter().all(|path| path.exists()));
}

#[test]
fn large_file_scan_rejects_sensitive_roots_and_prunes_children() {
    let sandbox = Sandbox::new();
    let engine = sandbox.engine(&[&sandbox.0.join("missing")], 0);
    let root = sandbox.dir("root");
    let visible = sandbox.file("root/Downloads/file", 1);
    for dir in [
        ".ssh",
        ".aws",
        ".gnupg",
        "Jarvis",
        "JarvisGateway",
        "Cindy",
        ".codex",
        ".claude",
        ".gemini",
        "Windows",
        "Program Files",
        "ProgramData",
        "System Volume Information",
        "$Recycle.Bin",
        "Recovery",
        "Boot",
        "Microsoft/Protect",
        "Microsoft/Credentials",
    ] {
        let hidden = sandbox.file(&format!("root/{dir}/nested/hidden"), 100);
        for subdir in hidden.ancestors().skip(1).take(2) {
            assert!(
                matches!(
                    engine.scan_large_files(subdir, 0, 5),
                    Err(CleanerError::BlockedPath(_))
                ),
                "{dir}"
            );
        }
    }
    sandbox.file("root/.npmrc", 300);
    let result = engine.scan_large_files(&root, 0, 10).unwrap();
    assert_eq!(result.scanned_files, 1);
    assert_eq!(result.entries.len(), 1);
    assert_eq!(Path::new(&result.entries[0].path), visible);
}

#[cfg(windows)]
#[test]
fn windows_roots_profiles_devices_and_cache_exceptions() {
    let profile = PathBuf::from(env::var_os("USERPROFILE").unwrap());
    for drive in [r"C:\", r"D:\", r"E:\"] {
        assert!(safety::validate_scan_root(Path::new(drive)).is_ok());
    }
    for name in ["Downloads", "Videos"] {
        assert!(safety::validate_scan_root(&profile.join(name)).is_ok());
    }
    for device in ["CONIN$", "conout$", "CONIN$.txt", "conOUT$.log"] {
        assert!(safety::absolute_path(&profile.join(device)).is_err());
    }

    let engine = CleanerEngine::new_default().unwrap();
    for path in [
        r"C:\Users\__another_user__\AppData\Local\Temp\file",
        r"C:\Windows\System32",
        r"C:\ProgramData\app\settings",
        r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive2\file",
    ] {
        let path = Path::new(path);
        assert!(safety::validate_safe_target(path).is_err());
        assert!(safety::validate_extra_file(path).is_err());
        assert!(matches!(
            engine.scan_large_files(path, 0, 1),
            Err(CleanerError::BlockedPath(_))
        ));
        let result = engine
            .execute(&request(CleanDeleteMode::DryRun, &[path]))
            .unwrap();
        assert_eq!(result.total_skipped_files, 1);
        assert!(result.outcomes.last().unwrap().errors[0].contains("unsafe path blocked"));
    }
    for cache in [
        r"C:\Windows\Temp\file",
        r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive\file",
    ] {
        let path = Path::new(cache);
        assert!(safety::validate_safe_target(path).is_ok());
        assert!(safety::validate_extra_file(path).is_err());
        assert!(safety::validate_scan_root(path).is_err());
    }
    let drive = env::var("SystemDrive").unwrap();
    assert!(safety::validate_extra_file(Path::new(&format!(r"{drive}\app\file"))).is_err());
    let data_drive = if drive.eq_ignore_ascii_case("D:") {
        "E:"
    } else {
        "D:"
    };
    assert!(safety::validate_extra_file(Path::new(&format!(r"{data_drive}\media\file"))).is_ok());
}
