use super::{
    desktop, settings, uia, ComputerUseEngine as Engine, ComputerUseError, CuResult as Result,
};
fn forbidden<T>(r: Result<T>) {
    assert!(matches!(r, Err(ComputerUseError::ForbiddenTarget(_))))
}

#[test]
fn desktop_is_bounded_and_foreground_first() {
    let d1 = Engine::inspect_desktop();
    let d2 = Engine::inspect_desktop();
    assert!(d1.observation_id >= 1 && d2.observation_id > d1.observation_id);
    assert!(d1.observed_at_ms > 0 && d2.observed_at_ms >= d1.observed_at_ms);
    assert!(d1.screen_width > 0 && d1.screen_height > 0);
    assert!(d1.windows.len() <= 40);
    for (i, w) in d1.windows.iter().enumerate() {
        assert!(!w.title.trim().is_empty());
        assert!(w.rect[2] > w.rect[0] && w.rect[3] > w.rect[1]);
        assert!(!w.is_foreground || (i == 0 && w.pid == d1.foreground_pid));
        assert!(!w.automation_allowed || uia::allowed(&w.process_name, true));
    }
}

#[test]
fn titles_are_redacted() {
    for p in [
        "KeePassXC",
        "1Password",
        "Bitwarden",
        "enpass",
        "lastpass",
        "WeChat",
        "Weixin",
        "QQ",
        "Telegram",
        "Outlook",
        "Thunderbird",
    ] {
        assert_eq!(
            desktop::redact(&format!("{p}.exe"), "private"),
            desktop::REDACTED
        )
    }
    for t in [
        "Password",
        "密码",
        "私钥",
        "TOKEN",
        "secret",
        "SETTINGS.JSON",
        "网银",
        "otp",
        "验证码",
    ] {
        assert_eq!(
            desktop::redact("foo.exe", &format!("test {t} - Foo")),
            desktop::REDACTED
        )
    }
    assert_eq!(desktop::redact("app.exe", "公开"), "公开");
    assert_eq!(desktop::redact("", "unknown"), desktop::REDACTED);
}

#[test]
fn settings_pages_are_exact() {
    let pages = Engine::allowed_settings_uris();
    assert_eq!(pages.len(), 12);
    for suffix in [
        "display-advanced",
        "display-advancedgraphics",
        "display",
        "gaming-gamemode",
        "gaming-gamedvr",
        "powersleep",
        "startupapps",
        "windowsdefender",
        "delivery-optimization",
        "easeofaccess-keyboard",
        "storagepolicies",
        "network-status",
    ] {
        assert!(!settings::validate(&format!("ms-settings:{suffix}"))
            .unwrap()
            .is_empty())
    }
    for uri in [
        "ms-settings:recovery",
        "https://evil.com",
        "cmd.exe",
        "file:///C:/Windows",
        "ms-settings:display ",
        "MS-SETTINGS:display",
        "ms-settings:display?foo",
        "ms-settings:display\0",
    ] {
        forbidden(Engine::open_windows_settings(uri))
    }
}

#[test]
fn process_limits_precede_window_lookup() {
    assert_eq!(Engine::allowed_ui_processes().len(), 6);
    for p in [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wt.exe",
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "Cindy.exe",
        "agy.exe",
        "codex.exe",
        "claude.exe",
        "orca.exe",
        "explorer.exe",
        "wechat.exe",
        "keepass.exe",
        "SystemSettings.exe.bak",
        r"C:\SystemSettings.exe",
        "",
    ] {
        forbidden(Engine::inspect_window_controls(p, None));
        forbidden(Engine::operate_ui_control(p, None, "OK", None, "invoke"));
    }
    assert!(uia::allowed("TASKMGR.exe", false));
    forbidden(Engine::operate_ui_control(
        "taskmgr.exe",
        None,
        "OK",
        None,
        "invoke",
    ));
    for p in [
        "SystemSettings.exe",
        "nvcplui.exe",
        "RadeonSoftware.exe",
        "control.exe",
        "msconfig.exe",
    ] {
        assert!(uia::allowed(p, true));
        assert!(!desktop::trusted(
            p,
            &std::path::Path::new(r"C:\Users\Public").join(p)
        ));
    }
    assert!(desktop::trusted(
        "systemsettings.exe",
        &desktop::windows_dir()
            .unwrap()
            .join(r"ImmersiveControlPanel\SystemSettings.exe")
    ));
    assert!(desktop::is_trusted_uwp_host(
        &desktop::windows_dir()
            .unwrap()
            .join(r"System32\ApplicationFrameHost.exe")
    ));
    assert!(!desktop::is_trusted_uwp_host(std::path::Path::new(
        r"C:\Users\Public\ApplicationFrameHost.exe"
    )));
}

#[test]
fn rejects_destructive_labels_and_invalid_actions() {
    for name in [
        "删除",
        "卸载",
        "重置此电脑",
        "重置",
        "格式化",
        "清除全部",
        "恢复出厂",
        "停用所有",
        "Delete",
        "Uninstall",
        "RESET THIS PC",
        "Format",
        "Factory Reset",
        "重启",
        "关机",
        "注销",
        "睡眠",
        "休眠",
        "恢复默认",
        "关闭保护",
        "停用实时",
        "Shutdown",
        "Restart",
        "Sign out",
        "Restore defaults",
        "Disable real-time",
        "Turn off firewall",
        "BitLocker",
        "Erase",
    ] {
        forbidden(Engine::operate_ui_control(
            "SystemSettings.exe",
            None,
            &format!("> {name}..."),
            None,
            "invoke",
        ))
    }
    for ty in ["Edit", "Hyperlink", "TreeItem", "Pane", "Unknown"] {
        forbidden(Engine::operate_ui_control(
            "control.exe",
            None,
            "OK",
            Some(ty),
            "focus",
        ));
    }
    for a in ["Invoke", "click", "toggle ", "sendkeys", "inspect", ""] {
        assert!(matches!(
            Engine::operate_ui_control("control.exe", None, "OK", None, a),
            Err(ComputerUseError::Invalid(_))
        ));
    }
}

#[test]
fn protects_hosts_and_closes_only_settings() {
    for p in [
        "explorer.exe",
        "dwm.exe",
        "csrss.exe",
        "winlogon.exe",
        "CINDY.EXE",
        "agy.exe",
        "Antigravity.exe",
        "orca.exe",
        "codex.exe",
        "claude.exe",
        "jarvis-daemon.exe",
        "jarvis-ui.exe",
        "",
    ] {
        forbidden(Engine::manage_window(p, None, "minimize"));
    }
    for p in ["notepad.exe", "control.exe", "SystemSettings.exe.bak"] {
        forbidden(Engine::manage_window(p, None, "close_settings"));
    }
    assert!(matches!(
        Engine::manage_window("notepad.exe", None, "close"),
        Err(ComputerUseError::Invalid(_))
    ));
}

#[test]
fn decodes_controls_and_action_states() {
    let result=uia::parse(r#"{"kind":"controls","controls":[{"name":"游戏模式","control_type":"CheckBox","automation_id":"id","enabled":true,"toggle_state":"On","is_selected":false,"bounds":[1,2,3,4]}]}"#.as_bytes()).unwrap();
    let uia::Response::Controls { controls } = result else {
        panic!()
    };
    assert_eq!(controls.len(), 1);
    assert_eq!(controls[0].name, "游戏模式");
    assert_eq!(controls[0].bounds, Some([1, 2, 3, 4]));
    assert_eq!(controls[0].is_selected, Some(false));
    let uia::Response::Action {
        before_state,
        after_state,
    } = uia::parse(br#"{"kind":"action","before_state":"Off","after_state":"On"}"#).unwrap()
    else {
        panic!()
    };
    assert_eq!(before_state.as_deref(), Some("Off"));
    assert_eq!(after_state.as_deref(), Some("On"));
}

#[test]
fn malformed_output_fails_closed() {
    for s in [
        "",
        "null",
        "{}",
        "not JSON",
        r#"{"kind":"controls"}"#,
        r#"{"kind":"controls","controls":[{}]}"#,
        r#"{"kind":"unknown"}"#,
        r#"{"kind":"error","line":1}"#,
    ] {
        assert!(matches!(
            uia::parse(s.as_bytes()),
            Err(ComputerUseError::Win32(_))
        ));
    }
    forbidden(uia::parse(br#"{"kind":"forbidden"}"#));
}

#[test]
fn only_environment_carries_untrusted_text() {
    let value = "abc';$(throw 1);#中文";
    let cmd = uia::command(123, 456, value, value, "toggle").unwrap();
    assert!(cmd.get_args().all(|a| !a.to_string_lossy().contains(value)));
    assert_eq!(
        cmd.get_envs()
            .filter(|(_, v)| v.is_some_and(|s| s == value))
            .count(),
        2
    );
}

// Use a private, transparent WPF window with its own UIA provider. No settings,
// user windows, real input, or application activation are involved.
#[test]
fn native_uia_on_private_checkbox() {
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        // Headless CI VMs lack an interactive desktop session for cold WPF UIA within 8s.
        return;
    }
    use std::{
        io::{BufRead, BufReader},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    const FIXTURE: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework
$window = [Windows.Window]::new()
$window.WindowStyle = 'None'
$window.AllowsTransparency = $true
$window.Opacity = 0
$window.ShowActivated = $false
$window.ShowInTaskbar = $false
$window.Left = -10000
$window.Width = 240
$window.Height = 80
$box = [Windows.Controls.CheckBox]::new()
$box.Content = '测试 $(throw 1)'
$panel = [Windows.Controls.StackPanel]::new()
[void]$panel.Children.Add($box)
foreach ($text in 'duplicate','duplicate','disabled','删除') {
    $other = [Windows.Controls.CheckBox]::new()
    $other.Content = $text
    $other.IsEnabled = $text -ne 'disabled'
    [void]$panel.Children.Add($other)
}
$edit = [Windows.Controls.TextBox]::new()
[Windows.Automation.AutomationProperties]::SetName($edit, 'readonly-probe')
[void]$panel.Children.Add($edit)
$window.Content = $panel
$timer = [Windows.Threading.DispatcherTimer]::new()
$timer.Interval = [TimeSpan]::FromSeconds(20)
$timer.add_Tick({ [Windows.Threading.Dispatcher]::CurrentDispatcher.InvokeShutdown() })
$timer.Start()
$window.Show()
[Console]::WriteLine([Windows.Interop.WindowInteropHelper]::new($window).Handle.ToInt64())
[Windows.Threading.Dispatcher]::Run()
"#;
    let mut fixture = Command::new(
        desktop::windows_dir()
            .unwrap()
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    )
    .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", FIXTURE])
    .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let mut line = String::new();
    BufReader::new(fixture.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let h: usize = line.trim().parse().unwrap();
    let call = |owner, name, action| {
        uia::execute(&mut uia::command(h, owner, name, "CheckBox", action).unwrap())
    };
    let pid = fixture.id();
    forbidden(call(0, "", "inspect"));
    let uia::Response::Controls { controls } = call(pid, "", "inspect").unwrap() else {
        panic!()
    };
    assert_eq!(controls.len(), 6);
    assert!(controls.iter().any(|item| item.name == "readonly-probe" && item.control_type == "Edit"));
    forbidden(uia::execute(&mut uia::command(h, pid, "readonly-probe", "", "focus").unwrap()));
    assert_eq!(controls[0].name, "测试 $(throw 1)");
    forbidden(call(pid, "删除", "toggle"));
    for label in ["duplicate", "disabled"] {
        assert!(matches!(
            call(pid, label, "toggle"),
            Err(ComputerUseError::Invalid(_))
        ));
    }
    let mut cmd = uia::command(h, pid, &controls[0].name, "CheckBox", "toggle").unwrap();
    cmd.env("JARVIS_CU_AUTOMATION_ID", "wrong-auto-id");
    assert!(matches!(uia::execute(&mut cmd), Err(ComputerUseError::NotFound(_))));
    let mut cmd = uia::command(h, pid, &controls[0].name, "CheckBox", "toggle").unwrap();
    if let Some([l, t, r, b]) = controls[0].bounds {
        cmd.env(
            "JARVIS_CU_EXPECTED_BOUNDS",
            format!("{},{t},{},{b}", l + 200, r + 200),
        );
        assert!(
            matches!(uia::execute(&mut cmd), Err(ComputerUseError::Invalid(msg)) if msg.contains("状态已变化"))
        );
        cmd.env("JARVIS_CU_EXPECTED_BOUNDS", format!("{l},{t},{r},{b}"));
    }
    cmd.env("JARVIS_CU_EXPECTED", "On");
    assert!(
        matches!(uia::execute(&mut cmd),Err(ComputerUseError::Invalid(msg)) if msg.contains("状态已变化"))
    );
    cmd.env("JARVIS_CU_EXPECTED", "Off");
    let result = uia::execute(&mut cmd);
    fixture.kill().unwrap();
    fixture.wait().unwrap();
    let uia::Response::Action {
        before_state,
        after_state,
    } = result.unwrap()
    else {
        panic!()
    };
    assert_eq!(before_state.as_deref(), Some("Off"));
    assert_eq!(after_state.as_deref(), Some("On"));
}

#[test]
fn deterministic_post_evidence_settings_matching_and_hwnd_locks() {
    use super::{ActionVerification, ControlBinding, UiControlInfo, WindowBinding};

    // 1) Toggle / Select / Invoke deterministic post-action verification
    let ok_toggle = uia::evaluate_post_evidence(
        "toggle",
        "SystemSettings.exe / HAGS".into(),
        Some("Off".into()),
        Some("On".into()),
    );
    assert!(ok_toggle.ok && ok_toggle.verification == ActionVerification::Verified);
    assert!(ok_toggle.evidence.as_deref().unwrap().contains("Off -> On"));

    let stuck_toggle = uia::evaluate_post_evidence(
        "toggle",
        "SystemSettings.exe / HAGS".into(),
        Some("Off".into()),
        Some("Off".into()),
    );
    assert!(!stuck_toggle.ok && stuck_toggle.verification == ActionVerification::Unchanged);

    let unknown_toggle = uia::evaluate_post_evidence(
        "toggle",
        "SystemSettings.exe / HAGS".into(),
        Some("Off".into()),
        None,
    );
    assert!(
        !unknown_toggle.ok && unknown_toggle.verification == ActionVerification::SubmittedUnverified
    );

    let ok_select = uia::evaluate_post_evidence(
        "select",
        "nvcplui.exe / 最高性能优先".into(),
        Some("False".into()),
        Some("True".into()),
    );
    assert!(ok_select.ok && ok_select.verification == ActionVerification::Verified);

    let stuck_select = uia::evaluate_post_evidence(
        "select",
        "nvcplui.exe / 最高性能优先".into(),
        Some("False".into()),
        Some("False".into()),
    );
    assert!(!stuck_select.ok && stuck_select.verification == ActionVerification::Unchanged);

    let button_invoke =
        uia::evaluate_post_evidence("invoke", "control.exe / 应用".into(), None, None);
    assert!(button_invoke.ok && button_invoke.verification == ActionVerification::SubmittedUnverified);

    // 2) Settings page deterministic evidence matching for all 12 allowlisted URIs
    for &(uri, _) in Engine::allowed_settings_uris() {
        let kws = settings::page_keywords(uri);
        assert!(!kws.is_empty(), "missing keywords for {uri}");
        let sample = UiControlInfo {
            name: format!("设置项 · {}", kws[0]),
            control_type: "CheckBox".into(),
            automation_id: "toggle_1".into(),
            enabled: true,
            toggle_state: Some("On".into()),
            is_selected: None,
            bounds: Some([10, 10, 100, 40]),
        };
        assert!(
            settings::match_page_evidence(uri, "设置", std::slice::from_ref(&sample)).is_some(),
            "expected match for {uri}"
        );
        assert!(settings::match_page_evidence(uri, "无关主页", &[]).is_none());
    }

    // 3) Window state verification & HWND format / missing-handle lock rejection
    assert!(desktop::window_action_verified("minimize", "已最小化"));
    assert!(!desktop::window_action_verified("minimize", "普通"));
    assert!(desktop::window_action_verified("close_settings", "窗口已消失"));
    assert!(matches!(
        Engine::verify_window_alive(
            "SystemSettings.exe",
            &WindowBinding {
                hwnd_hex: Some("not-hex".into()),
                ..Default::default()
            },
            true
        ),
        Err(ComputerUseError::Invalid(_))
    ));
    assert!(matches!(
        Engine::operate_ui_control_bound(
            "SystemSettings.exe",
            "游戏模式",
            "toggle",
            &ControlBinding {
                hwnd_hex: Some("0xDEADBEEF".into()),
                pid: Some(999_999),
                window_title: Some("设置".into()),
                control_type: Some("CheckBox".into()),
                expected_state: Some("Off".into()),
                ..Default::default()
            }
        ),
        Err(ComputerUseError::NotFound(_) | ComputerUseError::Win32(_))
    ));
}
