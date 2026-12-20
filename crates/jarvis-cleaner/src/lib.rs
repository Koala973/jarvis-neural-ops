//! Platform cleaners with a shared process-local scan history.

mod snapshot;

#[cfg(windows)]
mod disk_slim;
#[cfg(windows)]
mod executor;
#[cfg(windows)]
mod registry_clean;
#[cfg(windows)]
mod registry_io;
#[cfg(windows)]
mod uninstaller;
#[cfg(windows)]
pub use registry_io::{rollback_registry_hygiene_backup, RegistryBackup};
#[cfg(windows)]
mod rules;
#[cfg(windows)]
mod safety;
#[cfg(windows)]
mod scanner;

#[cfg(test)]
#[cfg(windows)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use jarvis_protocol::{
    CleanExecuteRequest, CleanExecuteResult, CleanScanResult, LargeFileScanResult,
};
#[cfg(windows)]
use rayon::prelude::*;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CleanerError {
    #[error("本次扫描文件过多，无法保存完整快照。请按分类缩小范围或分批清理后重新扫描")]
    SnapshotTooLarge,
    #[error("扫描快照已过期或不存在，请重新扫描")]
    SnapshotExpired,
    #[error("清理范围与扫描快照不符，请重新扫描")]
    SnapshotMismatch,
    #[error("rules load failed: {0}")]
    RulesLoad(String),
    #[error("unsafe path blocked: {0}")]
    BlockedPath(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(windows)]
pub struct CleanerEngine {
    rules_path: Option<PathBuf>,
    rules: Vec<rules::Rule>,
    execution: Mutex<()>,
}

#[cfg(windows)]
impl CleanerEngine {
    /// Start with the embedded rules. Only a restrictive overlay next to the
    /// executable can affect the defaults.
    pub fn new_default() -> Result<Self, CleanerError> {
        let executable = std::env::current_exe()?;
        Self::defaults_for_executable(&executable)
    }

    fn defaults_for_executable(executable: &Path) -> Result<Self, CleanerError> {
        let mut rules = rules::parse(rules::EMBEDDED_RULES)?;
        let rules_path = rules::apply_overlay(executable, &mut rules)?;
        Ok(Self {
            rules_path,
            rules,
            execution: Mutex::new(()),
        })
    }

    /// Load ruleset from an explicit TOML file path.
    pub fn from_rules_file(path: impl AsRef<Path>) -> Result<Self, CleanerError> {
        let path = path.as_ref();
        Ok(Self {
            rules_path: Some(path.to_path_buf()),
            rules: rules::load(path)?,
            execution: Mutex::new(()),
        })
    }

    pub fn rules_path(&self) -> Option<&Path> {
        self.rules_path.as_deref()
    }

    pub fn scan_all(&self) -> Result<CleanScanResult, CleanerError> {
        let start = Instant::now();
        let now = SystemTime::now();
        let budget = snapshot::ScanBudget::default();
        let scans = self
            .rules
            .par_iter()
            .map(|rule| scanner::scan_rule(rule, now, &budget))
            .collect();
        snapshot::publish(start, scans)
    }

    pub fn scan_large_files(
        &self,
        root_path: &Path,
        min_size_mb: u64,
        limit: usize,
    ) -> Result<LargeFileScanResult, CleanerError> {
        scanner::scan_large_files(root_path, min_size_mb, limit)
    }
}

impl CleanerEngine {
    pub fn execute(&self, req: &CleanExecuteRequest) -> Result<CleanExecuteResult, CleanerError> {
        let _guard = self
            .execution
            .lock()
            .map_err(|_| std::io::Error::other("cleaner execution lock poisoned"))?;
        let snapshot = snapshot::lookup(req)?;
        #[cfg(windows)]
        return Ok(executor::execute(&self.rules, req, snapshot.as_deref()));
        #[cfg(not(windows))]
        self.execute_inner(req, snapshot.as_deref())
    }
}

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub use unix::*;
