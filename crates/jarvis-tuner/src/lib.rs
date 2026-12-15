//! Daily Windows device tuning engine (power plans, memory purge, startup items,
//! EcoQoS process governance, and reversible scene presets).
//! Owned by Worker `p2-tuner`. Keep public API signatures stable.

use jarvis_ledger::LedgerStore;
use jarvis_protocol::{
    LedgerEntry, MemoryPurgeResult, ScenePresetId, TunerActionResult, TunerSnapshot,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TunerError {
    #[error("protected process cannot be governed: {0}")]
    ProtectedProcess(String),
    #[error("item not found: {0}")]
    NotFound(String),
    #[error("administrator privileges required: {0}")]
    RequiresAdmin(String),
    #[error("system operation failed: {0}")]
    System(String),
    #[error("ledger error: {0}")]
    Ledger(#[from] jarvis_ledger::LedgerError),
}

#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod power;
#[cfg(windows)]
mod process_gov;
mod rules;
#[cfg(windows)]
mod startup;

use jarvis_ledger::{LedgerError, NewLedgerRecord};
use jarvis_protocol::LedgerCategory;
use process_gov::Processes;
use rules::Rules;
use std::sync::{Mutex, MutexGuard};

fn system(error: impl std::fmt::Display) -> TunerError {
    TunerError::System(error.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn compensate<T>(error: TunerError, restore: Result<(), TunerError>) -> Result<T, TunerError> {
    match restore {
        Ok(()) => Err(error),
        Err(other) => Err(system(format!("{error}，还原失败 ({other})"))),
    }
}

struct Journal<'a> {
    store: &'a LedgerStore,
    checkpoint: Option<String>,
}
impl<'a> Journal<'a> {
    fn new(store: &'a LedgerStore) -> Self {
        Self {
            store,
            checkpoint: None,
        }
    }
    fn record(
        &self,
        category: LedgerCategory,
        title: &str,
        target: &str,
        previous_value: Option<String>,
        applied_value: String,
    ) -> Result<Option<String>, TunerError> {
        let rec = NewLedgerRecord {
            checkpoint_id: self.checkpoint.clone(),
            category,
            title: title.into(),
            target: target.into(),
            previous_value,
            applied_value,
            reversible: category != LedgerCategory::Memory,
            auto_restore_on_crash: matches!(
                category,
                LedgerCategory::PowerPlan | LedgerCategory::Process
            ),
        };
        match self.store.record_applied(rec) {
            Ok(entry) => Ok(Some(entry.id)),
            Err(LedgerError::Invalid(msg)) if msg == "stub" => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
    fn result(&self, message: &str, id: Option<String>) -> TunerActionResult {
        TunerActionResult {
            ok: true,
            message: if self.store.session_id() == "stub-session" && self.checkpoint.is_none() {
                format!("{message}（账本尚未接入，无法自动回滚）")
            } else {
                message.into()
            },
            ledger_entry_id: id,
            checkpoint_id: self.checkpoint.clone(),
        }
    }
}

pub struct TunerEngine {
    rules: Rules,
    processes: Processes,
    active_scene: Mutex<ScenePresetId>,
    #[cfg(not(windows))]
    awake: Mutex<Option<unix::Awake>>,
    // Serializes compound switches with individual writes and rollback.
    operation: Mutex<()>,
}

impl TunerEngine {
    pub fn new_default() -> Result<Self, TunerError> {
        Ok(Self {
            rules: Rules::load()?,
            processes: Processes::default(),
            active_scene: Mutex::default(),
            #[cfg(not(windows))]
            awake: Mutex::default(),
            operation: Mutex::new(()),
        })
    }

    pub fn snapshot(&self) -> TunerSnapshot {
        let _guard = lock(&self.operation);
        let (processes, suppressed_pids) = self.processes.top(&self.rules);
        let (memory_available_bytes, memory_total_bytes) = memory::sample().unwrap_or_default();
        TunerSnapshot {
            power_plans: power::list().unwrap_or_default(),
            active_scene: *lock(&self.active_scene),
            startup_items: startup::list(),
            processes,
            suppressed_pids,
            memory_available_bytes,
            memory_total_bytes,
            protected_rule_count: self.rules.count(),
        }
    }

    pub fn set_power_plan(
        &self,
        guid: &str,
        ledger: &LedgerStore,
    ) -> Result<TunerActionResult, TunerError> {
        let _guard = lock(&self.operation);
        power::set(guid, &Journal::new(ledger))
    }

    pub fn purge_memory(
        &self,
        include_standby: bool,
        ledger: &LedgerStore,
    ) -> Result<MemoryPurgeResult, TunerError> {
        let _guard = lock(&self.operation);
        memory::purge(
            &self.processes,
            &self.rules,
            include_standby,
            &Journal::new(ledger),
        )
    }

    pub fn set_startup_enabled(
        &self,
        id: &str,
        enabled: bool,
        ledger: &LedgerStore,
    ) -> Result<TunerActionResult, TunerError> {
        let _guard = lock(&self.operation);
        startup::set(id, enabled, &Journal::new(ledger))
    }

    pub fn set_process_suppressed(
        &self,
        pid: u32,
        suppressed: bool,
        ledger: &LedgerStore,
    ) -> Result<TunerActionResult, TunerError> {
        let _guard = lock(&self.operation);
        self.processes
            .set(&self.rules, pid, suppressed, &Journal::new(ledger), false)
    }

    pub fn apply_scene(
        &self,
        preset: ScenePresetId,
        ledger: &LedgerStore,
    ) -> Result<TunerActionResult, TunerError> {
        use ScenePresetId::*;
        let _guard = lock(&self.operation);
        let previous = *lock(&self.active_scene);
        #[cfg(not(windows))]
        let awake = unix::Awake::for_scene(preset)?;
        let title = match preset {
            Balanced => "平衡",
            Focus => "专注",
            Performance => "性能",
            Quiet => "安静",
        };
        let mut journal = Journal::new(ledger);
        let mut messages = vec![];
        match ledger.create_checkpoint(format!("切换场景 · {title}")) {
            Ok(checkpoint) => journal.checkpoint = Some(checkpoint.id),
            Err(LedgerError::Invalid(msg)) if msg == "stub" => {
                messages.push("账本尚未接入，未创建检查点".to_owned())
            }
            Err(err) => return Err(err.into()),
        }
        let mut errors = Vec::new();
        if preset != Focus {
            match power::scene(preset, &journal) {
                Ok(action) => messages.push(action.message),
                Err(err) => errors.push(err.to_string()),
            }
        }
        let pids = match preset {
            Balanced => self.processes.all(&self.rules).1,
            Focus | Quiet => self.processes.candidates(&self.rules),
            Performance => Vec::new(),
        };
        for pid in pids {
            match self
                .processes
                .set(&self.rules, pid, preset != Balanced, &journal, true)
            {
                Ok(action) => messages.push(action.message),
                Err(err) => errors.push(format!("PID {pid} ({err})")),
            }
        }
        if matches!(preset, Focus | Performance) {
            match memory::purge(
                &self.processes,
                &self.rules,
                preset == Performance,
                &journal,
            ) {
                Ok(result) => messages.push(result.note),
                Err(err) => errors.push(err.to_string()),
            }
        }
        let mut id = None;
        if errors.is_empty() {
            match journal.record(
                LedgerCategory::ScenePreset,
                "切换场景",
                "active_scene",
                Some(serde_json::to_string(&previous).map_err(system)?),
                serde_json::to_string(&preset).map_err(system)?,
            ) {
                Ok(record) => {
                    id = record;
                    *lock(&self.active_scene) = preset;
                    #[cfg(not(windows))]
                    {
                        if awake.is_some() {
                            messages.push("会话期间保持系统唤醒".into());
                        }
                        *lock(&self.awake) = awake;
                    }
                }
                Err(err) => errors.push(err.to_string()),
            }
        }
        let ok = errors.is_empty();
        let status = if ok { "已启用" } else { "未完全应用" };
        messages.extend(errors);
        Ok(TunerActionResult {
            ok,
            message: format!("{title}场景{status}。{}", messages.join("；")),
            ledger_entry_id: id,
            checkpoint_id: journal.checkpoint,
        })
    }

    pub fn rollback_entry(&self, entry: &LedgerEntry) -> Result<String, TunerError> {
        // The ledger may already hold a lock while invoking its rollback callback.
        let _guard = self
            .operation
            .try_lock()
            .map_err(|_| system("设备调优进行中，请稍后回滚"))?;
        if !entry.reversible {
            return Err(system("此操作不可回滚"));
        }
        let previous = entry
            .previous_value
            .as_deref()
            .ok_or_else(|| system("缺少回滚数据"))?;
        let applied = &entry.applied_value;
        match entry.category {
            LedgerCategory::PowerPlan => power::restore(previous, applied)?,
            LedgerCategory::StartupItem => startup::restore(&entry.target, previous, applied)?,
            LedgerCategory::Process => {
                self.processes
                    .restore(&self.rules, &entry.target, previous, applied)?
            }
            LedgerCategory::ScenePreset => {
                // Checkpoint child entries independently restore power and process state.
                let before: ScenePresetId = serde_json::from_str(previous).map_err(system)?;
                let after: ScenePresetId = serde_json::from_str(applied).map_err(system)?;
                let mut current = lock(&self.active_scene);
                if *current != after && *current != before {
                    return Err(system("场景已另行切换"));
                }
                #[cfg(not(windows))]
                if *current != before {
                    *lock(&self.awake) = unix::Awake::for_scene(before)?;
                }
                *current = before;
            }
            _ => return Err(system("不支持此类调优回滚")),
        }
        Ok(format!("已回滚 {}", entry.title))
    }
}

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
use unix::{memory, power, process_gov, startup};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scene_rollback_is_idempotent_and_refuses_conflicts() {
        let engine = TunerEngine::new_default().unwrap();
        let mut entry = LedgerEntry {
            id: "test".into(),
            checkpoint_id: Some("test".into()),
            timestamp_ms: 0,
            session_id: "test".into(),
            category: LedgerCategory::ScenePreset,
            title: "scene".into(),
            target: "active_scene".into(),
            previous_value: Some("\"focus\"".into()),
            applied_value: "\"balanced\"".into(),
            reversible: true,
            auto_restore_on_crash: false,
            status: jarvis_protocol::LedgerStatus::Applied,
            error: None,
        };
        engine.rollback_entry(&entry).unwrap();
        engine.rollback_entry(&entry).unwrap();
        assert_eq!(*lock(&engine.active_scene), ScenePresetId::Focus);
        *lock(&engine.active_scene) = ScenePresetId::Quiet;
        assert!(engine.rollback_entry(&entry).is_err());
        entry.reversible = false;
        assert!(engine.rollback_entry(&entry).is_err());
        assert_eq!(*lock(&engine.active_scene), ScenePresetId::Quiet);
    }
    #[test]
    fn live_snapshot_read_only() {
        let engine = TunerEngine::new_default().unwrap();
        let state = engine.snapshot();
        assert!(!state.power_plans.is_empty());
        assert_eq!(state.power_plans.iter().filter(|p| p.active).count(), 1);
        assert!(!state.processes.is_empty() && state.processes.len() <= 40);
        assert!(state
            .processes
            .windows(2)
            .all(|p| p[0].memory_bytes >= p[1].memory_bytes));
        assert!(
            state.memory_available_bytes > 0
                && state.memory_available_bytes <= state.memory_total_bytes
        );
        let (all, _) = engine.processes.all(&engine.rules);
        let core = all
            .iter()
            .filter(|p| {
                if cfg!(windows) {
                    matches!(rules::normalized(&p.name).as_str(), "svchost" | "explorer")
                } else {
                    p.pid == std::process::id()
                }
            })
            .collect::<Vec<_>>();
        assert!(!core.is_empty());
        assert!(core
            .iter()
            .all(|p| p.protected && p.protection_reason.is_some()));
        eprintln!(
            "plans={} active={:?} processes={} core_protected={} startup_items={} rules={}",
            state.power_plans.len(),
            state.power_plans.iter().find(|p| p.active).map(|p| &p.name),
            state.processes.len(),
            core.len(),
            state.startup_items.len(),
            state.protected_rule_count
        );
    }
    #[test]
    fn self_never_reaches_write_or_ledger() {
        let dir = std::env::temp_dir().join(format!(
            "jarvis-tuner-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let ledger = LedgerStore::open(&dir).unwrap();
        let engine = TunerEngine::new_default().unwrap();
        for flag in [true, false] {
            assert!(matches!(
                engine.set_process_suppressed(std::process::id(), flag, &ledger),
                Err(TunerError::ProtectedProcess(_))
            ));
        }
        assert!(ledger.snapshot().entries.is_empty());
        drop(ledger);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
