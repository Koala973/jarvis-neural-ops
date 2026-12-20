use super::*;
use std::process::Command;
pub(super) const PROCESSES: &[&str] = &[
    "System Settings",
    "SystemSettings.exe",
    "Activity Monitor",
    "Taskmgr.exe",
    "Calculator",
    "TextEdit",
];
fn allowed(n: &str) -> CuResult<&'static str> {
    match n {
        "SystemSettings.exe" => Ok("System Settings"),
        "Taskmgr.exe" => Ok("Activity Monitor"),
        _ => PROCESSES
            .iter()
            .copied()
            .find(|p| *p == n)
            .ok_or_else(|| ComputerUseError::ForbiddenTarget(n.into())),
    }
}
fn script(code: &str, args: &[&str]) -> CuResult<Vec<u8>> {
    Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", code, "--"])
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
        .ok_or_else(|| ComputerUseError::Win32("请检查自动化和辅助功能权限".into()))
}
pub(super) fn snapshot() -> DesktopSnapshot {
    let data = script(
        r#"function run(){
 ObjC.import('AppKit')
 let size=$.NSScreen.mainScreen.frame.size
 let result={screen_width:size.width,screen_height:size.height,foreground_pid:0,foreground_process:"",windows:[]}
 for(let p of Application('System Events').applicationProcesses.whose({backgroundOnly:false})()){
 try{
 let pid=p.unixId(), name=p.name(), front=p.frontmost()
 if(front){result.foreground_pid=pid;result.foreground_process=name}
 let index=0
 for(let w of p.windows()){
 let xy=w.position(),wh=w.size(),mini=false
 try{mini=w.attributes.byName("AXMinimized").value()}catch(e){}
 result.windows.push({hwnd_hex:pid.toString(16)+"-"+(++index),pid:pid,process_name:name,title:"",is_foreground:front&&index===1,is_minimized:mini,rect:[xy[0],xy[1],xy[0]+wh[0],xy[1]+wh[1]],automation_allowed:false})
 }
 }catch(e){}
 }
 return JSON.stringify(result)
}"#,
        &[],
    );
    let mut s: DesktopSnapshot = data
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_else(|| DesktopSnapshot {
            observation_id: 0,
            observed_at_ms: 0,
            screen_width: 0,
            screen_height: 0,
            foreground_pid: 0,
            foreground_process: String::new(),
            windows: vec![],
        });
    s.observation_id = next_observation_id();
    s.observed_at_ms = now_ms();
    for w in &mut s.windows {
        w.automation_allowed = allowed(&w.process_name).is_ok()
    }
    s
}
pub(super) fn manage(
    n: &str,
    title: Option<&str>,
    action: &str,
) -> CuResult<ComputerUseActionOutcome> {
    let name = allowed(n)?;
    if !matches!(action, "focus" | "minimize") {
        return Err(ComputerUseError::Invalid(action.into()));
    }
    script(
        r#"function run(a){
 let p=Application("System Events").applicationProcesses.byName(a[0])
 if(!p.exists()) throw Error()
 let w=p.windows().find(x=>!a[1]||x.name().includes(a[1]))
 if(!w)throw Error()
 w.attributes.byName("AXMinimized").value=a[2]==="minimize"
 if(a[2]==="focus"){p.frontmost=true;w.actions.byName("AXRaise").perform()}
 }"#,
        &[name, title.unwrap_or(""), action],
    )?;
    Ok(ComputerUseActionOutcome {
        ok: true,
        verification: ActionVerification::SubmittedUnverified,
        target: name.into(),
        summary: action.into(),
        before_state: None,
        after_state: None,
        evidence: None,
    })
}
pub(super) fn manage_bound(
    n: &str,
    action: &str,
    binding: &WindowBinding,
) -> CuResult<ComputerUseActionOutcome> {
    verify_alive(n, binding, false)?;
    manage(n, binding.window_title.as_deref(), action)
}
pub(super) fn verify_alive(
    n: &str,
    binding: &WindowBinding,
    _reject_minimized: bool,
) -> CuResult<()> {
    let name = allowed(n)?;
    let snap = snapshot();
    let found = snap.windows.iter().any(|w| {
        w.process_name == name
            && binding
                .hwnd_hex
                .as_deref()
                .is_none_or(|h| w.hwnd_hex.eq_ignore_ascii_case(h))
            && binding.pid.is_none_or(|pid| w.pid == pid)
    });
    found
        .then_some(())
        .ok_or_else(|| ComputerUseError::NotFound("目标窗口不存在或已关闭".into()))
}
pub(super) fn inspect(n: &str, title: Option<&str>) -> CuResult<WindowUiSnapshot> {
    let name = allowed(n)?;
    let data = script(
        r#"function run(a){
 let p=Application("System Events").applicationProcesses.byName(a[0])
 let w=p.windows().find(x=>!a[1]||x.name().includes(a[1]))
 let controls=[]
 for(let b of w.buttons()){controls.push({name:b.description()||"",control_type:"Button",automation_id:"",enabled:b.enabled(),toggle_state:null,is_selected:null,bounds:[0,0,0,0]})}
 return JSON.stringify({process_name:a[0],window_title:"",pid:p.unixId(),controls:controls})
 }"#,
        &[name, title.unwrap_or("")],
    )?;
    let mut snap: WindowUiSnapshot =
        serde_json::from_slice(&data).map_err(|_| ComputerUseError::NotFound(name.into()))?;
    snap.observation_id = next_observation_id();
    snap.observed_at_ms = now_ms();
    Ok(snap)
}
pub(super) fn operate(
    n: &str,
    _title_contains: Option<&str>,
    _: &str,
    _: Option<&str>,
    _: &str,
) -> CuResult<ComputerUseActionOutcome> {
    allowed(n)?;
    Err(ComputerUseError::ForbiddenTarget(
        "macOS 只允许窗口聚焦和最小化".into(),
    ))
}
pub(super) fn operate_bound(
    n: &str,
    control: &str,
    action: &str,
    binding: &ControlBinding,
) -> CuResult<ComputerUseActionOutcome> {
    operate(
        n,
        binding.window_title.as_deref(),
        control,
        binding.control_type.as_deref(),
        action,
    )
}
#[test]
fn protected() {
    assert!(manage("Jarvis", None, "focus").is_err());
    assert!(manage("Finder", None, "minimize").is_err());
    assert!(settings::validate("ms-settings:recovery").is_err());
    assert_eq!(settings::PAGES.len(), 12)
}
