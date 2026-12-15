//! Approval-gated Windows Computer Use engine for Jarvis.
//! Strictly allowlisted desktop perception, Windows Settings deep-links,
//! safe UI Automation control operation, and non-destructive window management.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ComputerUseError {
    #[error("forbidden computer-use target: {0}")]
    ForbiddenTarget(String),
    #[error("invalid computer-use request: {0}")]
    Invalid(String),
    #[error("control or window not found: {0}")]
    NotFound(String),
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
    pub process_name: String,
    pub window_title: String,
    pub pid: u32,
    pub controls: Vec<UiControlInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerUseActionOutcome {
    pub ok: bool,
    pub target: String,
    pub summary: String,
    pub before_state: Option<String>,
    pub after_state: Option<String>,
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
        uia::operate(
            process_name,
            title_contains.map(uia::Title::Contains),
            control_name,
            control_type,
            action,
            None,
        )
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
        uia::operate(
            process_name,
            window_title.map(uia::Title::Exact),
            control_name,
            control_type,
            action,
            expected_state,
        )
    }

    pub fn manage_window(
        process_name: &str,
        title_contains: Option<&str>,
        action: &str,
    ) -> Result<ComputerUseActionOutcome, ComputerUseError> {
        desktop::manage(process_name, title_contains, action)
    }
}

#[cfg(not(windows))]
mod mac;
#[cfg(not(windows))]
use mac as desktop;
#[cfg(not(windows))]
use mac as uia;
