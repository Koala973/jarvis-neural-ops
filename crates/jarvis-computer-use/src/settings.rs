#[cfg(windows)]
use crate::{desktop, ComputerUseActionOutcome, ComputerUseError, CuResult as Result};
#[cfg(windows)]
use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::{
    core::w,
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

pub(super) const PAGES: &[(&str, &str)] = &[
    (
        "ms-settings:display-advanced",
        "高级显示设置（刷新率与 HDR）",
    ),
    (
        "ms-settings:display-advancedgraphics",
        "图形设置（HAGS 与每应用 GPU）",
    ),
    ("ms-settings:display", "屏幕分辨率与缩放"),
    ("ms-settings:gaming-gamemode", "Windows 游戏模式"),
    ("ms-settings:gaming-gamedvr", "游戏录制与截图设置"),
    ("ms-settings:powersleep", "电源与睡眠设置"),
    ("ms-settings:startupapps", "开机启动应用"),
    ("ms-settings:windowsdefender", "Windows 安全中心与内核隔离"),
    ("ms-settings:delivery-optimization", "传递优化 P2P 设置"),
    (
        "ms-settings:easeofaccess-keyboard",
        "辅助功能键盘（粘滞键/筛选键）",
    ),
    ("ms-settings:storagepolicies", "存储感知与临时文件策略"),
    ("ms-settings:network-status", "网络与 Internet 状态"),
];

pub(super) fn validate(uri: &str) -> Result<&'static str> {
    PAGES
        .iter()
        .find_map(|&(page, label)| (page == uri).then_some(label))
        .ok_or_else(|| ComputerUseError::ForbiddenTarget("设置页面不在允许列表".into()))
}

#[cfg(windows)]
fn status() -> Option<String> {
    desktop::find("SystemSettings.exe", None)
        .ok()
        .map(|w| format!("设置窗口可见 (PID {})", w.info.pid))
}

#[cfg(windows)]
pub(super) fn open(uri: &str) -> Result<ComputerUseActionOutcome> {
    let label = validate(uri)?;
    let before_state = status();
    let wide: Vec<_> = uri.encode_utf16().chain([0]).collect();
    let code = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code <= 32 {
        return Err(ComputerUseError::Win32(format!("ShellExecuteW: {code}")));
    }
    let deadline = Instant::now() + Duration::from_millis(2500);
    let after_state = loop {
        let state = status();
        let left = deadline.saturating_duration_since(Instant::now());
        if state.is_some() || left.is_zero() {
            break state;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
        if Instant::now() >= deadline {
            break None;
        }
    };
    let observation = if after_state.is_some() {
        "已检测到设置窗口，未核实具体页面"
    } else {
        "尚未检测到设置窗口"
    };
    Ok(ComputerUseActionOutcome {
        ok: true,
        target: uri.into(),
        summary: format!("已请求打开{label}，{observation}"),
        before_state,
        after_state,
    })
}

#[cfg(not(windows))]
use crate::{ComputerUseActionOutcome, ComputerUseError, CuResult as Result};
#[cfg(not(windows))]
pub(super) fn open(uri: &str) -> Result<ComputerUseActionOutcome> {
    validate(uri)?;
    let pane = match uri {
        "ms-settings:powersleep" => "Battery-Settings.extension",
        "ms-settings:startupapps" => "LoginItems-Settings.extension",
        "ms-settings:windowsdefender" | "ms-settings:gaming-gamedvr" => {
            "settings.PrivacySecurity.extension"
        }
        "ms-settings:delivery-optimization" => "Software-Update-Settings.extension",
        "ms-settings:easeofaccess-keyboard" => "Accessibility-Settings.extension",
        "ms-settings:storagepolicies" => "settings.Storage",
        "ms-settings:network-status" => "Network-Settings.extension",
        "ms-settings:gaming-gamemode" => "Game-Center-Settings.extension",
        _ => "Displays-Settings.extension",
    };
    let target = format!("x-apple.systempreferences:com.apple.{pane}");
    if !std::process::Command::new("/usr/bin/open")
        .arg(&target)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err(ComputerUseError::NotFound(target));
    }
    Ok(ComputerUseActionOutcome {
        ok: true,
        target,
        summary: "已请求打开系统设置".into(),
        before_state: None,
        after_state: None,
    })
}
