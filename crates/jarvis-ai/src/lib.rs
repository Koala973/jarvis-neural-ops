//! Standalone Jarvis AI Brain (custom cloud/local API, approval-gated tool calling,
//! zero external MCP). Owned by Worker `p3-ai-core`. Keep public API signatures stable.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use jarvis_protocol::{
    AiChatMessage, AiChatResponse, AiConfig, AiLiveProgress, AiPendingApproval, AiTestResult,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("ai io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ai json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("http error: {0}")]
    Http(String),
    #[error("approval not found: {0}")]
    ApprovalNotFound(String),
    #[error("invalid request: {0}")]
    Invalid(String),
}

/// Prefix used by `AiToolRuntime::execute_approved` when an in-flight action
/// timed out or terminated ambiguously after dispatch, preventing blind replay.
pub const UNCERTAIN_OUTCOME_PREFIX: &str = "[UNCERTAIN]";

pub fn uncertain_error(message: impl Into<String>) -> String {
    format!("{UNCERTAIN_OUTCOME_PREFIX} {}", message.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileVerdict {
    ConfirmedExecuted,
    ConfirmedUnchanged,
    StillUncertain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileOutcome {
    pub verdict: ReconcileVerdict,
    pub detail: String,
}

/// Result returned when an approved write action executes against real daemon engines.
#[derive(Debug, Clone)]
pub struct ToolExecutionOutcome {
    pub message: String,
    pub ledger_entry_id: Option<String>,
}

/// Bridge implemented by `jarvis-daemon` so `jarvis-ai` stays decoupled from
/// cleaner/audit/tuner/ledger concrete crates while still invoking read-only probes
/// and user-approved write actions.
pub trait AiToolRuntime: Send + Sync {
    /// Execute a strictly read-only system probe (`get_telemetry`, `run_audit`,
    /// `scan_cleaner`, `get_tuner_state`, `get_ledger`) and return a compact JSON summary.
    fn execute_readonly(&self, tool_name: &str) -> Result<String, String>;

    /// Execute a read-only system probe with structured arguments (e.g. `inspect_settings_ui`
    /// targeting a specific `process_name` or `title_contains`).
    fn execute_readonly_with_args(
        &self,
        tool_name: &str,
        _args: &serde_json::Value,
    ) -> Result<String, String> {
        self.execute_readonly(tool_name)
    }

    /// Execute a mutating tool ONLY after explicit user approval.
    fn execute_approved(
        &self,
        tool_name: &str,
        arguments_json: &str,
    ) -> Result<ToolExecutionOutcome, String>;

    /// Reconcile an interrupted or timed-out action against live read-only probes
    /// instead of replaying a potentially non-idempotent mutation.
    fn reconcile_uncertain(&self, _tool_name: &str, _arguments_json: &str) -> ReconcileOutcome {
        ReconcileOutcome {
            verdict: ReconcileVerdict::StillUncertain,
            detail: "操作执行结果未知，请先通过探测核实当前状态，切勿盲目重复执行".into(),
        }
    }

    /// Validate whether a pending approval card's bound target (e.g. HWND / PID / title)
    /// is still alive and unmodified. Returning `Err(reason)` expires the card.
    fn validate_pending_target(
        &self,
        _tool_name: &str,
        _arguments_json: &str,
    ) -> Result<(), String> {
        Ok(())
    }
}

pub struct AiEngine {
    data_dir: PathBuf,
    progress: Arc<Mutex<LiveProgressState>>,
    pub(crate) observations: Arc<Mutex<agent::ObservationCache>>,
}

#[derive(Default)]
struct LiveProgressState {
    snapshot: AiLiveProgress,
    start: Option<Instant>,
    config: Option<Arc<AiConfig>>,
}

struct ActiveRun<'a>(&'a AiEngine);

impl Drop for ActiveRun<'_> {
    fn drop(&mut self) {
        *self.0.progress.lock().unwrap_or_else(|e| e.into_inner()) = LiveProgressState::default();
    }
}

impl AiEngine {
    fn begin_run(&self, start: Instant) -> Result<ActiveRun<'_>, AiError> {
        let mut state = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if state.snapshot.active {
            return Err(AiError::Invalid("已有对话正在运行".into()));
        }
        state.start = Some(start);
        state.snapshot.active = true;
        state.snapshot.started_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        state.snapshot.phase = "安全校验".into();
        Ok(ActiveRun(self))
    }

    fn update_progress(&self, f: impl FnOnce(&mut AiLiveProgress)) {
        f(&mut self
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot)
    }

    pub fn live_progress(&self) -> AiLiveProgress {
        let state = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let mut snapshot = state.snapshot.clone();
        let config = state.config.clone();
        if let Some(start) = state.start {
            snapshot.elapsed_ms = start.elapsed().as_millis() as u64;
        }
        drop(state);
        // Scrub whole windows outside the lock, including keys split across deltas.
        if let Some(cfg) = config {
            snapshot.thinking_text = soul::scrub_secrets(&snapshot.thinking_text, &cfg);
            snapshot.draft_text = soul::scrub_secrets(&snapshot.draft_text, &cfg);
        }
        snapshot
    }
}

mod agent;
#[cfg_attr(not(windows), path = "dpapi_unix.rs")]
mod dpapi;
mod http_win;
mod integrity;
mod local_stt;
mod origin;
mod providers;
mod soul;
pub use soul::MASKED_SECRET_SENTINEL;
mod storage;
#[cfg(test)]
mod tests;
mod tools;
