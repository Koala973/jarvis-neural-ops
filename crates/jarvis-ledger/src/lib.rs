//! Reversible transaction ledger and crash-recovery guard.
//! Owned by Worker `p2-ledger`. Keep public API signatures stable.
#![deny(unsafe_code)]

mod integrity;
#[allow(unsafe_code)]
#[cfg_attr(not(windows), path = "key_unix.rs")]
mod key;

mod storage;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use storage::{PersistedState, Session};

use jarvis_protocol::{
    CrashRecoveryReport, LedgerCategory, LedgerCheckpoint, LedgerEntry, LedgerSnapshot,
    LedgerStatus, RollbackOutcome,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("ledger io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ledger serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ledger entry not found: {0}")]
    NotFound(String),
    #[error("ledger entry is not reversible: {0}")]
    NotReversible(String),
    #[error("invalid ledger state: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct NewLedgerRecord {
    pub checkpoint_id: Option<String>,
    pub category: LedgerCategory,
    pub title: String,
    pub target: String,
    pub previous_value: Option<String>,
    pub applied_value: String,
    pub reversible: bool,
    pub auto_restore_on_crash: bool,
}

// Serialize mutations across engine calls, but let the engine read the last durable snapshot.
// Restore callbacks must not re-enter mutating APIs. They should be idempotent in case the
// process exits between the external restore and the corresponding state.json replacement.
pub struct LedgerStore {
    root: PathBuf,
    session_id: String,
    previous: Option<Session>,
    key: [u8; 32],
    writer: Mutex<Option<File>>,
    state: Mutex<PersistedState>,
}

impl LedgerStore {
    pub fn open(data_dir: &Path) -> Result<Self, LedgerError> {
        let root = data_dir.join("ledger");
        let storage::Opened {
            writer,
            state,
            session_id,
            previous,
            key,
        } = storage::open(&root)?;
        Ok(Self {
            root,
            session_id,
            previous,
            key,
            writer: Mutex::new(Some(writer)),
            state: Mutex::new(state),
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    fn writer(&self) -> Result<MutexGuard<'_, Option<File>>, LedgerError> {
        let guard = self
            .writer
            .lock()
            .map_err(|_| LedgerError::Invalid("interrupted writer".into()))?;
        if guard.is_none() {
            return Err(LedgerError::Invalid("session already closed".into()));
        }
        Ok(guard)
    }

    fn state(&self) -> MutexGuard<'_, PersistedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // The caller holds the writer gate. Only publish a change after the replace succeeds.
    fn commit<T>(
        &self,
        edit: impl FnOnce(&mut PersistedState) -> Result<T, LedgerError>,
    ) -> Result<T, LedgerError> {
        let mut next = self.state().clone();
        let result = edit(&mut next)?;
        next.prune();
        next.save(&self.root, &self.key)?;
        *self.state() = next;
        Ok(result)
    }

    pub fn record_applied(&self, rec: NewLedgerRecord) -> Result<LedgerEntry, LedgerError> {
        let _writer = self.writer()?;
        self.commit(|state| {
            let (id, timestamp_ms) = state.allocate("le")?;
            if let Some(cp_id) = &rec.checkpoint_id {
                let cp = state.checkpoint_mut(cp_id)?;
                if cp.rolled_back {
                    return Err(LedgerError::Invalid(format!(
                        "checkpoint already closed: {cp_id}"
                    )));
                }
                cp.entry_ids.push(id.clone());
            }
            let entry = LedgerEntry {
                id,
                timestamp_ms,
                session_id: self.session_id.clone(),
                checkpoint_id: rec.checkpoint_id,
                category: rec.category,
                title: rec.title,
                target: rec.target,
                previous_value: rec.previous_value,
                applied_value: rec.applied_value,
                reversible: rec.reversible,
                auto_restore_on_crash: rec.auto_restore_on_crash,
                status: LedgerStatus::Applied,
                error: None,
            };
            state.entries.push(entry.clone());
            Ok(entry)
        })
    }

    pub fn create_checkpoint(
        &self,
        name: impl Into<String>,
    ) -> Result<LedgerCheckpoint, LedgerError> {
        let name = name.into();
        let _writer = self.writer()?;
        self.commit(|state| {
            let (id, created_at_ms) = state.allocate("cp")?;
            let cp = LedgerCheckpoint {
                id,
                name,
                created_at_ms,
                entry_ids: Vec::new(),
                rolled_back: false,
            };
            state.checkpoints.push(cp.clone());
            Ok(cp)
        })
    }

    pub fn snapshot(&self) -> LedgerSnapshot {
        let state = self.state();
        LedgerSnapshot {
            session_id: self.session_id.clone(),
            entries: state.entries.iter().rev().cloned().collect(),
            checkpoints: state.checkpoints.iter().rev().cloned().collect(),
            last_crash_recovery: state.last_crash_recovery.clone(),
        }
    }

    pub fn get_entry(&self, id: &str) -> Result<LedgerEntry, LedgerError> {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| LedgerError::NotFound(id.into()))
    }

    pub fn get_checkpoint(&self, id: &str) -> Result<LedgerCheckpoint, LedgerError> {
        self.state()
            .checkpoints
            .iter()
            .find(|cp| cp.id == id)
            .cloned()
            .ok_or_else(|| LedgerError::NotFound(id.into()))
    }

    pub fn mark_rolled_back(&self, entry_id: &str) -> Result<LedgerEntry, LedgerError> {
        let _writer = self.writer()?;
        let entry = self.get_entry(entry_id)?;
        if entry.status == LedgerStatus::RolledBack {
            return Ok(entry);
        }
        validate_restore(&entry)?;
        self.finish_restore(entry_id, None)
    }

    fn finish_restore(&self, id: &str, error: Option<String>) -> Result<LedgerEntry, LedgerError> {
        self.commit(|state| {
            let entry = state
                .entries
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or_else(|| LedgerError::NotFound(id.into()))?;
            if error.is_none() {
                entry.status = LedgerStatus::RolledBack;
            }
            entry.error = error;
            Ok(entry.clone())
        })
    }

    pub fn mark_checkpoint_rolled_back(&self, checkpoint_id: &str) -> Result<(), LedgerError> {
        let _writer = self.writer()?;
        self.close_checkpoint(checkpoint_id)
    }

    fn close_checkpoint(&self, id: &str) -> Result<(), LedgerError> {
        self.commit(|state| {
            if state.outstanding(id) {
                return Err(LedgerError::Invalid(format!(
                    "checkpoint still has outstanding entries: {id}"
                )));
            }
            state.checkpoint_mut(id)?.rolled_back = true;
            Ok(())
        })
    }

    pub fn pending_crash_entries(&self) -> Vec<LedgerEntry> {
        let Some(previous) = &self.previous else {
            return Vec::new();
        };
        self.state()
            .entries
            .iter()
            .rev()
            .filter(|e| {
                e.status == LedgerStatus::Applied
                    && e.reversible
                    && e.auto_restore_on_crash
                    && previous.includes(&e.session_id)
            })
            .cloned()
            .collect()
    }

    pub fn run_crash_recovery<F>(&self, restore_fn: F) -> Result<CrashRecoveryReport, LedgerError>
    where
        F: Fn(&LedgerEntry) -> Result<String, String>,
    {
        let _writer = self.writer()?;
        let mut report = CrashRecoveryReport {
            had_unclean_shutdown: self.previous.is_some(),
            previous_session_id: self.previous.as_ref().map(|p| p.session_id.clone()),
            recovered_count: 0,
            failed_count: 0,
            messages: Vec::new(),
        };
        if self.previous.is_none() {
            return Ok(report);
        }
        for entry in self.pending_crash_entries() {
            match self.restore(&entry, &restore_fn)? {
                Ok(message) => {
                    report.recovered_count += 1;
                    report.messages.push(format!("{}: {message}", entry.id));
                }
                Err(error) => {
                    report.failed_count += 1;
                    report.messages.push(error);
                }
            }
        }
        self.commit(|state| {
            state.last_crash_recovery = Some(report.clone());
            Ok(report)
        })
    }

    // An engine failure is retryable. A failure to persist its result must stop the batch.
    fn restore<F>(
        &self,
        entry: &LedgerEntry,
        restore_fn: &F,
    ) -> Result<Result<String, String>, LedgerError>
    where
        F: Fn(&LedgerEntry) -> Result<String, String>,
    {
        // Only dispatch the in-memory snapshot that matches the signed disk state.
        self.state().verify_current(&self.root, &self.key)?;
        let result = restore_fn(entry);
        self.finish_restore(&entry.id, result.as_ref().err().cloned())?;
        Ok(result.map_err(|err| format!("{}: {err}", entry.id)))
    }

    pub fn rollback_entry<F>(
        &self,
        entry_id: &str,
        restore_fn: F,
    ) -> Result<RollbackOutcome, LedgerError>
    where
        F: Fn(&LedgerEntry) -> Result<String, String>,
    {
        let _writer = self.writer()?;
        let entry = self.get_entry(entry_id)?;
        if entry.status != LedgerStatus::RolledBack {
            validate_restore(&entry)?;
        }
        self.rollback(vec![entry], restore_fn)
    }

    pub fn rollback_checkpoint<F>(
        &self,
        checkpoint_id: &str,
        restore_fn: F,
    ) -> Result<RollbackOutcome, LedgerError>
    where
        F: Fn(&LedgerEntry) -> Result<String, String>,
    {
        let _writer = self.writer()?;
        let cp = self.get_checkpoint(checkpoint_id)?;
        // Capture membership before the first commit can prune old, already-restored entries.
        let entries = cp
            .entry_ids
            .iter()
            .rev()
            .map(|id| self.get_entry(id))
            .collect::<Result<Vec<_>, _>>()?;
        let outcome = self.rollback(entries, restore_fn)?;
        if !cp.rolled_back && outcome.errors.is_empty() && !self.state().outstanding(checkpoint_id)
        {
            self.close_checkpoint(checkpoint_id)?;
        }
        Ok(outcome)
    }

    fn rollback<F>(
        &self,
        entries: Vec<LedgerEntry>,
        restore_fn: F,
    ) -> Result<RollbackOutcome, LedgerError>
    where
        F: Fn(&LedgerEntry) -> Result<String, String>,
    {
        let mut outcome = RollbackOutcome {
            rolled_back_ids: Vec::new(),
            skipped_ids: Vec::new(),
            errors: Vec::new(),
        };
        for entry in entries {
            if entry.status != LedgerStatus::Applied || !entry.reversible {
                outcome.skipped_ids.push(entry.id);
                continue;
            }
            match self.restore(&entry, &restore_fn)? {
                Ok(_) => outcome.rolled_back_ids.push(entry.id),
                Err(error) => outcome.errors.push(error),
            }
        }
        Ok(outcome)
    }

    pub fn mark_clean_shutdown(&self) -> Result<(), LedgerError> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| LedgerError::Invalid("interrupted writer".into()))?;
        if writer.is_some() {
            self.state().verify_current(&self.root, &self.key)?;
            // A clean exit closes this session only. A failed restore from a
            // previous crash still needs another attempt on the next open.
            let unfinished = !self.pending_crash_entries().is_empty();
            self.commit(|state| {
                state.active_session = if unfinished {
                    self.previous.clone()
                } else {
                    None
                };
                Ok(())
            })?;
            *writer = None;
        }
        Ok(())
    }
}

fn validate_restore(entry: &LedgerEntry) -> Result<(), LedgerError> {
    if !entry.reversible {
        return Err(LedgerError::NotReversible(entry.id.clone()));
    }
    if entry.status != LedgerStatus::Applied {
        return Err(LedgerError::Invalid(format!(
            "entry is not applied: {}",
            entry.id
        )));
    }
    Ok(())
}
