use crate::{
    uia, ActionVerification, ComputerUseActionOutcome,
    ComputerUseError::{self, ForbiddenTarget, Invalid, NotFound},
    CuResult as Result, DesktopSnapshot, DesktopWindowInfo, WindowBinding,
};
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
    System::{
        SystemInformation::GetSystemWindowsDirectoryW,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::{
        Shell::{SHGetFolderPathW, CSIDL_PROGRAM_FILES},
        WindowsAndMessaging::*,
    },
};

pub(super) const REDACTED: &str = "[敏感窗口标题已脱敏]";

pub(super) fn redact(process: &str, title: &str) -> String {
    let lower = title.to_lowercase();
    let exe = process.to_ascii_lowercase();
    if exe.is_empty()
        || [
            "keepass",
            "1password",
            "bitwarden",
            "enpass",
            "lastpass",
            "wechat",
            "weixin",
            "qq",
            "telegram",
            "outlook",
            "thunderbird",
            "olk.exe",
        ]
        .iter()
        .any(|p| exe.starts_with(p))
        || [
            "password",
            "密码",
            "私钥",
            "token",
            "secret",
            "settings.json",
            "网银",
            "otp",
            "验证码",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        REDACTED.into()
    } else {
        title.into()
    }
}

pub(super) fn windows_dir() -> Result<PathBuf> {
    let mut buf = [0; 260];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(last_error());
    }
    Ok(String::from_utf16_lossy(&buf[..n]).into())
}

fn program_files() -> Option<PathBuf> {
    let mut buf = [0; 260];
    let hr = unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    };
    let n = buf.iter().position(|&c| c == 0)?;
    (hr == 0 && n > 0).then(|| String::from_utf16_lossy(&buf[..n]).into())
}

// Accept known system/vendor install locations only. A basename alone is not identity.
pub(super) fn trusted(process: &str, path: &Path) -> bool {
    let matches = |root: PathBuf, rel: &str| {
        root.join(rel)
            .as_os_str()
            .eq_ignore_ascii_case(path.as_os_str())
    };
    match process.to_ascii_lowercase().as_str() {
        "systemsettings.exe" => {
            windows_dir().is_ok_and(|r| matches(r, r"ImmersiveControlPanel\SystemSettings.exe"))
        }
        "control.exe" | "taskmgr.exe" | "msconfig.exe" => {
            windows_dir().is_ok_and(|r| matches(r.join("System32"), process))
        }
        "radeonsoftware.exe" => {
            program_files().is_some_and(|r| matches(r, r"AMD\CNext\CNext\RadeonSoftware.exe"))
        }
        "nvcplui.exe" => program_files().is_some_and(|r| {
            if matches(
                r.clone(),
                r"NVIDIA Corporation\Control Panel Client\nvcplui.exe",
            ) {
                return true;
            }
            let Some(package) = path
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
            else {
                return false;
            };
            let lower = package.to_ascii_lowercase();
            lower.starts_with("nvidiacorp.nvidiacontrolpanel_")
                && lower.ends_with("__56jybvy8sckqj")
                && matches(r.join("WindowsApps").join(package), process)
        }),
        _ => false,
    }
}

fn last_error() -> ComputerUseError {
    ComputerUseError::Win32(std::io::Error::last_os_error().to_string())
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn image(pid: u32) -> Option<(OwnedHandle, PathBuf)> {
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return None;
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return None;
    }
    Some((
        handle,
        String::from_utf16(&buf[..len as usize]).ok()?.into(),
    ))
}

fn basename(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn is_trusted_uwp_host(path: &Path) -> bool {
    windows_dir().is_ok_and(|r| {
        r.join(r"System32\ApplicationFrameHost.exe")
            .as_os_str()
            .eq_ignore_ascii_case(path.as_os_str())
    })
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

struct HostedChild {
    hwnd: HWND,
    pid: u32,
    handle: OwnedHandle,
    process_name: String,
}

fn find_trusted_uwp_child(frame_hwnd: HWND, frame_pid: u32) -> Option<HostedChild> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        // EnumChildWindows invokes synchronously with the pointer supplied below.
        unsafe { (*(data as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut children: Vec<HWND> = Vec::new();
    unsafe { EnumChildWindows(frame_hwnd, Some(collect), &mut children as *mut _ as LPARAM) };
    let mut fallback = None;
    for child_hwnd in children {
        let child_pid = owner(child_hwnd);
        if child_pid == 0 || child_pid == frame_pid {
            continue;
        }
        if unsafe { GetAncestor(child_hwnd, GA_ROOT) } != frame_hwnd {
            continue;
        }
        let Some((handle, path)) = image(child_pid) else {
            continue;
        };
        if owner(child_hwnd) != child_pid {
            continue;
        }
        let process_name = basename(&path);
        if !trusted(&process_name, &path) {
            continue;
        }
        let is_core = class_name(child_hwnd).eq_ignore_ascii_case("Windows.UI.Core.CoreWindow");
        let candidate = HostedChild {
            hwnd: child_hwnd,
            pid: child_pid,
            handle,
            process_name,
        };
        if is_core {
            return Some(candidate);
        }
        if fallback.is_none() {
            fallback = Some(candidate);
        }
    }
    fallback
}

pub(super) struct Window {
    pub hwnd: HWND,
    pub frame_pid: u32,
    pub uia_hwnd: HWND,
    pub info: DesktopWindowInfo,
    // Keep original process objects alive while checking HWND ownership.
    _frame_process: Option<OwnedHandle>,
    _process: Option<OwnedHandle>,
    trusted_image: bool,
}

fn describe(hwnd: HWND, foreground: HWND) -> Option<Window> {
    let frame_pid = owner(hwnd);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if frame_pid == 0
        || unsafe { IsWindowVisible(hwnd) == 0 || GetWindowRect(hwnd, &mut r) == 0 }
        || is_cloaked(hwnd)
        || r.right <= r.left
        || r.bottom <= r.top
    {
        return None;
    }
    let mut buf = [0u16; 4096];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return None;
    }
    let raw_title = String::from_utf16_lossy(&buf[..n as usize]);
    if raw_title.trim().is_empty() {
        return None;
    }
    let (frame_handle, frame_path) = image(frame_pid)
        .map(|(h, p)| (Some(h), p))
        .unwrap_or_default();
    if owner(hwnd) != frame_pid {
        return None;
    }
    let hosted = if is_trusted_uwp_host(&frame_path)
        && class_name(hwnd).eq_ignore_ascii_case("ApplicationFrameWindow")
    {
        find_trusted_uwp_child(hwnd, frame_pid)
    } else {
        None
    };
    let (uia_hwnd, pid, process_name, process_handle, trusted_image, frame_process) =
        if let Some(child) = hosted {
            (
                child.hwnd,
                child.pid,
                child.process_name,
                Some(child.handle),
                true,
                frame_handle,
            )
        } else {
            let name = basename(&frame_path);
            let ok = trusted(&name, &frame_path);
            (hwnd, frame_pid, name, frame_handle, ok, None)
        };
    let title = if n as usize == buf.len() - 1 {
        REDACTED.into()
    } else {
        redact(&process_name, &raw_title)
    };
    let automation_allowed = uia::allowed(&process_name, true) && trusted_image;
    Some(Window {
        hwnd,
        frame_pid,
        uia_hwnd,
        _frame_process: frame_process,
        _process: process_handle,
        trusted_image,
        info: DesktopWindowInfo {
            hwnd_hex: format!("0x{:X}", hwnd as usize),
            pid,
            process_name,
            title,
            is_foreground: hwnd == foreground,
            is_minimized: unsafe { IsIconic(hwnd) != 0 },
            rect: [r.left, r.top, r.right, r.bottom],
            automation_allowed,
        },
    })
}

fn windows(foreground: HWND) -> Result<impl Iterator<Item = Window>> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        // EnumWindows calls synchronously with the pointer supplied below.
        unsafe { (*(data as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut handles: Vec<HWND> = Vec::new();
    if unsafe { EnumWindows(Some(collect), &mut handles as *mut _ as LPARAM) } == 0 {
        return Err(last_error());
    }
    handles.sort_by_key(|&h| h != foreground);
    Ok(handles
        .into_iter()
        .filter_map(move |h| describe(h, foreground)))
}

pub(super) fn snapshot() -> DesktopSnapshot {
    let fg = unsafe { GetForegroundWindow() };
    let list: Vec<DesktopWindowInfo> = windows(fg)
        .into_iter()
        .flatten()
        .take(40)
        .map(|w| w.info)
        .collect();
    let (foreground_pid, foreground_process) = if let Some(first) = list.first().filter(|w| w.is_foreground) {
        (first.pid, first.process_name.clone())
    } else {
        let fg_pid = owner(fg);
        let fg_proc = image(fg_pid)
            .map(|(_, p)| basename(&p))
            .unwrap_or_default();
        (fg_pid, fg_proc)
    };
    DesktopSnapshot {
        observation_id: crate::next_observation_id(),
        observed_at_ms: crate::now_ms(),
        screen_width: unsafe { GetSystemMetrics(SM_CXSCREEN) },
        screen_height: unsafe { GetSystemMetrics(SM_CYSCREEN) },
        foreground_pid,
        foreground_process,
        windows: list,
    }
}

fn validate_live_ownership(window: &Window, process: &str) -> Result<()> {
    if uia::allowed(process, false) && !window.trusted_image {
        return Err(ForbiddenTarget("应用安装路径不可信".into()));
    }
    if owner(window.hwnd) != window.frame_pid
        || owner(window.uia_hwnd) != window.info.pid
        || (window.uia_hwnd != window.hwnd
            && unsafe { GetAncestor(window.uia_hwnd, GA_ROOT) } != window.hwnd)
    {
        return Err(NotFound("窗口已变化".into()));
    }
    Ok(())
}

pub(super) fn find(process: &str, title: Option<&str>) -> Result<Window> {
    let title = title.unwrap_or_default().to_lowercase();
    let mut candidates = windows(unsafe { GetForegroundWindow() })?.filter(|w| {
        w.info.process_name.eq_ignore_ascii_case(process)
            && w.info.title.to_lowercase().contains(&title)
    });
    let window = candidates
        .next()
        .ok_or_else(|| NotFound("未找到匹配窗口".into()))?;
    if candidates.next().is_some() {
        return Err(Invalid("匹配多个窗口，请指定唯一窗口标题".into()));
    }
    validate_live_ownership(&window, process)?;
    Ok(window)
}

pub(super) fn find_bound(
    process: &str,
    binding: &WindowBinding,
    reject_minimized: bool,
) -> Result<Window> {
    if let Some(title) = binding.window_title.as_deref() {
        if title.trim().is_empty()
            || title.chars().any(char::is_control)
            || title.encode_utf16().count() > 4095
        {
            return Err(Invalid("窗口标题无效".into()));
        }
    }
    let window = if let Some(hwnd_hex) = binding.hwnd_hex.as_deref() {
        let valid_hex = hwnd_hex
            .strip_prefix("0x")
            .or_else(|| hwnd_hex.strip_prefix("0X"))
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit()));
        if !valid_hex {
            return Err(Invalid("窗口句柄格式无效".into()));
        }
        let found = windows(unsafe { GetForegroundWindow() })?
            .find(|w| w.info.hwnd_hex.eq_ignore_ascii_case(hwnd_hex))
            .ok_or_else(|| NotFound("原观测窗口已关闭或不可见，请重新探测".into()))?;
        if !found.info.process_name.eq_ignore_ascii_case(process) {
            return Err(ForbiddenTarget("窗口句柄所属进程已变化，请重新探测".into()));
        }
        validate_live_ownership(&found, process)?;
        found
    } else {
        find(process, binding.window_title.as_deref())?
    };
    if let Some(expected_pid) = binding.pid {
        if window.info.pid != expected_pid {
            return Err(Invalid("目标窗口进程 PID 已变化，请重新探测并审批".into()));
        }
    }
    if let Some(expected_title) = binding.window_title.as_deref() {
        if window.info.title != expected_title {
            return Err(ForbiddenTarget(
                "窗口标题已变化，请重新探测并审批".into(),
            ));
        }
    }
    if reject_minimized && window.info.is_minimized {
        return Err(Invalid("目标窗口已最小化，请先还原并重新探测控件".into()));
    }
    Ok(window)
}

const PROTECTED_PROCESSES: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "csrss.exe",
    "winlogon.exe",
    "Cindy.exe",
    "agy.exe",
    "Antigravity.exe",
    "orca.exe",
    "codex.exe",
    "claude.exe",
    "jarvis-daemon.exe",
    "jarvis-ui.exe",
];

fn check_manage_process(process: &str, action: Option<&str>) -> Result<()> {
    if process.trim().is_empty()
        || process.contains(['/', '\\', ':', '\0'])
        || PROTECTED_PROCESSES
            .iter()
            .any(|p| process.eq_ignore_ascii_case(p))
        || (action == Some("close_settings") && !process.eq_ignore_ascii_case("SystemSettings.exe"))
    {
        return Err(ForbiddenTarget("禁止操作该窗口".into()));
    }
    Ok(())
}

pub(super) fn verify_alive(
    process: &str,
    binding: &WindowBinding,
    reject_minimized: bool,
) -> Result<()> {
    check_manage_process(process, None)?;
    find_bound(process, binding, reject_minimized).map(drop)
}

fn state(h: HWND, pid: u32) -> String {
    unsafe {
        if owner(h) != pid || IsWindowVisible(h) == 0 {
            "窗口已消失"
        } else if IsIconic(h) != 0 {
            "已最小化"
        } else if IsZoomed(h) != 0 {
            "已最大化"
        } else if GetForegroundWindow() == h {
            "前台"
        } else {
            "普通"
        }
    }
    .into()
}

pub(super) fn window_action_verified(action: &str, after: &str) -> bool {
    match action {
        "focus" => after == "前台",
        "minimize" => after == "已最小化",
        "maximize" => after == "已最大化",
        "restore" => matches!(after, "普通" | "前台"),
        "close_settings" => after == "窗口已消失",
        _ => false,
    }
}

fn execute_manage(w: Window, action: &str) -> Result<ComputerUseActionOutcome> {
    let h = w.hwnd;
    let before = state(h, w.frame_pid);
    if owner(h) != w.frame_pid || owner(w.uia_hwnd) != w.info.pid {
        return Err(NotFound("窗口已变化".into()));
    }
    let result = unsafe {
        match action {
            "focus" => {
                if IsIconic(h) != 0 {
                    ShowWindowAsync(h, SW_RESTORE);
                }
                if owner(h) != w.frame_pid || owner(w.uia_hwnd) != w.info.pid {
                    return Err(NotFound("窗口已变化".into()));
                }
                SetForegroundWindow(h)
            }
            "minimize" => ShowWindowAsync(h, SW_MINIMIZE),
            "maximize" => ShowWindowAsync(h, SW_MAXIMIZE),
            "restore" => ShowWindowAsync(h, SW_RESTORE),
            "close_settings" => PostMessageW(h, WM_CLOSE, 0, 0),
            _ => unreachable!(),
        }
    };
    if result == 0 {
        return Err(ComputerUseError::Win32("Windows 未接受窗口操作".into()));
    }
    let deadline = Instant::now() + Duration::from_millis(400);
    let after = loop {
        let cur = state(h, w.frame_pid);
        if window_action_verified(action, &cur) || Instant::now() >= deadline {
            break cur;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let verified = window_action_verified(action, &after);
    let (ok, verification, summary) = if verified {
        (
            true,
            ActionVerification::Verified,
            format!("已完成窗口操作 {action} 并核验状态（{before} -> {after}）"),
        )
    } else {
        (
            false,
            ActionVerification::Unchanged,
            format!("已请求窗口操作 {action}，但后置核验发现状态未达预期（{before} -> {after}）"),
        )
    };
    Ok(ComputerUseActionOutcome {
        ok,
        verification,
        target: format!("{} {}", w.info.process_name, w.info.hwnd_hex),
        summary,
        before_state: Some(before.clone()),
        after_state: Some(after.clone()),
        evidence: Some(format!("window_state: {before} -> {after}")),
    })
}

pub(super) fn manage(
    process: &str,
    title: Option<&str>,
    action: &str,
) -> Result<ComputerUseActionOutcome> {
    check_manage_process(process, Some(action))?;
    if !matches!(
        action,
        "focus" | "minimize" | "maximize" | "restore" | "close_settings"
    ) {
        return Err(Invalid("不支持的窗口操作".into()));
    }
    let w = find(process, title)?;
    execute_manage(w, action)
}

pub(super) fn manage_bound(
    process: &str,
    action: &str,
    binding: &WindowBinding,
) -> Result<ComputerUseActionOutcome> {
    check_manage_process(process, Some(action))?;
    if !matches!(
        action,
        "focus" | "minimize" | "maximize" | "restore" | "close_settings"
    ) {
        return Err(Invalid("不支持的窗口操作".into()));
    }
    let w = find_bound(process, binding, false)?;
    execute_manage(w, action)
}
