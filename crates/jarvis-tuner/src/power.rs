use crate::{system, Journal, TunerError};
use jarvis_protocol::{LedgerCategory, PowerPlanInfo, ScenePresetId, TunerActionResult};
use std::{
    ffi::OsString,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::Command,
};
use windows_sys::Win32::{
    Globalization::{GetOEMCP, MultiByteToWideChar},
    System::{SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW},
};

fn decode(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    let mut buf = vec![0u16; bytes.len()];
    // Redirected powercfg output commonly uses the system OEM code page.
    let len = unsafe {
        MultiByteToWideChar(
            GetOEMCP(),
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    String::from_utf16_lossy(&buf[..len as usize])
}

fn run(args: &[&str]) -> Result<String, TunerError> {
    let mut dir = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if n == 0 || n >= dir.len() {
        return Err(system("无法定位 Windows 系统目录"));
    }
    let exe = PathBuf::from(OsString::from_wide(&dir[..n])).join("powercfg.exe");
    let out = Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(system)?;
    if !out.status.success() {
        return Err(system(format!(
            "powercfg {} {} {}",
            out.status,
            decode(&out.stdout).trim(),
            decode(&out.stderr).trim()
        )));
    }
    Ok(decode(&out.stdout))
}

pub fn valid(guid: &str) -> bool {
    guid.len() == 36
        && guid.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn parse(text: &str) -> Vec<PowerPlanInfo> {
    text.lines()
        .filter_map(|line| {
            let (head, rest) = line.split_once('(')?;
            let guid = head.split_whitespace().last()?;
            if !valid(guid) {
                return None;
            }
            let (name, tail) = rest.rsplit_once(')')?;
            Some(PowerPlanInfo {
                guid: guid.to_ascii_lowercase(),
                name: name.trim().into(),
                active: tail.trim() == "*",
            })
        })
        .collect()
}

pub fn list() -> Result<Vec<PowerPlanInfo>, TunerError> {
    let plans = parse(&run(&["/list"])?);
    if plans.is_empty() {
        return Err(system("未能读取电源方案"));
    }
    Ok(plans)
}

fn active(plans: &[PowerPlanInfo]) -> Result<&str, TunerError> {
    plans
        .iter()
        .find(|p| p.active)
        .map(|p| p.guid.as_str())
        .ok_or_else(|| system("无法识别当前电源方案"))
}

fn activate(guid: &str) -> Result<(), TunerError> {
    if !valid(guid) {
        return Err(system("电源方案 GUID 格式无效"));
    }
    run(&["/setactive", guid])?;
    Ok(())
}

fn rollback_guid<'a>(
    previous: &'a str,
    applied: &str,
    current: &str,
) -> Result<Option<&'a str>, TunerError> {
    if !valid(previous) || !valid(applied) {
        return Err(system("电源回滚数据无效"));
    }
    if current.eq_ignore_ascii_case(previous) {
        return Ok(None);
    }
    if !current.eq_ignore_ascii_case(applied) {
        return Err(system("电源方案已另行更改，取消覆盖"));
    }
    Ok(Some(previous))
}

pub fn restore(previous: &str, applied: &str) -> Result<(), TunerError> {
    if let Some(guid) = rollback_guid(previous, applied, active(&list()?)?)? {
        activate(guid)?;
    }
    Ok(())
}

pub fn set(guid: &str, journal: &Journal) -> Result<TunerActionResult, TunerError> {
    if !valid(guid) {
        return Err(system("电源方案 GUID 格式无效"));
    }
    let plans = list()?;
    let plan = plans
        .iter()
        .find(|p| p.guid.eq_ignore_ascii_case(guid))
        .ok_or_else(|| TunerError::NotFound(guid.into()))?;
    let previous = active(&plans)?;
    if previous == plan.guid {
        return Ok(journal.result("电源方案已生效", None));
    }
    activate(&plan.guid)?;
    let id = journal
        .record(
            LedgerCategory::PowerPlan,
            "切换电源方案",
            "powercfg",
            Some(previous.into()),
            plan.guid.clone(),
        )
        .or_else(|err| crate::compensate(err, restore(previous, &plan.guid)))?;
    Ok(journal.result(&format!("已切换至{}", plan.name), id))
}

fn preferred(plans: &[PowerPlanInfo], preset: ScenePresetId) -> Option<&PowerPlanInfo> {
    use ScenePresetId::*;
    let choices: &[(&str, &str, &str)] = match preset {
        Balanced => &[("381b4222-f694-41f0-9685-ff5bb260df2e", "平衡", "balanced")],
        Performance => &[
            (
                "e9a42b02-d5df-448d-aa00-03f14749eb61",
                "卓越性能",
                "ultimate performance",
            ),
            (
                "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
                "高性能",
                "high performance",
            ),
        ],
        Quiet => &[(
            "a1841308-3541-4fab-bc81-f71556f20b4a",
            "节能",
            "power saver",
        )],
        Focus => return None,
    };
    choices.iter().find_map(|&(guid, zh, en)| {
        plans.iter().find(|p| p.guid == guid).or_else(|| {
            plans
                .iter()
                .find(|p| p.name == zh || p.name.eq_ignore_ascii_case(en))
        })
    })
}

pub fn scene(preset: ScenePresetId, journal: &Journal) -> Result<TunerActionResult, TunerError> {
    let plans = list()?;
    let plan = preferred(&plans, preset)
        .ok_or_else(|| TunerError::NotFound("本机无对应电源方案".into()))?;
    set(&plan.guid, journal)
}

#[cfg(test)]
mod tests {
    use super::*;
    const GUID: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
    #[test]
    fn bilingual_and_custom_names() {
        let plans=parse(&format!("现有电源使用方案 (* Active)\r\n电源方案 GUID: {GUID}  (平衡) *\r\nPower Scheme GUID: 8C5E7FDA-E8BF-4A96-9A85-A6E23A8C635C (High performance (AC))\n"));
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].name, "平衡");
        assert_eq!(active(&plans).unwrap(), GUID);
        assert_eq!(
            preferred(&plans, ScenePresetId::Performance).unwrap().name,
            "High performance (AC)"
        );
        assert!(!plans[1].active);
        assert!(parse(&format!("Power Scheme GUID: {GUID} (Balanced) *"))[0].active);
        assert!(preferred(&plans, ScenePresetId::Quiet).is_none());
    }
    #[test]
    fn strict_guid_and_rollback() {
        assert!(valid(GUID));
        let applied = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        assert_eq!(rollback_guid(GUID, applied, applied).unwrap(), Some(GUID));
        assert_eq!(rollback_guid(GUID, applied, GUID).unwrap(), None);
        assert!(rollback_guid(GUID, applied, "a1841308-3541-4fab-bc81-f71556f20b4a").is_err());
        for bad in [
            "",
            &GUID[1..],
            &GUID.replace('-', "0"),
            &GUID.replace('3', "g"),
            &format!("{GUID} /list"),
        ] {
            assert!(!valid(bad));
            assert!(rollback_guid(bad, GUID, GUID).is_err());
        }
    }
}
