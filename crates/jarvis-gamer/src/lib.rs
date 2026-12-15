//! Hardcore Game Resource Orchestrator (library scanner, anti-cheat & peripheral
//! protection catalog, automatic session enter/exit guard, and reversible restoration).
//! Owned by Worker `p4-gamer`. Keep public API signatures stable.

use std::path::{Path, PathBuf};

use jarvis_ledger::LedgerStore;
use jarvis_protocol::{
    GameActionResult, GameGuardMode, GameGuardSnapshot, GameProfile, GameScanReport, LedgerEntry,
};
use jarvis_tuner::TunerEngine;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GamerError {
    #[error("game io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("game not found: {0}")]
    NotFound(String),
    #[error("invalid game profile: {0}")]
    Invalid(String),
    #[error("hardware scheduler error: {0}")]
    HwSched(#[from] jarvis_hw_sched::HwSchedError),
    #[error("ledger error: {0}")]
    Ledger(#[from] jarvis_ledger::LedgerError),
}

mod guard;
#[cfg_attr(not(windows), path = "process_unix.rs")]
mod process;
mod rules;
#[cfg_attr(not(windows), path = "scanner_unix.rs")]
mod scanner;
mod store;
#[cfg(test)]
#[cfg(windows)]
mod tests;

use guard::Session;
use rules::{key, Rules};
use std::sync::{Mutex, MutexGuard};
use store::Config;

pub struct GameOrchestrator {
    data_dir: PathBuf,
    state: Mutex<State>,
}

struct State {
    config: Config,
    active: Option<Session>,
    last_event: Option<String>,
    dismissed_process: Option<(u32, u64)>,
    failed_processes: std::collections::HashMap<(u32, u64), std::time::Instant>,
}

fn success(message: impl Into<String>) -> GameActionResult {
    GameActionResult {
        ok: true,
        message: message.into(),
        ledger_entry_id: None,
        checkpoint_id: None,
    }
}

impl GameOrchestrator {
    pub fn open(data_dir: &Path) -> Result<Self, GamerError> {
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            state: Mutex::new(State {
                config: Config::read(data_dir)?,
                active: None,
                last_event: None,
                dismissed_process: None,
                failed_processes: Default::default(),
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn snapshot(&self) -> GameGuardSnapshot {
        let (config, active_session, last_event) = {
            let state = self.lock();
            (
                state.config.clone(),
                state
                    .active
                    .as_ref()
                    .filter(|s| !s.restoring)
                    .map(|s| s.view.clone()),
                state.last_event.clone(),
            )
        };
        let rules = Rules::load(self.data_dir(), &config.user_whitelist);
        GameGuardSnapshot {
            guard_enabled: config.guard_enabled,
            mode: config.mode,
            exit_grace_secs: config.exit_grace_secs,
            topology: jarvis_hw_sched::probe_cpu_topology(),
            gpu: jarvis_hw_sched::probe_gpu_summary(),
            library: config.library,
            active_session,
            anticheat_rules: rules.anticheat,
            peripheral_rules: rules.peripheral,
            user_whitelist: config.user_whitelist,
            last_event,
        }
    }

    pub fn has_active_session(&self) -> bool {
        self.lock().active.is_some()
    }

    pub fn set_guard(
        &self,
        enabled: bool,
        mode: GameGuardMode,
        exit_grace_secs: u64,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        let mut state = self.lock();
        let next = Config {
            guard_enabled: enabled,
            mode,
            exit_grace_secs,
            ..state.config.clone()
        };
        next.save(self.data_dir())?;
        if enabled != state.config.guard_enabled {
            state.dismissed_process = None;
            state.failed_processes.clear();
            if state.active.is_none() {
                state.last_event = None;
            }
        }
        state.config = next;
        if !enabled && state.active.is_some() {
            return state.restore(tuner, ledger);
        }
        Ok(success(if enabled {
            "已开启游戏守护"
        } else {
            "已关闭游戏守护"
        }))
    }

    pub fn scan_library(&self) -> Result<GameScanReport, GamerError> {
        let whitelist = self.lock().config.user_whitelist.clone();
        let scan = scanner::local(&Rules::load(self.data_dir(), &whitelist));
        self.merge(scan)
    }

    fn merge(&self, scan: scanner::Scan) -> Result<GameScanReport, GamerError> {
        // Discovery can be slow. Re-read current settings under the lock before merging.
        let mut state = self.lock();
        let mut next = state.config.clone();
        let rules = Rules::load(self.data_dir(), &next.user_whitelist);
        let cleaned = scanner::clean_library(&mut next.library);
        let original_count = next.library.len();
        let mut discovered_count = 0;
        for (exe, profile) in scan.games {
            if store::validate(&profile, &rules).is_err() {
                continue;
            }
            discovered_count += 1;
            if !next.library.iter().any(|g| key(&g.exe_name) == exe) {
                next.upsert(profile, &rules)?;
            }
        }
        let added_count = next.library.len() - original_count;
        if cleaned || added_count > 0 {
            next.save(self.data_dir())?;
            state.config = next;
        }
        Ok(GameScanReport {
            scanned_sources: scan.sources.into_iter().collect(),
            discovered_count,
            added_count,
            total_library_count: state.config.library.len(),
        })
    }

    fn edit(
        &self,
        message: &str,
        change: impl FnOnce(&mut Config) -> Result<(), GamerError>,
    ) -> Result<GameActionResult, GamerError> {
        let mut state = self.lock();
        let mut next = state.config.clone();
        change(&mut next)?;
        next.save(self.data_dir())?;
        state.failed_processes.clear();
        state.config = next;
        Ok(success(message))
    }

    pub fn upsert_profile(&self, profile: GameProfile) -> Result<GameActionResult, GamerError> {
        self.edit("已保存游戏策略", |c| {
            c.upsert(profile, &Rules::load(self.data_dir(), &c.user_whitelist))
        })
    }

    pub fn remove_profile(&self, id: &str) -> Result<GameActionResult, GamerError> {
        self.edit("已移除游戏", |c| {
            let i = c
                .library
                .iter()
                .position(|p| p.id == id)
                .ok_or_else(|| GamerError::NotFound(id.into()))?;
            c.library.remove(i);
            Ok(())
        })
    }

    pub fn apply_gpu_policy(
        &self,
        game_id: &str,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        let state = self.lock();
        let p = state
            .config
            .library
            .iter()
            .find(|p| p.id == game_id)
            .ok_or_else(|| GamerError::NotFound(game_id.into()))?;
        store::validate(
            p,
            &Rules::load(self.data_dir(), &state.config.user_whitelist),
        )?;
        let path = Path::new(&p.exe_path);
        jarvis_hw_sched::validate_gpu_executable(path)?;
        let (ledger_entry_id, message) = jarvis_hw_sched::apply_per_app_gpu_policy(
            path,
            p.gpu_high_perf,
            p.disable_fso,
            ledger,
        )?;
        Ok(GameActionResult {
            ledger_entry_id,
            ..success(message)
        })
    }

    pub fn add_whitelist(&self, process_name: &str) -> Result<GameActionResult, GamerError> {
        let name = process_name.trim();
        store::validate_name(name)?;
        self.edit("已加入保护名单", |c| {
            if !c.user_whitelist.iter().any(|n| key(n) == key(name)) {
                c.user_whitelist.push(name.into());
            }
            Ok(())
        })
    }

    pub fn remove_whitelist(&self, process_name: &str) -> Result<GameActionResult, GamerError> {
        self.edit("已移出保护名单", |c| {
            c.user_whitelist.retain(|n| key(n) != key(process_name));
            Ok(())
        })
    }

    pub fn poll_once(
        &self,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        let mut state = self.lock();
        if !state.config.guard_enabled {
            return state.restore(tuner, ledger);
        }
        let rules = Rules::load(self.data_dir(), &state.config.user_whitelist);
        state.poll(&rules, tuner, ledger, process::Pinned::boost)
    }

    pub fn restore_active_session(
        &self,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        self.lock().dismiss(tuner, ledger)
    }

    pub fn rollback_entry(
        &self,
        entry: &LedgerEntry,
        _tuner: &TunerEngine,
    ) -> Result<String, GamerError> {
        // Called with the ledger writer held. Never lock State from this callback.
        process::rollback(entry, None)
    }
}
