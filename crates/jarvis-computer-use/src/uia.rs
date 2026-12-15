use crate::{
    desktop, ComputerUseActionOutcome,
    ComputerUseError::{self, ForbiddenTarget, Invalid, NotFound, Win32},
    CuResult as Result, UiControlInfo, WindowUiSnapshot,
};
use serde::Deserialize;
use std::{
    io::{self, Read},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub(super) const PROCESSES: &[&str] = &[
    "SystemSettings.exe",
    "nvcplui.exe",
    "RadeonSoftware.exe",
    "control.exe",
    "msconfig.exe",
    "Taskmgr.exe",
];
const WRITABLE: &[&str] = &[
    "CheckBox",
    "Button",
    "ComboBox",
    "ListItem",
    "RadioButton",
    "TabItem",
    "MenuItem",
    "Slider",
    "Custom",
];
const DENIED: &[&str] = &[
    "删除",
    "卸载",
    "重置此电脑",
    "重置",
    "格式化",
    "清除全部",
    "恢复出厂",
    "停用所有",
    "delete",
    "uninstall",
    "reset this pc",
    "format",
    "factory reset",
    "关机",
    "重启",
    "注销",
    "睡眠",
    "休眠",
    "恢复默认",
    "关闭保护",
    "停用实时",
    "关闭防火墙",
    "擦除",
    "shutdown",
    "shut down",
    "restart",
    "sign out",
    "restore defaults",
    "disable real-time",
    "turn off firewall",
    "bitlocker",
    "erase",
];

pub(super) fn allowed(process: &str, write: bool) -> bool {
    PROCESSES.iter().any(|p| process.eq_ignore_ascii_case(p))
        && !(write && process.eq_ignore_ascii_case("Taskmgr.exe"))
}

fn check_process(process: &str, write: bool) -> Result<()> {
    if !allowed(process, write) {
        return Err(ForbiddenTarget("应用不允许此操作".into()));
    }
    Ok(())
}

fn check_control(name: &str) -> Result<()> {
    let lower = name.to_ascii_lowercase();
    if DENIED.iter().any(|term| lower.contains(term)) {
        return Err(ForbiddenTarget("禁止破坏性控件".into()));
    }
    if name.trim().is_empty() || name.chars().any(char::is_control) || name.len() > 2048 {
        return Err(Invalid("控件名无效".into()));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
pub(super) enum Response {
    #[serde(rename = "controls")]
    Controls { controls: Vec<UiControlInfo> },
    #[serde(rename = "action")]
    Action {
        before_state: Option<String>,
        after_state: Option<String>,
    },
    #[serde(rename = "forbidden")]
    Forbidden,
    #[serde(rename = "changed")]
    Changed,
    #[serde(rename = "missing")]
    Missing,
    #[serde(rename = "ambiguous")]
    Ambiguous,
    #[serde(rename = "disabled")]
    Disabled,
    #[serde(rename = "unsupported")]
    Unsupported,
    #[serde(rename = "error")]
    Error { line: u32 },
}

pub(super) fn parse(bytes: &[u8]) -> Result<Response> {
    let response: Response =
        serde_json::from_slice(bytes).map_err(|_| Win32("UI Automation 未返回有效结果".into()))?;
    match response {
        Response::Forbidden => Err(ForbiddenTarget("控件或所属窗口未通过安全校验".into())),
        Response::Changed => Err(Invalid("控件状态已变化，请重新探测并审批".into())),
        Response::Missing => Err(NotFound("找不到指定控件或窗口".into())),
        Response::Ambiguous => Err(Invalid("匹配多个控件，请指定唯一名称与类型".into())),
        Response::Disabled => Err(Invalid("控件不可用".into())),
        Response::Unsupported => Err(Invalid("控件不支持该操作".into())),
        Response::Error { line } => Err(Win32(format!("UI Automation 执行失败，脚本行号 {line}"))),
        Response::Controls { ref controls } if controls.len() > 60 => {
            Err(Win32("控件数量超限".into()))
        }
        _ => Ok(response),
    }
}
fn io_error(e: io::Error) -> ComputerUseError {
    Win32(e.to_string())
}

// Drain stdout concurrently so a full pipe cannot stall the child. Bound both
// time and bytes, including when a descendant inherits the output handle.
fn run(command: &mut Command, limit: Duration) -> Result<Response> {
    const MAX_BYTES: u64 = 1024 * 1024;
    let deadline = Instant::now() + limit;
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io_error)?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    let read = std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let timeout = || Win32("UI Automation 超时，操作结果未知".into());
    let result = (|| {
        read.map_err(io_error)?;
        let bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| timeout())?
            .map_err(io_error)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Win32("控件数据过大".into()));
        }
        loop {
            if let Some(status) = child.try_wait().map_err(io_error)? {
                if !status.success() {
                    return Err(Win32("PowerShell 执行失败".into()));
                }
                return parse(&bytes);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(timeout());
            }
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub(super) fn command(
    hwnd: usize,
    pid: u32,
    name: &str,
    ty: &str,
    action: &str,
) -> Result<Command> {
    let root = desktop::windows_dir()?;
    let system = root.join("System32");
    let ps = system.join(r"WindowsPowerShell\v1.0");
    let mut cmd = Command::new(ps.join("powershell.exe"));
    cmd.current_dir(&system)
        .env_clear()
        .env("SystemRoot", &root)
        .env("windir", &root)
        .env("Path", &system)
        .env("PSModulePath", ps.join("Modules"))
        .env("JARVIS_CU_HWND", hwnd.to_string())
        .env("JARVIS_CU_PID", pid.to_string())
        .env("JARVIS_CU_CONTROL_NAME", name)
        .env("JARVIS_CU_CONTROL_TYPE", ty)
        .env("JARVIS_CU_ACTION", action)
        .env("JARVIS_CU_WRITABLE", WRITABLE.join("|"))
        .env("JARVIS_CU_DENIED", DENIED.join("|"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("uia.ps1"),
        ]);
    Ok(cmd)
}

pub(super) fn execute(cmd: &mut Command) -> Result<Response> {
    run(cmd, Duration::from_secs(8))
}

pub(super) fn inspect(process: &str, title: Option<&str>) -> Result<WindowUiSnapshot> {
    check_process(process, false)?;
    let w = desktop::find(process, title)?;
    let mut cmd = command(w.uia_hwnd as usize, w.info.pid, "", "", "inspect")?;
    let Response::Controls { controls } = execute(&mut cmd)? else {
        return Err(Win32("控件列表无效".into()));
    };
    Ok(WindowUiSnapshot {
        process_name: w.info.process_name,
        window_title: w.info.title,
        pid: w.info.pid,
        controls,
    })
}

pub(super) enum Title<'a> {
    Contains(&'a str),
    Exact(&'a str),
}

pub(super) fn operate(
    process: &str,
    title: Option<Title<'_>>,
    name: &str,
    ty: Option<&str>,
    action: &str,
    expected_state: Option<&str>,
) -> Result<ComputerUseActionOutcome> {
    check_process(process, true)?;
    check_control(name)?;
    if !matches!(action, "invoke" | "toggle" | "select" | "focus") {
        return Err(Invalid("不支持的控件操作".into()));
    }
    if ty.is_some_and(|s| !WRITABLE.iter().any(|t| t.eq_ignore_ascii_case(s))) {
        return Err(ForbiddenTarget("不允许操作该控件类型".into()));
    }
    if expected_state.is_some_and(|s| !matches!(s, "On" | "Off" | "Indeterminate")) {
        return Err(Invalid("预期控件状态无效".into()));
    }
    let (filter, exact) = match title {
        Some(Title::Exact(s)) => {
            if s.trim().is_empty()
                || s.chars().any(char::is_control)
                || s.encode_utf16().count() > 4095
            {
                return Err(Invalid("窗口标题无效".into()));
            }
            (Some(s), Some(s))
        }
        Some(Title::Contains(s)) => (Some(s), None),
        None => (None, None),
    };
    let w = desktop::find(process, filter)?;
    let mut cmd = command(
        w.uia_hwnd as usize,
        w.info.pid,
        name,
        ty.unwrap_or_default(),
        action,
    )?;
    if let Some(title) = exact {
        if title != w.info.title {
            return Err(ForbiddenTarget("窗口标题已变化，请重新探测并审批".into()));
        }
        cmd.env("JARVIS_CU_FRAME", (w.hwnd as usize).to_string())
            .env("JARVIS_CU_TITLE", title);
    }
    if let Some(state) = expected_state {
        cmd.env("JARVIS_CU_EXPECTED", state);
    }
    let Response::Action {
        before_state,
        after_state,
    } = execute(&mut cmd)?
    else {
        return Err(Win32("控件操作结果无效".into()));
    };
    Ok(ComputerUseActionOutcome {
        ok: true,
        target: format!("{} / {}", w.info.process_name, name),
        summary: format!("已执行控件操作 {action}"),
        before_state,
        after_state,
    })
}

#[test]
fn hard_timeout_stops_a_stalled_child() {
    let mut cmd = Command::new(
        desktop::windows_dir()
            .unwrap()
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "[Threading.Thread]::Sleep(10000)",
    ]);
    let start = Instant::now();
    assert!(matches!(run(&mut cmd,Duration::from_millis(100)),Err(Win32(s)) if s.contains("超时")));
    assert!(start.elapsed() < Duration::from_secs(5));
}
