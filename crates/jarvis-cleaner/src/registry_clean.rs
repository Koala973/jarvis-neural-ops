use crate::{
    registry_io::{wide, Key},
    safety,
    uninstaller::{protected, uninstall_roots},
    CleanerEngine, CleanerError, RegistryBackup,
};
use jarvis_protocol::{
    CleanRiskLevel, RegistryCleanResult, RegistryHygieneCategory as Category,
    RegistryHygieneEntry as Entry, RegistryHygieneReport,
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn local(s: &str) -> Option<PathBuf> {
    if s.contains(['%', '"', '\0', '\r', '\n', '<', '>', '|'])
        || !s.as_bytes().first()?.is_ascii_alphabetic()
        || s.get(1..3) != Some(":\\")
    {
        return None;
    }
    let path = safety::absolute_path(Path::new(s)).ok()?;
    // DRIVE_FIXED excludes mapped, offline and removable devices.
    (unsafe { GetDriveTypeW(wide(&s[..3]).as_ptr()) } == 3).then_some(path)
}

fn system_item(name: &str) -> bool {
    let n = name.to_lowercase();
    protected(name)
        || [
            "securityhealth",
            "windowsdefender",
            "explorer",
            "ctfmon",
            "microsoft",
            "windows",
            "system32",
            "syswow64",
            "onedrive",
            "security center",
        ]
        .iter()
        .any(|x| n.contains(x))
}

fn executable(cmd: &str) -> Option<&str> {
    let cmd = cmd.trim();
    let path = if let Some(rest) = cmd.strip_prefix('"') {
        let (path, args) = rest.split_once('"')?;
        if !args.is_empty() && !args.starts_with(char::is_whitespace) {
            return None;
        }
        path
    } else {
        // Unquoted paths with whitespace have ambiguous executable boundaries.
        cmd.split_whitespace().next()?
    };
    path.to_ascii_lowercase().ends_with(".exe").then_some(path)
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(s)
}
fn missing(s: &str) -> Option<String> {
    let path = local(s)?;
    if path.parent().is_none()
        || system_item(s)
        || std::env::var("WINDIR").is_ok_and(|w| s.to_lowercase().starts_with(&w.to_lowercase()))
    {
        return None;
    }
    // Only ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND count. Never infer
    // absence through inaccessible ancestors or a dangling junction.
    for ancestor in path.ancestors().skip(1) {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if m.is_dir() && !safety::is_reparse_point(ancestor) => (),
            Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => (),
            _ => return None,
        }
    }
    matches!(
        fs::symlink_metadata(&path).err()?.raw_os_error(),
        Some(2 | 3)
    )
    .then(|| s.to_owned())
}
fn orphan(location: &str, icon: &str, cmd: &str, quiet: &str) -> Option<String> {
    let mut result = None;
    if !location.is_empty() {
        result = Some(missing(unquote(location.trim()))?)
    }
    if !icon.is_empty() {
        let icon = icon.trim();
        let file = icon
            .rsplit_once(',')
            .filter(|(_, index)| index.trim().parse::<i32>().is_ok())
            .map_or(icon, |(file, _)| file.trim());
        let file = unquote(file);
        if ![".exe", ".ico", ".dll"]
            .iter()
            .any(|ext| file.to_ascii_lowercase().ends_with(ext))
        {
            return None;
        }
        result = Some(missing(file)?)
    }
    for s in [cmd, quiet].into_iter().filter(|s| !s.is_empty()) {
        result = Some(missing(executable(s)?)?)
    }
    result
}

fn candidate(hive: &str, path: &str, value: Option<&str>, category: Category) -> Option<Entry> {
    let key = Key::open(hive, path).ok()?;
    let leaf = value.or_else(|| path.rsplit('\\').next())?;
    if leaf.is_empty() || system_item(leaf) {
        return None;
    }
    let (display_name, missing_target, reason) = match category {
        Category::BrokenStartupRun => (
            leaf.into(),
            missing(executable(&key.string(leaf).ok()?)?)?,
            "自启动程序文件不存在",
        ),
        Category::StaleAppPaths => {
            let target = key.string("").ok()?;
            let target = unquote(target.trim());
            if !leaf.to_ascii_lowercase().ends_with(".exe")
                || !target.to_ascii_lowercase().ends_with(".exe")
            {
                return None;
            }
            (leaf.into(), missing(target)?, "应用路径对应程序不存在")
        }
        Category::OrphanedUninstall => {
            let name = key.string("DisplayName").ok()?;
            if name.trim().is_empty()
                || system_item(&name)
                || system_item(&key.string("Publisher").ok()?)
                || ["SystemComponent", "WindowsInstaller", "NoRemove"]
                    .iter()
                    .any(|s| !matches!(key.number(s), Ok(0)))
                || !key.string("ParentKeyName").ok()?.is_empty()
            {
                return None;
            }
            let target = orphan(
                &key.string("InstallLocation").ok()?,
                &key.string("DisplayIcon").ok()?,
                &key.string("UninstallString").ok()?,
                &key.string("QuietUninstallString").ok()?,
            )?;
            (name, target, "卸载信息中的本地目标均不存在")
        }
    };
    Some(Entry {
        id: format!(
            "{hive}:{path}:{}:{missing_target}",
            value.unwrap_or_default()
        ),
        category,
        hive: hive.into(),
        key_path: path.into(),
        value_name: value.map(String::from),
        display_name,
        missing_target,
        reason: reason.into(),
        requires_admin: hive == "HKLM",
        risk: CleanRiskLevel::Caution,
    })
}

impl CleanerEngine {
    pub fn scan_registry_hygiene() -> RegistryHygieneReport {
        let start = Instant::now();
        let mut entries = Vec::new();
        let mut scan = |hive: &str, base: &str, category| {
            let values = category == Category::BrokenStartupRun;
            if let Ok(names) = Key::open(hive, base).and_then(|key| key.names(values)) {
                for name in names {
                    let path = if values {
                        base.to_owned()
                    } else {
                        format!(r"{base}\{name}")
                    };
                    if let Some(e) = candidate(hive, &path, values.then_some(&name), category) {
                        entries.push(e)
                    }
                }
            }
        };
        for (_, hive, base) in uninstall_roots() {
            scan(hive, base, Category::OrphanedUninstall)
        }
        for hive in ["HKCU", "HKLM"] {
            scan(hive, RUN, Category::BrokenStartupRun);
            scan(hive, APP_PATHS, Category::StaleAppPaths);
        }
        RegistryHygieneReport {
            generated_at_ms: now_ms(),
            duration_ms: start.elapsed().as_millis() as u64,
            entries,
        }
    }
    pub fn clean_registry_entries(
        ids: &[String],
        mut record: impl FnMut(&RegistryBackup) -> Result<String, String>,
    ) -> Result<RegistryCleanResult, CleanerError> {
        let mut available: HashMap<_, _> = Self::scan_registry_hygiene()
            .entries
            .into_iter()
            .map(|e| (e.id.clone(), e))
            .collect();
        let mut r = RegistryCleanResult {
            cleaned_count: 0,
            skipped_count: 0,
            ledger_entry_ids: vec![],
            errors: vec![],
        };
        for id in ids {
            let Some(e) = available.remove(id) else {
                r.skipped_count += 1;
                continue;
            };
            let value = e.value_name.as_deref();
            let result = RegistryBackup::capture(&e.hive, &e.key_path, value)
                .map_err(CleanerError::from)
                .and_then(|backup| {
                    if candidate(&e.hive, &e.key_path, value, e.category).as_ref() != Some(&e) {
                        return Err(CleanerError::BlockedPath(e.key_path.clone()));
                    }
                    backup.delete(&mut record, &mut r.ledger_entry_ids)
                });
            match result {
                Ok(()) => r.cleaned_count += 1,
                Err(err) => {
                    r.skipped_count += 1;
                    r.errors.push(format!("{}: {err}", e.display_name))
                }
            }
        }
        Ok(r)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conservative_targets() {
        assert_eq!(
            executable(r#""C:\Third Party\app.exe" --x"#),
            Some(r"C:\Third Party\app.exe")
        );
        assert!(executable(r"C:\Third Party\a.exe").is_none());
        for item in [
            "SecurityHealth",
            "WindowsDefender",
            "ctfmon.exe",
            "Explorer",
            "Cindy",
            "Jarvis",
            "Microsoft Corporation",
        ] {
            assert!(system_item(item))
        }
        for cmd in [
            "",
            "missing.exe",
            "%ABSENT%\\app.exe",
            r"\\server\share\a.exe",
            "msiexec.exe /x",
        ] {
            assert!(orphan("", "", cmd, "").is_none())
        }
        let absent = std::env::temp_dir().join(format!("absent-{}.exe", std::process::id()));
        let path = absent.to_str().unwrap();
        assert!(orphan(path, "", "", "").is_some());
        assert!(orphan(path, "", "%absent%\\a.exe", "").is_none());
        assert!(orphan(std::env::temp_dir().to_str().unwrap(), "", "", "").is_none());
    }
}
