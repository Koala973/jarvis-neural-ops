use crate::{
    lock,
    rules::{normalized, Rules},
    system, Journal, TunerError,
};
use jarvis_protocol::{GovernableProcess, LedgerCategory, TunerActionResult};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Mutex,
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, FILETIME, HANDLE},
    System::Threading::*,
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

#[derive(Default)]
pub(crate) struct Processes {
    system: Mutex<System>,
    suppressed_map: Mutex<HashMap<u32, u32>>,
    // A PID alone cannot distinguish a restarted process.
    created: Mutex<HashMap<u32, u64>>,
}

fn open(pid: u32, access: u32) -> Result<OwnedHandle, TunerError> {
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, pid) };
    if raw.is_null() {
        let err = std::io::Error::last_os_error();
        return Err(
            if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                TunerError::NotFound(pid.to_string())
            } else {
                system(err)
            },
        );
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn creation(raw: HANDLE) -> Result<u64, TunerError> {
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    if unsafe {
        GetProcessTimes(
            raw,
            &mut times[0],
            &mut times[1],
            &mut times[2],
            &mut times[3],
        )
    } == 0
    {
        return Err(system(std::io::Error::last_os_error()));
    }
    Ok((times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64)
}

fn image(raw: HANDLE) -> Result<String, TunerError> {
    let mut buf = vec![0u16; 32768];
    let mut n = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut n) } == 0 {
        return Err(system(std::io::Error::last_os_error()));
    }
    let path = String::from_utf16_lossy(&buf[..n as usize]);
    Ok(path.rsplit('\\').next().unwrap_or_default().to_string())
}

fn critical(raw: HANDLE) -> bool {
    let mut flag = 0;
    unsafe { IsProcessCritical(raw, &mut flag) == 0 || flag != 0 }
}

fn check(rules: &Rules, pid: u32, name: &str) -> Result<(), TunerError> {
    if let Some(reason) = rules.reason(pid, name) {
        return Err(TunerError::ProtectedProcess(format!(
            "{name} ({pid}) · {reason}"
        )));
    }
    Ok(())
}

// Keep the query handle open until the writable handle has been checked.
pub(crate) fn writable(
    rules: &Rules,
    pid: u32,
    access: u32,
) -> Result<(OwnedHandle, String), TunerError> {
    if pid == std::process::id() || pid <= 4 {
        return Err(TunerError::ProtectedProcess(pid.to_string()));
    }
    let unknown = || TunerError::ProtectedProcess(format!("无法验证进程身份 ({pid})"));
    let query = open(pid, 0).map_err(|err| match err {
        TunerError::NotFound(_) => err,
        _ => unknown(),
    })?;
    let name = image(query.as_raw_handle()).map_err(|_| unknown())?;
    check(rules, pid, &name)?;
    if critical(query.as_raw_handle()) {
        return Err(TunerError::ProtectedProcess(name));
    }
    let handle = open(pid, access)?;
    if creation(query.as_raw_handle())? != creation(handle.as_raw_handle())? {
        return Err(system("进程已更换"));
    }
    Ok((handle, name))
}

fn foreground() -> (u32, String) {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    }
    let name = open(pid, 0)
        .and_then(|h| image(h.as_raw_handle()))
        .unwrap_or_default();
    (pid, normalized(&name))
}

fn background_app(name: &str) -> bool {
    matches!(
        normalized(name).as_str(),
        "chrome"
            | "msedge"
            | "firefox"
            | "brave"
            | "opera"
            | "vivaldi"
            | "qbittorrent"
            | "thunder"
            | "telegram"
            | "wechat"
            | "weixin"
            | "qq"
            | "steamwebhelper"
    )
}

fn machine_cpu_pct(single_core_pct: f32, logical_cpus: usize) -> f32 {
    (single_core_pct / logical_cpus.max(1) as f32).clamp(0.0, 100.0)
}

fn priority(raw: HANDLE) -> Result<u32, TunerError> {
    let p = unsafe { GetPriorityClass(raw) };
    if p == 0 {
        Err(system(std::io::Error::last_os_error()))
    } else {
        Ok(p)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct State {
    pid: u32,
    created: u64,
    original: u32,
    suppressed: bool,
}
impl State {
    fn priority(self) -> u32 {
        if self.suppressed {
            IDLE_PRIORITY_CLASS
        } else {
            self.original
        }
    }
    fn parse(data: &str) -> Result<Self, TunerError> {
        let state: Self = serde_json::from_str(data).map_err(system)?;
        if state.created == 0
            || !matches!(
                state.original,
                IDLE_PRIORITY_CLASS
                    | BELOW_NORMAL_PRIORITY_CLASS
                    | NORMAL_PRIORITY_CLASS
                    | ABOVE_NORMAL_PRIORITY_CLASS
                    | HIGH_PRIORITY_CLASS
                    | REALTIME_PRIORITY_CLASS
            )
        {
            return Err(system("进程回滚数据无效"));
        }
        Ok(state)
    }
}

fn apply_throttling(
    suppressed: bool,
    mut set: impl FnMut(&PROCESS_POWER_THROTTLING_STATE) -> bool,
) -> bool {
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let masks: &[u32] = if suppressed {
        &[
            speed | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            speed,
        ]
    } else {
        // Return both decisions to Windows.
        &[0]
    };
    masks.iter().any(|&mask| {
        set(&PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: mask,
            StateMask: mask,
        })
    })
}

fn apply(raw: HANDLE, state: State) -> Result<(), TunerError> {
    let before = priority(raw)?;
    if unsafe { SetPriorityClass(raw, state.priority()) } == 0 {
        return Err(system(std::io::Error::last_os_error()));
    }
    if !apply_throttling(state.suppressed, |policy| unsafe {
        SetProcessInformation(
            raw,
            ProcessPowerThrottling,
            std::ptr::from_ref(policy).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        ) != 0
    }) {
        let err = std::io::Error::last_os_error();
        if unsafe { SetPriorityClass(raw, before) } == 0 {
            return Err(system(format!(
                "EcoQoS 失败 ({err})，优先级还原也失败 ({})",
                std::io::Error::last_os_error()
            )));
        }
        return Err(system(format!("EcoQoS 失败，已还原优先级 ({err})")));
    }
    Ok(())
}

impl Processes {
    pub fn top(&self, rules: &Rules) -> (Vec<GovernableProcess>, Vec<u32>) {
        let (mut processes, suppressed) = self.all(rules);
        processes.truncate(40);
        for p in processes.iter_mut().filter(|p| !p.protected) {
            if open(p.pid, 0)
                .map(|h| critical(h.as_raw_handle()))
                .unwrap_or(true)
            {
                p.protected = true;
                p.protection_reason = Some("系统关键进程或无权查询".into());
            }
        }
        (processes, suppressed)
    }

    pub fn all(&self, rules: &Rules) -> (Vec<GovernableProcess>, Vec<u32>) {
        let mut sys = lock(&self.system);
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        let mut map = lock(&self.suppressed_map);
        let mut times = lock(&self.created);
        map.retain(
            |pid, _| match open(*pid, 0).and_then(|h| creation(h.as_raw_handle())) {
                Ok(time) => times.get(pid) == Some(&time),
                Err(TunerError::NotFound(_)) => false,
                Err(_) => true,
            },
        );
        times.retain(|pid, _| map.contains_key(pid));
        let mut pids = map.keys().copied().collect::<Vec<_>>();
        pids.sort_unstable();
        let logical_cpus = sys.cpus().len();
        let mut list = sys
            .processes()
            .values()
            .map(|p| {
                let pid = p.pid().as_u32();
                let name = p.name().to_string_lossy().into_owned();
                let reason = rules.reason(pid, &name);
                GovernableProcess {
                    pid,
                    name,
                    protected: reason.is_some(),
                    protection_reason: reason,
                    suppressed: map.contains_key(&pid),
                    memory_bytes: p.memory(),
                    cpu_usage_pct: machine_cpu_pct(p.cpu_usage(), logical_cpus),
                }
            })
            .collect::<Vec<_>>();
        list.sort_unstable_by_key(|p| (std::cmp::Reverse(p.memory_bytes), p.pid));
        (list, pids)
    }

    fn remember(&self, state: State) {
        let mut map = lock(&self.suppressed_map);
        let mut times = lock(&self.created);
        if state.suppressed {
            map.insert(state.pid, state.original);
            times.insert(state.pid, state.created);
        } else if times.get(&state.pid) == Some(&state.created) {
            map.remove(&state.pid);
            times.remove(&state.pid);
        }
    }

    pub fn set(
        &self,
        rules: &Rules,
        pid: u32,
        suppressed: bool,
        journal: &Journal,
        automatic: bool,
    ) -> Result<TunerActionResult, TunerError> {
        let (handle, name) = writable(rules, pid, PROCESS_SET_INFORMATION)?;
        if automatic && suppressed {
            let (front, app) = foreground();
            if front == 0
                || app.is_empty()
                || front == pid
                || normalized(&name) == app
                || !background_app(&name)
            {
                return Ok(journal.result("跳过前台或非候选应用", None));
            }
        }
        let raw = handle.as_raw_handle();
        let created = creation(raw)?;
        let saved = lock(&self.suppressed_map)
            .get(&pid)
            .copied()
            .filter(|_| lock(&self.created).get(&pid) == Some(&created));
        if saved.is_some() == suppressed {
            return Ok(journal.result("进程状态无需更改", None));
        }
        let current = priority(raw)?;
        if saved.is_some() && current != IDLE_PRIORITY_CLASS && saved != Some(current) {
            return Err(system("进程优先级已另行更改"));
        }
        let previous = State {
            pid,
            created,
            original: saved.unwrap_or(current),
            suppressed: !suppressed,
        };
        let next = State {
            suppressed,
            ..previous
        };
        let title = if suppressed {
            "启用 EcoQoS"
        } else {
            "解除 EcoQoS"
        };
        let id = journal.record(
            LedgerCategory::Process,
            title,
            &pid.to_string(),
            Some(serde_json::to_string(&previous).map_err(system)?),
            serde_json::to_string(&next).map_err(system)?,
        )?;
        if let Err(err) = apply(raw, next) {
            if let Some(id) = &id {
                if priority(raw).ok() == Some(previous.priority()) {
                    journal.store.mark_rolled_back(id)?;
                }
            }
            return Err(err);
        }
        self.remember(next);
        Ok(journal.result(&format!("{name} 已{title}"), id))
    }

    pub fn restore(
        &self,
        rules: &Rules,
        target: &str,
        previous: &str,
        applied: &str,
    ) -> Result<(), TunerError> {
        let state = State::parse(previous)?;
        let after = State::parse(applied)?;
        if state.pid.to_string() != target
            || after
                != (State {
                    suppressed: !state.suppressed,
                    ..state
                })
        {
            return Err(system("进程回滚目标不一致"));
        }
        let handle = match writable(rules, state.pid, PROCESS_SET_INFORMATION) {
            Ok((h, _)) => h,
            Err(TunerError::NotFound(_)) => {
                self.remember(State {
                    suppressed: false,
                    ..state
                });
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        let raw = handle.as_raw_handle();
        if creation(raw)? != state.created {
            return Err(system("PID 已复用，跳过回滚"));
        }
        let current = priority(raw)?;
        if current != state.priority() && current != after.priority() {
            return Err(system("进程优先级已另行更改"));
        }
        apply(raw, state)?;
        self.remember(state);
        Ok(())
    }

    pub fn candidates(&self, rules: &Rules) -> Vec<u32> {
        let (list, _) = self.all(rules);
        let (front, app) = foreground();
        let sys = lock(&self.system);
        let session = |pid| {
            sys.process(sysinfo::Pid::from_u32(pid))
                .and_then(|p| p.session_id())
        };
        let Some(own) = session(std::process::id()) else {
            return Vec::new();
        };
        candidates(&list, front, &app, sys.cpus().len(), |pid| {
            session(pid) == Some(own)
        })
    }
}

fn candidates(
    list: &[GovernableProcess],
    front: u32,
    app: &str,
    logical_cpus: usize,
    same_session: impl Fn(u32) -> bool,
) -> Vec<u32> {
    if front == 0 || app.is_empty() {
        return Vec::new();
    }
    // Keep the EcoQoS cutoff at 10% of one logical CPU on every machine.
    let cpu_threshold = machine_cpu_pct(10.0, logical_cpus);
    let occupied = list
        .iter()
        .filter(|p| p.suppressed && background_app(&p.name) && same_session(p.pid))
        .count();
    list.iter()
        .filter(|p| {
            p.pid != front
                && normalized(&p.name) != app
                && !p.protected
                && !p.suppressed
                && background_app(&p.name)
                && (p.memory_bytes >= 128 * 1024 * 1024 || p.cpu_usage_pct >= cpu_threshold)
                && same_session(p.pid)
        })
        .take(8usize.saturating_sub(occupied))
        .map(|p| p.pid)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_suppression_falls_back_and_clears_control() {
        let mut calls = vec![];
        for suppressed in [true, false] {
            assert!(apply_throttling(suppressed, |policy| {
                calls.push((policy.ControlMask, policy.StateMask));
                policy.ControlMask != 5
            }));
        }
        assert_eq!(calls, [(5, 5), (1, 1), (0, 0)]);
    }

    #[test]
    fn scenes_cap_background_apps_across_repeated_switches() {
        let mut list: Vec<_> = (1..=20)
            .map(|pid| GovernableProcess {
                pid,
                name: "Chrome.exe".into(),
                cpu_usage_pct: 0.0,
                memory_bytes: 256 * 1024 * 1024,
                protected: pid == 2,
                protection_reason: None,
                suppressed: pid == 3,
            })
            .collect();
        list[3].memory_bytes = 10;
        list[4].name = "unknown.exe".into();
        assert_eq!(
            candidates(&list, 1, "firefox", 8, |pid| pid != 6),
            (7..=13).collect::<Vec<_>>()
        );
        assert!(candidates(&list, 100, "chrome", 8, |_| true).is_empty());
        assert!(candidates(&list, 0, "", 8, |_| true).is_empty());
    }

    #[test]
    fn cpu_only_candidates_keep_the_same_cutoff_after_normalization() {
        assert_eq!(machine_cpu_pct(200.0, 8), 25.0);
        assert_eq!(machine_cpu_pct(900.0, 8), 100.0);
        for cpus in [0, 1, 8, 24] {
            let list = [9.99, 10.0, 100.0]
                .into_iter()
                .enumerate()
                .map(|(i, raw)| GovernableProcess {
                    pid: i as u32 + 10,
                    name: "chrome.exe".into(),
                    cpu_usage_pct: machine_cpu_pct(raw, cpus),
                    memory_bytes: 1,
                    protected: false,
                    protection_reason: None,
                    suppressed: false,
                })
                .collect::<Vec<_>>();
            assert_eq!(candidates(&list, 99, "firefox", cpus, |_| true), [11, 12]);
        }
    }
    #[test]
    fn shield_and_candidates() {
        let rules = Rules::load().unwrap();
        for name in ["ExplOrer.exe", "VGC", "jarvis-daemon.exe", "obs64.exe"] {
            assert!(matches!(
                check(&rules, 123, name),
                Err(TunerError::ProtectedProcess(_))
            ));
            assert!(!background_app(name));
        }
        assert!(background_app("Chrome.EXE"));
        assert!(!background_app("unknown.exe"));
    }
    #[test]
    fn rollback_checks_priority_and_identity() {
        let state = State {
            pid: 42,
            created: 123,
            original: NORMAL_PRIORITY_CLASS,
            suppressed: false,
        };
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(State::parse(&text).unwrap(), state);
        assert!(State::parse(&text.replace("32", "33")).is_err());
        assert!(Processes::default()
            .restore(&Rules::load().unwrap(), "42", &text, &text)
            .is_err());
    }
}
