//! Parallel Windows cleaner with a configurable ruleset.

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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvis_protocol::{
    CleanExecuteRequest, CleanExecuteResult, CleanScanResult, LargeFileScanResult,
};
#[cfg(windows)]
use rayon::prelude::*;
use thiserror::Error;

static SCAN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum CleanerError {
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
        let categories: Vec<_> = self
            .rules
            .par_iter()
            .map(|rule| scanner::scan_rule(rule, now))
            .collect();
        let timestamp = now
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let sequence = SCAN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        Ok(CleanScanResult {
            scan_id: format!("{timestamp}-{}-{sequence}", std::process::id()),
            duration_ms: start.elapsed().as_millis() as u64,
            total_files: categories.iter().map(|category| category.file_count).sum(),
            total_bytes: categories
                .iter()
                .map(|category| category.total_bytes)
                .fold(0, u64::saturating_add),
            categories,
        })
    }

    pub fn scan_large_files(
        &self,
        root_path: &Path,
        min_size_mb: u64,
        limit: usize,
    ) -> Result<LargeFileScanResult, CleanerError> {
        scanner::scan_large_files(root_path, min_size_mb, limit)
    }

    pub fn execute(&self, req: &CleanExecuteRequest) -> Result<CleanExecuteResult, CleanerError> {
        let _guard = self
            .execution
            .lock()
            .map_err(|_| std::io::Error::other("cleaner execution lock poisoned"))?;
        Ok(executor::execute(&self.rules, req))
    }
}

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub use unix::*;
