//! CPU topology discovery (physical/SMT/L3 CCD/P-E hybrid), process core affinity &
//! performance QoS scheduling, and per-app Windows GPU/FSO policy engine.
//! Owned by Worker `p4-hardware`. Keep public API signatures stable.

#[cfg(windows)]
mod affinity;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod session_lease;
#[cfg(windows)]
pub use session_lease::{query_timer_resolution_100ns, SessionRuntimeLease};
#[cfg(windows)]
mod topology;

#[cfg(windows)]
pub use affinity::{
    apply_process_game_boost, compute_affinity_mask, prepare_process_game_boost,
    restore_process_game_boost, PreparedBoost,
};
#[cfg(windows)]
pub use gpu::{
    apply_per_app_gpu_policy, probe_gpu_summary, rollback_hw_entry, validate_gpu_executable,
};
use thiserror::Error;
#[cfg(windows)]
pub use topology::probe_cpu_topology;

#[derive(Debug, Error)]
pub enum HwSchedError {
    #[error("invalid affinity mask or policy: {0}")]
    InvalidMask(String),
    #[error("win32 scheduling error: {0}")]
    Win32(String),
    #[error("ledger error: {0}")]
    Ledger(#[from] jarvis_ledger::LedgerError),
}

/// Snapshot of a process's original scheduling parameters before game boost.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProcessBoostLease {
    pub pid: u32,
    pub previous_affinity: u64,
    pub previous_priority: u32,
    pub applied_affinity: u64,
    #[serde(default)]
    pub priority_changed: bool,
    /// Original (ControlMask, StateMask), only when execution speed changed.
    #[serde(default)]
    pub previous_qos: Option<(u32, u32)>,
}

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub use unix::*;
