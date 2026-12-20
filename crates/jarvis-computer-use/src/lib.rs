//! Approval-gated Windows Computer Use engine for Jarvis.
//! Strictly allowlisted desktop perception, Windows Settings deep-links,
//! safe UI Automation control operation, and non-destructive window management.

use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use thiserror::Error;

static NEXT_OBSERVATION_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_observation_id() -> u64 {
    NEXT_OBSERVATION_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Error)]
pub enum ComputerUseError {
    #[error("forbidden computer-use target: {0}")]
    ForbiddenTarget(String),
    #[error("invalid computer-use request: {0}")]
    Invalid(String),
    #[error("control or window not found: {0}")]
    NotFound(String),
    #[error("computer-use outcome uncertain: {0}")]
    Uncertain(String),
    #[error("windows gui automation error: {0}")]
    Win32(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopWindowInfo {
    pub hwnd_hex: String,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub is_foreground: bool,
    pub is_minimized: bool,
    pub rect: [i32; 4],
    pub automation_allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopSnapshot {
    #[serde(default)]
    pub observation_id: u64,
    #[serde(default)]
    pub observed_at_ms: u64,
    pub screen_width: i32,
    pub screen_height: i32,
    pub foreground_pid: u32,
    pub foreground_process: String,
    pub windows: Vec<DesktopWindowInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiControlInfo {
    pub name: String,
    pub control_type: String,
    pub automation_id: String,
    pub enabled: bool,
    pub toggle_state: Option<String>,
    pub is_selected: Option<bool>,
    pub bounds: Option<[i32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowUiSnapshot {
    #[serde(default)]
    pub observation_id: u64,
    #[serde(default)]
    pub observed_at_ms: u64,
    #[serde(default)]
    pub hwnd_hex: String,
    #[serde(default)]
    pub window_rect: [i32; 4],
    pub process_name: String,
    pub window_title: String,
    pub pid: u32,
    pub controls: Vec<UiControlInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActionVerification {
    /// Post-action probe deterministically proved the target state changed as requested.
    Verified,
    /// OS accepted the action, but target completion requires follow-up inspection.
    #[default]
    SubmittedUnverified,
    /// Post-action probe observed no state change from `before_state`.
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseActionOutcome {
    pub ok: bool,
    #[serde(default)]
    pub verification: ActionVerification,
    pub target: String,
    pub summary: String,
    pub before_state: Option<String>,
    pub after_state: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBinding {
    pub observation_id: Option<u64>,
    pub hwnd_hex: Option<String>,
    pub pid: Option<u32>,
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlBinding {
    pub observation_id: Option<u64>,
    pub hwnd_hex: Option<String>,
    pub pid: Option<u32>,
    pub window_title: Option<String>,
    pub control_type: Option<String>,
    pub automation_id: Option<String>,
    pub expected_state: Option<String>,
    pub expected_selected: Option<bool>,
    pub expected_bounds: Option<[i32; 4]>,
}

pub struct ComputerUseEngine;

#[cfg(windows)]
mod desktop;
mod settings;
#[cfg(test)]
#[cfg(windows)]
mod tests;
#[cfg(windows)]
mod uia;

type CuResult<T> = std::result::Result<T, ComputerUseError>;

/// The caller must obtain approval for the exact arguments of each mutating call.
/// The target checks below apply even after approval.
impl ComputerUseEngine {
    pub fn allowed_settings_uris() -> &'static [(&'static str, &'static str)] {
        settings::PAGES
    }

    /// Includes read-only targets such as Task Manager.
    pub fn allowed_ui_processes() -> &'static [&'static str] {
        uia::PROCESSES
    }

    pub fn inspect_desktop() -> DesktopSnapshot {
        desktop::snapshot()
    }

    pub fn inspect_window_controls(
        process_name: &str,
        title_contains: Option<&str>,
    ) -> Result<WindowUiSnapshot, ComputerUseError> {
        uia::inspect(process_name, title_contains)
    }

    pub fn open_windows_settings(uri: &str) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        settings::open(uri)
    }

    pub fn operate_ui_control(
        process_name: &str,
        title_contains: Option<&str>,
        control_name: &str,
        control_type: Option<&str>,
        action: &str,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        uia::operate(process_name, title_contains, control_name, control_type, action)
    }

    /// Approvals may bind the exact inspected title, type and toggle state.
    pub fn operate_ui_control_verified(
        process_name: &str,
        window_title: Option<&str>,
        control_name: &str,
        control_type: Option<&str>,
        action: &str,
        expected_state: Option<&str>,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        let binding = ControlBinding {
            window_title: window_title.map(str::to_owned),
            control_type: control_type.map(str::to_owned),
            expected_state: expected_state.map(str::to_owned),
            ..Default::default()
        };
        uia::operate_bound(process_name, control_name, action, &binding)
    }

    /// Execute a UI control action against an observation-bound optimistic lock snapshot.
    pub fn operate_ui_control_bound(
        process_name: &str,
        control_name: &str,
        action: &str,
        binding: &ControlBinding,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        uia::operate_bound(process_name, control_name, action, binding)
    }

    pub fn manage_window(
        process_name: &str,
        title_contains: Option<&str>,
        action: &str,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        desktop::manage(process_name, title_contains, action)
    }

    /// Manage a window bound to a prior desktop/UI observation snapshot.
    pub fn manage_window_bound(
        process_name: &str,
        action: &str,
        binding: &WindowBinding,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        desktop::manage_bound(process_name, action, binding)
    }

    /// Fast read-only liveness/drift check used to expire stale pending approvals.
    pub fn verify_window_alive(
        process_name: &str,
        binding: &WindowBinding,
        reject_minimized: bool,
    ) -> Result<(), ComputerUseError> {
        desktop::verify_alive(process_name, binding, reject_minimized)
    }
}

#[cfg(not(windows))]
mod mac;
#[cfg(not(windows))]
use mac as desktop;
#[cfg(not(windows))]
use mac as uia;
