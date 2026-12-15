use std::collections::HashSet;
use std::fs::{self, Metadata, ReadDir};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use jarvis_protocol::{
    CleanCategoryOutcome, CleanDeleteMode, CleanExecuteRequest, CleanExecuteResult,
};

use crate::rules::Rule;
use crate::safety::{self, DirectoryGuard, PathIssue};
use crate::CleanerError;

const MAX_ERRORS_PER_OUTCOME: usize = 20;
const EXTRA_PATHS: &str = "extra_paths";

struct Execution {
    mode: CleanDeleteMode,
    now: SystemTime,
    seen: HashSet<String>,
    roots_to_keep: HashSet<String>,
}

impl Execution {
    fn clean_file(
        &mut self,
        path: &Path,
        metadata: Metadata,
        min_age_secs: u64,
        outcome: &mut CleanCategoryOutcome,
    ) {
        let key = safety::path_key(path);
        if self.seen.contains(&key) {
            return;
        }
        if !metadata.is_file() || !safety::old_enough(&metadata, self.now, min_age_secs) {
            outcome.skipped_files += 1;
            return;
        }

        let result = match self.mode {
            CleanDeleteMode::DryRun => Ok(()),
            CleanDeleteMode::Permanent => fs::remove_file(path),
            CleanDeleteMode::RecycleBin => recycle_file(path),
        };
        match result {
            Ok(()) => {
                self.seen.insert(key);
                outcome.deleted_files += 1;
                outcome.freed_bytes = outcome.freed_bytes.saturating_add(metadata.len());
            }
            Err(error) => record_issue(outcome, path, error.into()),
        }
    }

    fn clean_tree(&mut self, root: &Path, min_age_secs: u64, outcome: &mut CleanCategoryOutcome) {
        let root_entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                record_issue(outcome, root, error.into());
                return;
            }
        };
        let mut stack = vec![DirectoryFrame {
            path: root.to_path_buf(),
            entries: root_entries,
            guard: None,
        }];
        while let Some(frame) = stack.last_mut() {
            match frame.entries.next() {
                Some(Ok(entry)) => {
                    let path = entry.path();
                    let metadata = match safety::metadata(&path) {
                        Ok(metadata) => metadata,
                        Err(issue) => {
                            record_issue(outcome, &path, issue);
                            continue;
                        }
                    };
                    if let Err(error) = safety::validate_safe_target(&path) {
                        record_issue(outcome, &path, error.into());
                        continue;
                    }
                    if metadata.is_dir() {
                        match open_frame(&path) {
                            Ok(child) => stack.push(child),
                            Err(issue) => record_issue(outcome, &path, issue),
                        }
                    } else {
                        self.clean_file(&path, metadata, min_age_secs, outcome);
                    }
                }
                Some(Err(error)) => record_issue(outcome, &frame.path, error.into()),
                None => {
                    if let Some(frame) = stack.pop() {
                        self.finish_directory(frame, outcome);
                    }
                }
            }
        }
    }

    fn finish_directory(&self, frame: DirectoryFrame, outcome: &mut CleanCategoryOutcome) {
        let DirectoryFrame {
            path,
            entries,
            guard,
        } = frame;
        if self.mode != CleanDeleteMode::Permanent
            || guard.is_none()
            || self.roots_to_keep.contains(&safety::path_key(&path))
        {
            return;
        }
        drop(entries);
        drop(guard);

        // Parent guards are still held. remove_dir cannot traverse or remove
        // files even if the empty directory changes after its guard closes.
        if let Err(issue) = safety::metadata(&path) {
            record_issue(outcome, &path, issue);
            return;
        }
        if let Err(error) = fs::remove_dir(&path) {
            if !matches!(
                error.kind(),
                io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotFound
            ) {
                record_issue(outcome, &path, error.into());
            }
        }
    }

    fn clean_path(&mut self, path: &Path, rule: Option<&Rule>, outcome: &mut CleanCategoryOutcome) {
        let path = match safety::absolute_path(path) {
            Ok(path) => path,
            Err(error) => {
                record_issue(outcome, path, error.into());
                return;
            }
        };
        if self.seen.contains(&safety::path_key(&path)) {
            return;
        }
        let validate = if rule.is_some() {
            safety::validate_safe_target
        } else {
            safety::validate_extra_file
        };
        if let Err(error) = validate(&path) {
            record_issue(outcome, &path, error.into());
            return;
        }

        let target = match safety::inspect(&path) {
            Ok(target) => target,
            Err(issue) => {
                record_issue(outcome, &path, issue);
                return;
            }
        };
        if let Err(error) = validate(&target.path) {
            record_issue(outcome, &target.path, error.into());
            return;
        }
        let min_age_secs = rule.map_or(60, |rule| rule.min_age_secs);
        if target.metadata.is_dir() {
            if rule.is_some_and(|rule| !rule.files_only) {
                self.clean_tree(&target.path, min_age_secs, outcome);
            } else {
                record_issue(
                    outcome,
                    &target.path,
                    CleanerError::BlockedPath(target.path.display().to_string()).into(),
                );
            }
        } else {
            self.clean_file(&target.path, target.metadata.clone(), min_age_secs, outcome);
        }
    }
}

struct DirectoryFrame {
    path: PathBuf,
    entries: ReadDir,
    guard: Option<DirectoryGuard>,
}

fn open_frame(path: &Path) -> Result<DirectoryFrame, PathIssue> {
    let guard = DirectoryGuard::open(path)?;
    let entries = fs::read_dir(path)?;
    Ok(DirectoryFrame {
        path: path.to_path_buf(),
        entries,
        guard: Some(guard),
    })
}

fn empty_outcome(id: &str) -> CleanCategoryOutcome {
    CleanCategoryOutcome {
        category_id: id.to_string(),
        deleted_files: 0,
        freed_bytes: 0,
        skipped_files: 0,
        errors: Vec::new(),
    }
}

fn record_issue(outcome: &mut CleanCategoryOutcome, path: &Path, issue: PathIssue) {
    outcome.skipped_files += 1;
    if outcome.errors.len() < MAX_ERRORS_PER_OUTCOME {
        let description = match issue {
            PathIssue::Reparse(point) => format!("reparse point at {}", point.display()),
            PathIssue::Error(error) => error.to_string(),
        };
        outcome
            .errors
            .push(format!("{}: {description}", path.display()));
    }
}

pub(crate) fn execute(rules: &[Rule], req: &CleanExecuteRequest) -> CleanExecuteResult {
    let start = Instant::now();
    let mut seen_ids = HashSet::new();
    let selected: Vec<_> = req
        .category_ids
        .iter()
        .filter(|id| seen_ids.insert(id.as_str()))
        .map(|id| (id, rules.iter().find(|rule| rule.id == *id)))
        .map(|(id, rule)| (id, rule.map(|rule| (rule, rule.resolve()))))
        .collect();

    let roots_to_keep = selected
        .iter()
        .filter_map(|(_, rule)| rule.as_ref())
        .flat_map(|(_, roots)| roots.paths.iter())
        .map(|path| safety::path_key(path))
        .collect();
    let mut run = Execution {
        mode: req.mode,
        now: SystemTime::now(),
        seen: HashSet::new(),
        roots_to_keep,
    };
    let mut outcomes = Vec::new();
    for (id, selected_rule) in selected {
        let mut outcome = empty_outcome(id);
        if let Some((rule, roots)) = selected_rule {
            for path in &roots.reparse {
                record_issue(&mut outcome, path, PathIssue::Reparse(path.clone()));
            }
            for (path, error) in roots.errors {
                record_issue(&mut outcome, &path, error.into());
            }
            let root_keys: HashSet<_> = roots
                .paths
                .iter()
                .map(|path| safety::path_key(path))
                .collect();
            for path in &roots.paths {
                if !path
                    .ancestors()
                    .skip(1)
                    .any(|parent| root_keys.contains(&safety::path_key(parent)))
                {
                    run.clean_path(path, Some(rule), &mut outcome);
                }
            }
        } else {
            outcome
                .errors
                .push(format!("unknown cleaner category: {id}"));
        }
        outcomes.push(outcome);
    }

    if !req.extra_paths.is_empty() {
        let mut outcome = empty_outcome(EXTRA_PATHS);
        for path in &req.extra_paths {
            run.clean_path(Path::new(path), None, &mut outcome);
        }
        outcomes.push(outcome);
    }

    CleanExecuteResult {
        mode: req.mode,
        duration_ms: start.elapsed().as_millis() as u64,
        total_deleted_files: outcomes.iter().map(|outcome| outcome.deleted_files).sum(),
        total_freed_bytes: outcomes
            .iter()
            .map(|outcome| outcome.freed_bytes)
            .fold(0, u64::saturating_add),
        total_skipped_files: outcomes.iter().map(|outcome| outcome.skipped_files).sum(),
        outcomes,
    }
}

#[cfg(windows)]
pub(crate) fn recycle_file(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_FILESONLY, FOF_NOCONFIRMATION, FOF_NOERRORUI,
        FOF_NORECURSION, FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
    };

    let mut source: Vec<u16> = path.as_os_str().encode_wide().collect();
    // The legacy Shell API is limited to MAX_PATH. Skip before calling it
    // rather than risk truncation or a fallback to permanent deletion.
    if source.len() >= 260 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path too long for Windows Recycle Bin",
        ));
    }
    source.extend([0, 0]);
    if safety::is_reparse_point(path) {
        return Err(io::Error::other("file is a reparse point"));
    }
    // SAFETY: all optional handles and pointers are null, and pFrom points
    // to a live, double-NUL terminated list for this synchronous operation.
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = source.as_ptr();
    operation.fFlags = (FOF_ALLOWUNDO
        | FOF_NOCONFIRMATION
        | FOF_SILENT
        | FOF_NOERRORUI
        | FOF_FILESONLY
        | FOF_NORECURSION
        | FOF_NO_CONNECTED_ELEMENTS) as u16;
    let status = unsafe { SHFileOperationW(&mut operation) };
    if status != 0 || operation.fAnyOperationsAborted != 0 {
        return Err(io::Error::other(format!(
            "Windows Recycle Bin operation failed or was aborted (0x{status:x})"
        )));
    }
    if path.try_exists()? {
        return Err(io::Error::other(
            "file remains after Windows Recycle Bin operation",
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn recycle_file(_: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Windows Recycle Bin is unavailable",
    ))
}
