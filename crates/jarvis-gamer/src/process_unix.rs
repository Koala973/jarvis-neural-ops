use crate::{
    rules::{key, Rules},
    GamerError,
};
use jarvis_hw_sched::{self as hw, ProcessBoostLease};
use jarvis_ledger::LedgerStore;
use jarvis_protocol::{GameProfile, LedgerCategory, LedgerEntry};
use serde::{Deserialize, Serialize};
use std::io;
pub struct Pinned {
    pub(super) path: std::path::PathBuf,
    pub pid: u32,
    pub name: String,
    pub created: u64,
}
impl Pinned {
    pub fn open(pid: u32) -> io::Result<Option<Self>> {
        if pid <= 4 || pid == std::process::id() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let id = sysinfo::Pid::from_u32(pid);
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[id]), true);
        let Some(p) = sys.process(id) else {
            return Ok(None);
        };
        let path = p
            .exe()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .canonicalize()?;
        let name = path
            .file_name()
            .ok_or(io::ErrorKind::InvalidData)?
            .to_string_lossy()
            .into_owned();
        Ok(Some(Self {
            path,
            pid,
            name,
            created: p.start_time(),
        }))
    }
    pub fn matches_path(&self, expected: &str) -> io::Result<bool> {
        let Some(resolved) = crate::store::resolve_exe(expected, &self.name)? else {
            return Ok(false);
        };
        Ok(resolved == self.path.canonicalize()?)
    }

    pub fn boost(
        &self,
        profile: &GameProfile,
        checkpoint: &str,
        ledger: &LedgerStore,
    ) -> Result<Option<(String, ProcessBoostLease)>, GamerError> {
        let _ = (profile, checkpoint, ledger);
        // The session owns its caffeinate child. No persistent CPU policy was changed.
        Ok(None)
    }
}
#[derive(Serialize, Deserialize)]
struct SavedBoost {
    created: u64,
    name: String,
    #[serde(flatten)]
    lease: ProcessBoostLease,
}

pub fn rollback(
    entry: &LedgerEntry,
    live: Option<&ProcessBoostLease>,
) -> Result<String, GamerError> {
    if entry.category != LedgerCategory::GameSession || !entry.reversible {
        return Err(GamerError::Invalid("非游戏调度记录".into()));
    }
    let saved: SavedBoost =
        serde_json::from_str(entry.previous_value.as_deref().unwrap_or_default())
            .map_err(|e| GamerError::Invalid(e.to_string()))?;
    if saved.lease.pid.to_string() != entry.target
        || saved.created == 0
        || key(&saved.name).is_empty()
    {
        return Err(GamerError::Invalid("游戏进程身份无效".into()));
    }
    let Some(pin) = Pinned::open(saved.lease.pid)? else {
        return Ok("游戏已退出".into());
    };
    if pin.created != saved.created || key(&pin.name) != key(&saved.name) {
        return Ok("原游戏已退出，跳过复用的 PID".into());
    }
    if Rules::builtin().protects(&pin.name) {
        return Err(GamerError::Invalid("禁止调整受保护进程".into()));
    }
    hw::restore_process_game_boost(live.unwrap_or(&saved.lease))?;
    Ok("已还原游戏调度".into())
}
