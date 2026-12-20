use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvis_protocol::{
    CleanCategorySummary, CleanItemPreview, LargeFileEntry, LargeFileScanResult,
};
use rayon::Scope;

use crate::rules::Rule;
use crate::safety::{self, DirectoryGuard, InspectedPath, PathIssue};
use crate::snapshot::{FileStamp, Files, ScanBudget};
use crate::CleanerError;

const PREVIEW_LIMIT: usize = 10;
const MAX_LARGE_FILE_RESULTS: usize = 1_000;
const MIB: u64 = 1024 * 1024;

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct FileItem {
    size_bytes: u64,
    path: PathBuf,
    modified_epoch_secs: u64,
}

struct ScanStats {
    matches: Files,
    files: u64,
    bytes: u64,
    reparse: u64,
    top: BinaryHeap<Reverse<FileItem>>,
}

impl ScanStats {
    fn new() -> Self {
        Self {
            matches: Vec::new(),
            files: 0,
            bytes: 0,
            reparse: 0,
            top: BinaryHeap::new(),
        }
    }

    fn file(&mut self, path: PathBuf, metadata: Metadata, options: &ScanOptions) {
        if !metadata.is_file() || !safety::old_enough(&metadata, options.now, options.min_age_secs)
        {
            return;
        }
        // Large file rankings do not participate in category snapshots.
        if let Some(budget) = options.budget {
            let Some(stamp) = FileStamp::read(&path, &metadata) else {
                return;
            };
            if budget.reserve() {
                self.matches.push((path.clone(), stamp));
            }
        }
        let size_bytes = metadata.len();
        self.files += 1;
        self.bytes = self.bytes.saturating_add(size_bytes);
        if options.limit != 0 && options.min_size.is_none_or(|minimum| size_bytes > minimum) {
            let modified_epoch_secs = metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_secs());
            self.keep(
                FileItem {
                    path,
                    size_bytes,
                    modified_epoch_secs,
                },
                options.limit,
            );
        }
    }

    fn keep(&mut self, item: FileItem, limit: usize) {
        if self.top.len() < limit {
            self.top.push(Reverse(item));
        } else if let Some(mut smallest) = self.top.peek_mut() {
            if item > smallest.0 {
                *smallest = Reverse(item);
            }
        }
    }

    fn merge(&mut self, other: Self, limit: usize) {
        self.matches.extend(other.matches);
        self.files += other.files;
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.reparse += other.reparse;
        for Reverse(item) in other.top {
            self.keep(item, limit);
        }
    }

    fn sorted_items(self) -> impl Iterator<Item = FileItem> {
        self.top
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse(item)| item)
    }
}

struct ScanOptions<'a> {
    budget: Option<&'a ScanBudget>,
    now: SystemTime,
    min_age_secs: u64,
    min_size: Option<u64>,
    limit: usize,
    blocked: fn(&Path) -> bool,
}

enum DirChain {
    Root {
        _root: InspectedPath,
    },
    Child {
        _parent: Arc<DirChain>,
        _directory: DirectoryGuard,
    },
}

fn scan_directory<'scope>(
    scope: &Scope<'scope>,
    path: &Path,
    chain: Arc<DirChain>,
    options: &'scope ScanOptions,
    total: &'scope Mutex<ScanStats>,
) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    let mut stats = ScanStats::new();
    for entry in entries.flatten() {
        let child = entry.path();
        if (options.blocked)(&child) {
            continue;
        }
        let metadata = match safety::metadata(&child) {
            Ok(metadata) => metadata,
            Err(PathIssue::Reparse(_)) => {
                stats.reparse += 1;
                continue;
            }
            Err(PathIssue::Error(_)) => continue,
        };
        if metadata.is_dir() {
            let parent = Arc::clone(&chain);
            scope.spawn(move |scope| match DirectoryGuard::open(&child) {
                Ok(directory) => {
                    let chain = Arc::new(DirChain::Child {
                        _parent: parent,
                        _directory: directory,
                    });
                    scan_directory(scope, &child, chain, options, total);
                }
                Err(PathIssue::Reparse(_)) => {
                    total.lock().expect("scan statistics lock").reparse += 1
                }
                Err(PathIssue::Error(_)) => {}
            });
        } else {
            stats.file(child, metadata, options);
        }
    }
    total
        .lock()
        .expect("scan statistics lock")
        .merge(stats, options.limit);
}

fn scan_roots(paths: &[PathBuf], options: &ScanOptions) -> ScanStats {
    let total = Mutex::new(ScanStats::new());
    rayon::scope(|scope| {
        for path in paths {
            let total = &total;
            scope.spawn(move |scope| {
                let root = match safety::inspect(path) {
                    Ok(root) => root,
                    Err(PathIssue::Reparse(_)) => {
                        total.lock().expect("scan statistics lock").reparse += 1;
                        return;
                    }
                    Err(PathIssue::Error(_)) => return,
                };
                if (options.blocked)(&root.path) {
                    return;
                }
                if root.metadata.is_dir() {
                    let path = root.path.clone();
                    scan_directory(
                        scope,
                        &path,
                        Arc::new(DirChain::Root { _root: root }),
                        options,
                        total,
                    );
                } else {
                    let mut stats = ScanStats::new();
                    stats.file(root.path.clone(), root.metadata.clone(), options);
                    total
                        .lock()
                        .expect("scan statistics lock")
                        .merge(stats, options.limit);
                }
            });
        }
    });
    total.into_inner().expect("scan statistics lock")
}

pub(crate) fn scan_rule(
    rule: &Rule,
    now: SystemTime,
    budget: &ScanBudget,
) -> (CleanCategorySummary, Files) {
    let resolved = rule.resolve();
    let keys: HashSet<_> = resolved
        .paths
        .iter()
        .map(|path| safety::path_key(path))
        .collect();
    let scan_paths: Vec<_> = resolved
        .paths
        .iter()
        .filter(|path| {
            !path
                .ancestors()
                .skip(1)
                .any(|parent| keys.contains(&safety::path_key(parent)))
        })
        .cloned()
        .collect();
    let mut stats = scan_roots(
        &scan_paths,
        &ScanOptions {
            budget: Some(budget),
            now,
            min_age_secs: rule.min_age_secs,
            min_size: None,
            limit: PREVIEW_LIMIT,
            blocked: |path| safety::validate_safe_target(path).is_err(),
        },
    );
    let matches = std::mem::take(&mut stats.matches);
    let summary = CleanCategorySummary {
        id: rule.id.clone(),
        name: rule.name.clone(),
        group: rule.group.clone(),
        description: rule.description.clone(),
        risk: rule.risk,
        default_selected: rule.default_selected,
        file_count: stats.files,
        total_bytes: stats.bytes,
        skipped_reparse_count: stats.reparse + resolved.reparse.len() as u64,
        matched_roots: resolved
            .paths
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        top_items: stats
            .sorted_items()
            .map(|item| CleanItemPreview {
                path: item.path.display().to_string(),
                size_bytes: item.size_bytes,
                modified_epoch_secs: item.modified_epoch_secs,
            })
            .collect(),
    };
    (summary, matches)
}

pub(crate) fn scan_large_files(
    root_path: &Path,
    min_size_mb: u64,
    limit: usize,
) -> Result<LargeFileScanResult, CleanerError> {
    let start = Instant::now();
    safety::validate_scan_root(root_path)?;
    let root = match safety::inspect(root_path) {
        Ok(root) => root,
        Err(PathIssue::Reparse(point)) => {
            return Err(CleanerError::BlockedPath(point.display().to_string()))
        }
        Err(PathIssue::Error(error)) => return Err(error),
    };
    safety::validate_scan_root(&root.path)?;
    if !root.metadata.is_dir() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotADirectory).into());
    }
    let stats = scan_roots(
        std::slice::from_ref(&root.path),
        &ScanOptions {
            budget: None,
            now: SystemTime::now(),
            min_age_secs: 0,
            min_size: Some(min_size_mb.saturating_mul(MIB)),
            limit: limit.min(MAX_LARGE_FILE_RESULTS),
            blocked: safety::is_sensitive_scan_dir,
        },
    );
    Ok(LargeFileScanResult {
        root_path: root_path.display().to_string(),
        duration_ms: start.elapsed().as_millis() as u64,
        scanned_files: stats.files,
        entries: stats
            .sorted_items()
            .map(|item| LargeFileEntry {
                extension: item
                    .path
                    .extension()
                    .map(|extension| extension.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: item.path.display().to_string(),
                size_bytes: item.size_bytes,
                modified_epoch_secs: item.modified_epoch_secs,
            })
            .collect(),
    })
}
