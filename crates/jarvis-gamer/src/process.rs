use crate::{
    rules::{key, Rules},
    GamerError,
};
use jarvis_hw_sched::{self as hw, ProcessBoostLease};
use jarvis_ledger::{LedgerStore, NewLedgerRecord};
use jarvis_protocol::{GameProfile, LedgerCategory, LedgerEntry};
use serde::{Deserialize, Serialize};
use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, FILETIME, STILL_ACTIVE},
    System::Threading::*,
};

/// Hold a query handle through the PID-based tuner/scheduler call. Windows keeps
/// the process object (and its PID) allocated until the last handle closes.
pub struct Pinned {
    _handle: OwnedHandle,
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
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                return Ok(None);
            }
            return Err(err);
        }
        // OpenProcess returned a new non-null handle. All calls below use that
        // handle and writable buffers of the declared sizes.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut times = [FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        }; 4];
        let mut image = vec![0u16; 32768];
        let mut n = image.len() as u32;
        let mut critical = 0;
        unsafe {
            if GetProcessTimes(
                raw,
                &mut times[0],
                &mut times[1],
                &mut times[2],
                &mut times[3],
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            // A terminated process may still have handles held by other programs.
            let mut status = 0;
            if GetExitCodeProcess(raw, &mut status) == 0 {
                return Err(io::Error::last_os_error());
            }
            if status != STILL_ACTIVE as u32 {
                return Ok(None);
            }
            if QueryFullProcessImageNameW(raw, 0, image.as_mut_ptr(), &mut n) == 0
                || IsProcessCritical(raw, &mut critical) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if critical != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let created = (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64;
        let path = String::from_utf16_lossy(&image[..n as usize]);
        let name = path.rsplit('\\').next().unwrap_or_default().to_owned();
        Ok(Some(Self {
            _handle: handle,
            path: path.into(),
            pid,
            name,
            created,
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
        let mask = hw::compute_affinity_mask(
            &hw::probe_cpu_topology(),
            profile.cpu_policy,
            profile.custom_core_mask,
        )?;
        let prepared = hw::prepare_process_game_boost(self.pid, mask, profile.priority_boost)?;
        if !prepared.lease().changed() {
            return Ok(None);
        }
        let saved = SavedBoost {
            created: self.created,
            name: self.name.clone(),
            lease: prepared.lease().clone(),
        };
        let entry = ledger.record_applied(NewLedgerRecord {
            checkpoint_id: Some(checkpoint.to_owned()),
            category: LedgerCategory::GameSession,
            title: format!("游戏调度 · {}", profile.name),
            target: self.pid.to_string(),
            previous_value: Some(
                serde_json::to_string(&saved).map_err(|e| GamerError::Invalid(e.to_string()))?,
            ),
            applied_value: saved.lease.applied_affinity.to_string(),
            reversible: true,
            auto_restore_on_crash: true,
        })?;
        match prepared.apply() {
            Ok(lease) => Ok(Some((entry.id, lease))),
            Err(e) => {
                // Keep a failed compensation outstanding for session restore.
                ledger.rollback_entry(&entry.id, |entry| {
                    rollback(entry, None).map_err(|e| e.to_string())
                })?;
                Err(e.into())
            }
        }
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

#[cfg(test)]
pub(super) fn test_pin(name: &str) -> Pinned {
    Pinned {
        _handle: std::fs::File::open(std::env::current_exe().unwrap())
            .unwrap()
            .into(),
        path: format!(r"C:\Games\{name}").into(),
        pid: 42,
        name: name.into(),
        created: 0,
    }
}
