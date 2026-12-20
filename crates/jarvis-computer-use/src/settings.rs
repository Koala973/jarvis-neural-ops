#[cfg(windows)]
use crate::{desktop, uia, ActionVerification, ComputerUseActionOutcome, ComputerUseError, CuResult as Result};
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

pub(super) fn page_keywords(uri: &str) -> &'static [&'static str] {
    match uri {
        "ms-settings:display-advanced" => &[
            "高级显示",
            "刷新率",
            "显示信息",
            "advanced display",
            "refresh rate",
        ],
        "ms-settings:display-advancedgraphics" => &[
            "硬件加速",
            "图形",
            "自定义应用的选项",
            "hardware-accelerated",
            "graphics",
        ],
        "ms-settings:display" => &[
            "缩放",
            "显示器分辨率",
            "分辨率",
            "亮度",
            "夜间模式",
            "scale",
            "display resolution",
            "night light",
        ],
        "ms-settings:gaming-gamemode" => &["游戏模式", "game mode"],
        "ms-settings:gaming-gamedvr" => &[
            "摄像",
            "录制游戏过程",
            "录制内容",
            "屏幕截图",
            "captures",
            "record what happened",
        ],
        "ms-settings:powersleep" => &[
            "屏幕和睡眠",
            "电源模式",
            "电源和电池",
            "睡眠",
            "power mode",
            "screen and sleep",
        ],
        "ms-settings:startupapps" => &["启动应用", "启动影响", "startup apps", "startup impact"],
        "ms-settings:windowsdefender" => &[
            "windows 安全中心",
            "病毒和威胁防护",
            "设备安全性",
            "保护区域",
            "windows security",
            "virus & threat",
        ],
        "ms-settings:delivery-optimization" => &[
            "允许从其他电脑下载",
            "传递优化",
            "允许从其他设备下载",
            "delivery optimization",
            "allow downloads from other",
        ],
        "ms-settings:easeofaccess-keyboard" => &[
            "粘滞键",
            "筛选键",
            "切换键",
            "屏幕键盘",
            "sticky keys",
            "filter keys",
        ],
        "ms-settings:storagepolicies" => &[
            "存储感知",
            "自动用户内容清理",
            "临时文件",
            "storage sense",
            "cleanup of temporary",
        ],
        "ms-settings:network-status" => &[
            "网络和 internet",
            "以太网",
            "属性",
            "高级网络设置",
            "wlan",
            "network & internet",
            "ethernet",
            "wi-fi",
        ],
        _ => &[],
    }
}

pub(super) fn match_page_evidence(
    uri: &str,
    window_title: &str,
    controls: &[crate::UiControlInfo],
) -> Option<String> {
    let keywords = page_keywords(uri);
    let title_lower = window_title.to_lowercase();
    for &kw in keywords {
        let needle = kw.to_lowercase();
        if title_lower.contains(&needle) {
            return Some(format!("窗口标题匹配「{kw}」"));
        }
        if let Some(ctrl) = controls
            .iter()
            .find(|c| c.name.to_lowercase().contains(&needle))
        {
            return Some(format!("页面控件「{}」", ctrl.name));
        }
    }
    None
}

#[cfg(windows)]
fn status() -> Option<(u32, String)> {
    desktop::find("SystemSettings.exe", None)
        .ok()
        .map(|w| (w.info.pid, w.info.title))
}

#[cfg(windows)]
pub(super) fn open(uri: &str) -> Result<ComputerUseActionOutcome> {
    let label = validate(uri)?;
    let before_state = status().map(|(pid, title)| format!("设置窗口可见 (PID {pid}, {title})"));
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
    let detected = loop {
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
    let Some((pid, win_title)) = detected else {
        return Ok(ComputerUseActionOutcome {
            ok: false,
            verification: ActionVerification::Unchanged,
            target: uri.into(),
            summary: format!("已请求打开{label}，但 2.5 秒内未检测到设置窗口（未证实打开）"),
            before_state,
            after_state: None,
            evidence: None,
        });
    };
    let mut matched_evidence = match_page_evidence(uri, &win_title, &[]);
    if matched_evidence.is_none() {
        for attempt in 0..2 {
            if let Ok(snap) = uia::inspect("SystemSettings.exe", None) {
                matched_evidence =
                    match_page_evidence(uri, &snap.window_title, &snap.controls);
                if matched_evidence.is_some() {
                    break;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if attempt == 0 && !left.is_zero() {
                std::thread::sleep(left.min(Duration::from_millis(200)));
            } else {
                break;
            }
        }
    }
    if let Some(ev) = matched_evidence {
        Ok(ComputerUseActionOutcome {
            ok: true,
            verification: ActionVerification::Verified,
            target: uri.into(),
            summary: format!("已打开并核实到达{label}（{ev}）"),
            before_state,
            after_state: Some(format!("设置窗口可见 (PID {pid}) · 已核实 {ev}")),
            evidence: Some(ev),
        })
    } else {
        Ok(ComputerUseActionOutcome {
            ok: true,
            verification: ActionVerification::SubmittedUnverified,
            target: uri.into(),
            summary: format!(
                "已检测到设置窗口（PID {pid}），但尚未匹配到{label}页面特征，请调用 inspect_settings_ui 二次核实"
            ),
            before_state,
            after_state: Some(format!("设置窗口可见 (PID {pid}) · 页面待核实")),
            evidence: None,
        })
    }
}

#[cfg(not(windows))]
use crate::{ActionVerification, ComputerUseActionOutcome, ComputerUseError, CuResult as Result};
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
        verification: ActionVerification::SubmittedUnverified,
        target,
        summary: "已请求打开系统设置（待二次核实）".into(),
        before_state: None,
        after_state: None,
        evidence: None,
    })
}
