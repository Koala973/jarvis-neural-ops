use crate::{
    desktop, ActionVerification, ComputerUseActionOutcome,
    ComputerUseError::{self, ForbiddenTarget, Invalid, NotFound, Uncertain, Win32},
    ControlBinding, CuResult as Result, UiControlInfo, WindowBinding, WindowUiSnapshot,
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
fn run(command: &mut Command, limit: Duration, mutating: bool) -> Result<Response> {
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
    let timeout = || {
        if mutating {
            Uncertain("UI Automation 超时，操作结果未知".into())
        } else {
            Win32("UI Automation 探测超时".into())
        }
    };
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
                    return Err(if mutating {
                        Uncertain("PowerShell UI Automation 异常退出，操作结果未知".into())
                    } else {
                        Win32("PowerShell 执行失败".into())
                    });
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
    run(cmd, Duration::from_secs(8), true)
}

fn execute_readonly(cmd: &mut Command) -> Result<Response> {
    run(cmd, Duration::from_secs(8), false)
}

pub(super) fn inspect(process: &str, title: Option<&str>) -> Result<WindowUiSnapshot> {
    check_process(process, false)?;
    let w = desktop::find(process, title)?;
    let mut cmd = command(w.uia_hwnd as usize, w.info.pid, "", "", "inspect")?;
    let Response::Controls { controls } = execute_readonly(&mut cmd)? else {
        return Err(Win32("控件列表无效".into()));
    };
    Ok(WindowUiSnapshot {
        observation_id: crate::next_observation_id(),
        observed_at_ms: crate::now_ms(),
        hwnd_hex: w.info.hwnd_hex,
        window_rect: w.info.rect,
        process_name: w.info.process_name,
        window_title: w.info.title,
        pid: w.info.pid,
        controls,
    })
}

pub(super) fn operate(
    process: &str,
    title_contains: Option<&str>,
    name: &str,
    ty: Option<&str>,
    action: &str,
) -> Result<ComputerUseActionOutcome> {
    validate_operate_inputs(process, name, ty, action, None, None)?;
    let w = desktop::find(process, title_contains)?;
    let mut cmd = command(
        w.uia_hwnd as usize,
        w.info.pid,
        name,
        ty.unwrap_or_default(),
        action,
    )?;
    let Response::Action {
        before_state,
        after_state,
    } = execute(&mut cmd)?
    else {
        return Err(Win32("控件操作结果无效".into()));
    };
    Ok(evaluate_post_evidence(
        action,
        format!("{} / {}", w.info.process_name, name),
        before_state,
        after_state,
    ))
}

pub(super) fn evaluate_post_evidence(
    action: &str,
    target: String,
    before_state: Option<String>,
    after_state: Option<String>,
) -> ComputerUseActionOutcome {
    match action {
        "toggle" => match (&before_state, &after_state) {
            (Some(b), Some(a)) if b != a => ComputerUseActionOutcome {
                ok: true,
                verification: ActionVerification::Verified,
                target,
                summary: format!("已切换控件状态并核验生效（{b} -> {a}）"),
                evidence: Some(format!("toggle_state: {b} -> {a}")),
                before_state,
                after_state,
            },
            (_, Some(a)) if before_state.as_deref() == Some(a.as_str()) => {
                ComputerUseActionOutcome {
                    ok: false,
                    verification: ActionVerification::Unchanged,
                    target,
                    summary: format!("已触发 toggle，但后置核验发现控件状态未变化（仍为 {a}）"),
                    evidence: Some(format!("toggle_state unchanged: {a}")),
                    before_state,
                    after_state,
                }
            }
            (None, Some(a)) => ComputerUseActionOutcome {
                ok: true,
                verification: ActionVerification::Verified,
                target,
                summary: format!("已切换控件状态并读取到当前状态 {a}"),
                evidence: Some(format!("toggle_state: {a}")),
                before_state,
                after_state,
            },
            (_, None) => ComputerUseActionOutcome {
                ok: false,
                verification: ActionVerification::SubmittedUnverified,
                target,
                summary: "已触发 toggle，但未能读取到变更后的控件状态（未证实达成）".into(),
                evidence: None,
                before_state,
                after_state,
            },
            _ => unreachable!(),
        },
        "select" => match after_state.as_deref() {
            Some("True") => ComputerUseActionOutcome {
                ok: true,
                verification: ActionVerification::Verified,
                target,
                summary: "已选中目标项并核验生效 (IsSelected=True)".into(),
                evidence: Some("is_selected: True".into()),
                before_state,
                after_state,
            },
            Some("False") => ComputerUseActionOutcome {
                ok: false,
                verification: ActionVerification::Unchanged,
                target,
                summary: "已触发 select，但后置核验发现目标项仍未被选中 (IsSelected=False)".into(),
                evidence: Some("is_selected: False".into()),
                before_state,
                after_state,
            },
            _ => ComputerUseActionOutcome {
                ok: true,
                verification: ActionVerification::SubmittedUnverified,
                target,
                summary: "已提交 select 操作（视图已收起或无选择状态位，待二次探测确认）".into(),
                evidence: None,
                before_state,
                after_state,
            },
        },
        "focus" => {
            let verified = after_state.as_deref() == Some("Focused");
            ComputerUseActionOutcome {
                ok: true,
                verification: if verified {
                    ActionVerification::Verified
                } else {
                    ActionVerification::SubmittedUnverified
                },
                target,
                summary: if verified {
                    "已聚焦目标控件并核验焦点生效".into()
                } else {
                    "已提交控件聚焦请求（待二次核实焦点状态）".into()
                },
                evidence: after_state.clone().map(|s| format!("focus_state: {s}")),
                before_state,
                after_state,
            }
        }
        _ => {
            let state_changed =
                after_state.is_some() && before_state.is_some() && after_state != before_state;
            ComputerUseActionOutcome {
                ok: true,
                verification: if state_changed {
                    ActionVerification::Verified
                } else {
                    ActionVerification::SubmittedUnverified
                },
                target,
                summary: if state_changed {
                    format!(
                        "已触发控件 {action} 并核验到状态变化（{} -> {}）",
                        before_state.as_deref().unwrap_or("?"),
                        after_state.as_deref().unwrap_or("?")
                    )
                } else {
                    format!("已提交控件操作 {action}（按钮触发无直接状态位，需结合界面二次探测确认）")
                },
                evidence: state_changed.then(|| {
                    format!(
                        "state: {} -> {}",
                        before_state.as_deref().unwrap_or("?"),
                        after_state.as_deref().unwrap_or("?")
                    )
                }),
                before_state,
                after_state,
            }
        }
    }
}

fn validate_operate_inputs(
    process: &str,
    name: &str,
    ty: Option<&str>,
    action: &str,
    expected_state: Option<&str>,
    automation_id: Option<&str>,
) -> Result<()> {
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
    if automation_id.is_some_and(|id| id.chars().any(char::is_control) || id.len() > 512) {
        return Err(Invalid("控件 AutomationId 无效".into()));
    }
    Ok(())
}



pub(super) fn operate_bound(
    process: &str,
    name: &str,
    action: &str,
    binding: &ControlBinding,
) -> Result<ComputerUseActionOutcome> {
    validate_operate_inputs(
        process,
        name,
        binding.control_type.as_deref(),
        action,
        binding.expected_state.as_deref(),
        binding.automation_id.as_deref(),
    )?;
    let has_strict_window_lock = binding.hwnd_hex.is_some() || binding.pid.is_some();
    let win_binding = WindowBinding {
        observation_id: binding.observation_id,
        hwnd_hex: binding.hwnd_hex.clone(),
        pid: binding.pid,
        window_title: binding.window_title.clone(),
    };
    let w = desktop::find_bound(process, &win_binding, has_strict_window_lock)?;
    let mut cmd = command(
        w.uia_hwnd as usize,
        w.info.pid,
        name,
        binding.control_type.as_deref().unwrap_or_default(),
        action,
    )?;
    if let Some(title) = binding.window_title.as_deref() {
        cmd.env("JARVIS_CU_FRAME", (w.hwnd as usize).to_string())
            .env("JARVIS_CU_TITLE", title);
    }
    if let Some(id) = binding.automation_id.as_deref().filter(|s| !s.is_empty()) {
        cmd.env("JARVIS_CU_AUTOMATION_ID", id);
    }
    if let Some(state) = binding.expected_state.as_deref() {
        cmd.env("JARVIS_CU_EXPECTED", state);
    }
    if let Some(selected) = binding.expected_selected {
        cmd.env(
            "JARVIS_CU_EXPECTED_SELECTED",
            if selected { "True" } else { "False" },
        );
    }
    if let Some([l, t, r, b]) = binding.expected_bounds {
        cmd.env("JARVIS_CU_EXPECTED_BOUNDS", format!("{l},{t},{r},{b}"));
    }
    let Response::Action {
        before_state,
        after_state,
    } = execute(&mut cmd)?
    else {
        return Err(Win32("控件操作结果无效".into()));
    };
    Ok(evaluate_post_evidence(
        action,
        format!("{} / {}", w.info.process_name, name),
        before_state,
        after_state,
    ))
}

#[test]
fn hard_timeout_stops_a_stalled_child() {
    let make_ps = || {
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
        cmd
    };
    let start = Instant::now();
    let mut mutating_cmd = make_ps();
    assert!(
        matches!(run(&mut mutating_cmd, Duration::from_millis(100), true), Err(Uncertain(s)) if s.contains("超时"))
    );
    let mut readonly_cmd = make_ps();
    assert!(
        matches!(run(&mut readonly_cmd, Duration::from_millis(100), false), Err(Win32(s)) if s.contains("超时"))
    );
    assert!(start.elapsed() < Duration::from_secs(5));
}
