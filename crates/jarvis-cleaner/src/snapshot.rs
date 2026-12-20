use std::collections::{HashMap, VecDeque};
use std::fs::Metadata;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvis_protocol::{CleanCategorySummary, CleanExecuteRequest, CleanScanResult};

use crate::CleanerError;

#[cfg(not(windows))]
#[repr(C)]
#[derive(PartialEq, Eq)]
pub(crate) struct FileStamp {
    volume: u64,
    index: u64,
    size: u64,
    modified: [i64; 2],
    changed: [i64; 2],
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
pub(crate) struct FileStamp {
    size: u64,
    modified: SystemTime,
    volume: u64,
    index: u64,
    created: u64,
    changed: i64,
}

impl FileStamp {
    #[cfg(not(windows))]
    pub(crate) fn read(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;

        if !metadata.is_file() || metadata.nlink() != 1 {
            return None;
        }
        Some(Self {
            size: metadata.len(),
            modified: [metadata.mtime(), metadata.mtime_nsec()],
            volume: metadata.dev(),
            index: metadata.ino(),
            changed: [metadata.ctime(), metadata.ctime_nsec()],
        })
    }

    #[cfg(windows)]
    pub(crate) fn read(path: &Path, metadata: &Metadata) -> Option<Self> {
        let file = crate::safety::pin_file(path).ok()?;
        Self::from_handle(&file, metadata)
    }

    #[cfg(windows)]
    pub(crate) fn from_handle(file: &std::fs::File, metadata: &Metadata) -> Option<Self> {
        use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
        };

        let opened = file.metadata().ok()?;
        if !opened.is_file()
            || opened.len() != metadata.len()
            || opened.last_write_time() != metadata.last_write_time()
            || opened.creation_time() != metadata.creation_time()
        {
            return None;
        }
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        let mut basic = std::mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
        // SAFETY: the handle stays live and both API calls must initialize their buffers.
        let (info, basic) = unsafe {
            if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0
                || GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    basic.as_mut_ptr().cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                ) == 0
            {
                return None;
            }
            (info.assume_init(), basic.assume_init())
        };
        if basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
        Some(Self {
            size: opened.len(),
            modified: opened.modified().ok()?,
            volume: u64::from(info.dwVolumeSerialNumber),
            index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            created: opened.creation_time(),
            changed: basic.ChangeTime,
        })
    }
}

pub(crate) type Files = Vec<(PathBuf, FileStamp)>;
pub(crate) type Snapshot = HashMap<String, Files>;
const CAPACITY: usize = 8;
const MAX_SCAN_FILES: usize = 250_000;
const MAX_CACHED_FILES: usize = 500_000;
const OVERSIZE_PREFIX: &str = "oversize-";

// Shared by every category and Rayon worker of one scan. Keep counting and
// ranking once the budget runs out, without allocating more snapshot paths.
#[derive(Default)]
pub(crate) struct ScanBudget(AtomicUsize);

impl ScanBudget {
    pub(crate) fn reserve(&self) -> bool {
        self.0.fetch_add(1, Ordering::Relaxed) < MAX_SCAN_FILES
    }
}

struct Cached {
    id: String,
    count: usize,
    files: Arc<Snapshot>,
}

type History = VecDeque<Cached>;

fn insert(cache: &mut History, new: Cached) {
    let mut total = cache.iter().map(|item| item.count).sum::<usize>() + new.count;
    while cache.len() >= CAPACITY || total > MAX_CACHED_FILES {
        total -= cache.pop_front().expect("single scan fits in cache").count;
    }
    cache.push_back(new);
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
// Scan and execute IPC calls use different engines. Never hold this lock for file I/O.
static HISTORY: Mutex<History> = Mutex::new(VecDeque::new());

fn history() -> Result<std::sync::MutexGuard<'static, History>, CleanerError> {
    HISTORY
        .lock()
        .map_err(|_| std::io::Error::other("cleaner snapshot lock poisoned").into())
}

pub(crate) fn publish(
    start: Instant,
    scans: Vec<(CleanCategorySummary, Files)>,
) -> Result<CleanScanResult, CleanerError> {
    let mut snapshot = Snapshot::new();
    let mut categories = Vec::with_capacity(scans.len());
    for (category, files) in scans {
        snapshot.insert(category.id.clone(), files);
        categories.push(category);
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut scan_id = format!("{timestamp}-{}-{sequence}", std::process::id());
    let total_files = categories.iter().map(|c| c.file_count).sum::<u64>();
    if total_files > MAX_SCAN_FILES as u64 {
        // Return a non-executable identifier without retaining partial results
        // or an ever-growing list of rejected scans.
        scan_id.insert_str(0, OVERSIZE_PREFIX);
    } else {
        if categories
            .iter()
            .any(|c| snapshot[&c.id].len() as u64 != c.file_count)
        {
            return Err(CleanerError::SnapshotMismatch);
        }
        let entry = Cached {
            id: scan_id.clone(),
            count: total_files as usize,
            files: Arc::new(snapshot),
        };
        insert(&mut *history()?, entry);
    }
    Ok(CleanScanResult {
        scan_id,
        duration_ms: start.elapsed().as_millis() as u64,
        total_files,
        total_bytes: categories
            .iter()
            .map(|c| c.total_bytes)
            .fold(0, u64::saturating_add),
        categories,
    })
}

pub(crate) fn lookup(req: &CleanExecuteRequest) -> Result<Option<Arc<Snapshot>>, CleanerError> {
    let Some(scan_id) = &req.scan_id else {
        return Ok(None);
    };
    if scan_id.starts_with(OVERSIZE_PREFIX) {
        return Err(CleanerError::SnapshotTooLarge);
    }
    let snapshot = history()?
        .iter()
        .find(|entry| &entry.id == scan_id)
        .map(|entry| Arc::clone(&entry.files))
        .ok_or(CleanerError::SnapshotExpired)?;
    if !req.extra_paths.is_empty() || req.category_ids.iter().any(|id| !snapshot.contains_key(id)) {
        return Err(CleanerError::SnapshotMismatch);
    }
    Ok(Some(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_protocol::{CleanDeleteMode, CleanRiskLevel};

    #[test]
    fn total_file_budget_evicts_multiple_oldest_snapshots() {
        let mut cache = History::new();
        for (id, count) in [
            ("a", 100_000),
            ("b", 100_000),
            ("c", 100_000),
            ("d", 200_000),
        ] {
            insert(
                &mut cache,
                Cached {
                    id: id.into(),
                    count,
                    files: Arc::default(),
                },
            );
        }
        assert_eq!(cache.len(), 4);
        insert(
            &mut cache,
            Cached {
                id: "e".into(),
                count: MAX_SCAN_FILES,
                files: Arc::default(),
            },
        );
        assert_eq!(
            cache.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["d", "e"]
        );
        assert_eq!(cache.iter().map(|c| c.count).sum::<usize>(), 450_000);
    }

    #[test]
    fn oversized_scan_preserves_counts_but_never_authorizes_partial_cleanup() {
        let budget = ScanBudget(AtomicUsize::new(MAX_SCAN_FILES - 1));
        assert!(budget.reserve());
        assert!(!budget.reserve());
        let category = CleanCategorySummary {
            id: "large".into(),
            name: "Large".into(),
            group: "test".into(),
            description: String::new(),
            risk: CleanRiskLevel::Safe,
            default_selected: false,
            file_count: MAX_SCAN_FILES as u64 + 1,
            total_bytes: 123,
            skipped_reparse_count: 0,
            matched_roots: vec![],
            top_items: vec![],
        };
        let scan = publish(Instant::now(), vec![(category, vec![])]).unwrap();
        assert_eq!((scan.total_files, scan.total_bytes), (250_001, 123));
        assert!(!history()
            .unwrap()
            .iter()
            .any(|item| item.id == scan.scan_id));
        let req = CleanExecuteRequest {
            scan_id: Some(scan.scan_id),
            category_ids: vec!["large".into()],
            extra_paths: vec![],
            mode: CleanDeleteMode::Permanent,
        };
        assert!(matches!(lookup(&req), Err(CleanerError::SnapshotTooLarge)));
    }
}
