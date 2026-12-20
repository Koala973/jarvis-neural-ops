use super::*;
use jarvis_protocol::{GovernableProcess, PowerPlanInfo, StartupItemEntry};
use std::{collections::HashMap, process::Command};
use sysinfo::{Pid, System};
pub(super) mod memory {
    use super::*;
    fn vm_stat_available() -> Option<u64> {
        let out = Command::new("/usr/bin/vm_stat").output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut page_size = 4096_u64;
        let mut reclaimable_pages = 0_u64;
        for line in text.lines() {
            if let Some(idx) = line.find("page size of ") {
                if let Some(num) = line[idx + 13..].split_whitespace().next() {
                    if let Ok(ps) = num.parse::<u64>() {
                        page_size = ps;
                    }
                }
                continue;
            }
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            if matches!(
                k.trim(),
                "Pages free" | "Pages inactive" | "Pages speculative" | "Pages purgeable"
            ) {
                if let Ok(pages) = v.trim().trim_end_matches('.').parse::<u64>() {
                    reclaimable_pages = reclaimable_pages.saturating_add(pages);
                }
            }
        }
        (reclaimable_pages > 0).then(|| reclaimable_pages.saturating_mul(page_size))
    }
    pub(crate) fn sample() -> Result<(u64, u64), TunerError> {
        let mut s = System::new();
        s.refresh_memory();
        let total = s.total_memory();
        let mut avail = s.available_memory();
        if avail == 0 {
            avail = vm_stat_available()
                .unwrap_or_else(|| s.free_memory().max(total.saturating_sub(s.used_memory())));
        }
        Ok((avail.min(total), total))
    }
    pub(crate) fn purge(
        _: &Processes,
        _: &Rules,
        _: bool,
        _: &Journal,
    ) -> Result<MemoryPurgeResult, TunerError> {
        let free = sample()?.0;
        Ok(MemoryPurgeResult {
            before_available_bytes: free,
            after_available_bytes: free,
            reclaimed_bytes: 0,
            trimmed_processes: 0,
            standby_purged: false,
            note: "macOS 自动管理内存，未强制清理".into(),
            ledger_entry_id: None,
        })
    }
}
pub(super) mod power {
    use super::*;
    pub(crate) fn list() -> Result<Vec<PowerPlanInfo>, TunerError> {
        let output = Command::new("/usr/bin/pmset")
            .arg("-g")
            .output()
            .map_err(system)?;
        let name = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| {
                matches!(
                    l.split_whitespace().next(),
                    Some("lowpowermode" | "sleep" | "displaysleep" | "powermode")
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        Ok(vec![PowerPlanInfo {
            guid: "macos-current".into(),
            name: if name.is_empty() {
                "macOS 自动管理".into()
            } else {
                name
            },
            active: true,
        }])
    }
    pub(crate) fn set(id: &str, j: &Journal) -> Result<TunerActionResult, TunerError> {
        if id != "macos-current" {
            return Err(TunerError::NotFound(id.into()));
        }
        Ok(j.result("系统电源策略保持不变", None))
    }
    pub(crate) fn scene(_: ScenePresetId, j: &Journal) -> Result<TunerActionResult, TunerError> {
        set("macos-current", j)
    }
    pub(crate) fn restore(_: &str, _: &str) -> Result<(), TunerError> {
        Err(system("不支持 Windows 电源计划"))
    }
}
pub(super) mod startup {
    use super::*;
    pub(crate) fn list() -> Vec<StartupItemEntry> {
        let Some(home) = std::env::home_dir() else {
            return vec![];
        };
        let mut items = vec![];
        for e in std::fs::read_dir(home.join("Library/LaunchAgents"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = e.path();
            if path.extension().is_none_or(|s| s != "plist")
                || !e.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let enabled = Command::new("/bin/launchctl")
                .args(["list", &name])
                .output()
                .is_ok_and(|o| o.status.success());
            items.push(StartupItemEntry {
                id: name.clone(),
                name,
                command: String::new(),
                location: path.display().to_string(),
                enabled,
                requires_admin: false,
            });
        }
        items
    }
    pub(crate) fn set(_: &str, _: bool, _: &Journal) -> Result<TunerActionResult, TunerError> {
        Err(system("请在系统设置的登录项中管理 LaunchAgents"))
    }
    pub(crate) fn restore(_: &str, _: &str, _: &str) -> Result<(), TunerError> {
        Err(system("不支持 Windows 启动项"))
    }
}
pub(super) mod process_gov {
    use super::*;
    #[derive(Default)]
    pub(crate) struct Processes(Mutex<HashMap<u32, (u64, i32)>>);
    fn reason(p: &sysinfo::Process, r: &Rules) -> Option<String> {
        let n = p.name().to_string_lossy();
        r.reason(p.pid().as_u32(), &n)
            .or_else(|| {
                let exe = p.exe()?;
                if !exe.starts_with("/Applications")
                    || [
                        "jarvis",
                        "cindy",
                        "terminal",
                        "antigravity",
                        "launchd",
                        "finder",
                    ]
                    .iter()
                    .any(|s| n.to_lowercase().contains(s))
                {
                    Some("系统或宿主进程".into())
                } else {
                    None
                }
            })
            .or_else(|| p.exe().is_none().then(|| "未知进程".into()))
    }
    fn inspect(pid: u32, r: &Rules) -> Result<(u64, i32), TunerError> {
        if pid <= 4 || pid == std::process::id() {
            return Err(TunerError::ProtectedProcess(pid.to_string()));
        }
        let mut sys = System::new();
        let id = Pid::from_u32(pid);
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[id]), true);
        let p = sys
            .process(id)
            .ok_or_else(|| TunerError::NotFound(pid.to_string()))?;
        if let Some(s) = reason(p, r) {
            return Err(TunerError::ProtectedProcess(s));
        }
        let uid = Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .map_err(system)?;
        let o = Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "uid=,nice="])
            .output()
            .map_err(system)?;
        let text = String::from_utf8_lossy(&o.stdout);
        if !uid.status.success() || !o.status.success() {
            return Err(system("无法核验用户身份"));
        }
        let mut cols = text.split_whitespace();
        let uid = String::from_utf8_lossy(&uid.stdout);
        let owner = if uid.trim() == "0" {
            std::env::var("SUDO_UID")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|id| *id != 0)
                .map(|id| id.to_string())
                .ok_or_else(|| TunerError::ProtectedProcess("无法确认登录用户".into()))?
        } else {
            uid.trim().to_string()
        };
        if cols.next() != Some(owner.as_str()) {
            return Err(TunerError::ProtectedProcess("非当前用户".into()));
        }
        Ok((
            p.start_time(),
            cols.next()
                .ok_or_else(|| system("nice 不可用"))?
                .parse()
                .map_err(system)?,
        ))
    }
    fn change(pid: u32, value: i32) -> Result<(), TunerError> {
        let o = Command::new("/usr/bin/renice")
            .args([&value.to_string(), "-p", &pid.to_string()])
            .output()
            .map_err(system)?;
        if !o.status.success() {
            return Err(TunerError::RequiresAdmin("renice 权限不足".into()));
        }
        Ok(())
    }
    impl Processes {
        pub(crate) fn all(&self, r: &Rules) -> (Vec<GovernableProcess>, Vec<u32>) {
            let mut sys = System::new_all();
            std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let mut saved = lock(&self.0);
            saved.retain(|pid, (start, _)| {
                sys.process(Pid::from_u32(*pid))
                    .is_some_and(|p| p.start_time() == *start)
            });
            let mut rows: Vec<_> = sys
                .processes()
                .values()
                .map(|p| {
                    let pid = p.pid().as_u32();
                    let protection_reason = reason(p, r);
                    GovernableProcess {
                        pid,
                        name: p.name().to_string_lossy().into_owned(),
                        memory_bytes: p.memory(),
                        cpu_usage_pct: p.cpu_usage() / sys.cpus().len().max(1) as f32,
                        protected: protection_reason.is_some(),
                        protection_reason,
                        suppressed: saved.contains_key(&pid),
                    }
                })
                .collect();
            rows.sort_by_key(|p| std::cmp::Reverse(p.memory_bytes));
            (rows, saved.keys().copied().collect())
        }
        pub(crate) fn top(&self, r: &Rules) -> (Vec<GovernableProcess>, Vec<u32>) {
            let (mut rows, ids) = self.all(r);
            rows.truncate(40);
            (rows, ids)
        }
        pub(crate) fn candidates(&self, r: &Rules) -> Vec<u32> {
            // Only background helpers, never foreground applications or the host.
            if !Command::new("/usr/bin/id")
                .arg("-u")
                .output()
                .is_ok_and(|o| o.status.success() && o.stdout == b"0\n")
            {
                return vec![];
            }
            self.all(r)
                .0
                .into_iter()
                .filter(|p| {
                    !p.protected
                        && !p.suppressed
                        && p.name.ends_with(" Helper")
                        && p.cpu_usage_pct > 3.
                })
                .map(|p| p.pid)
                .take(4)
                .collect()
        }
        pub(crate) fn set(
            &self,
            r: &Rules,
            pid: u32,
            suppress: bool,
            j: &Journal,
            _: bool,
        ) -> Result<TunerActionResult, TunerError> {
            let (start, current) = inspect(pid, r)?;
            let mut saved = lock(&self.0);
            let next = if suppress {
                // macOS may refuse to lower nice back to its original value for a
                // non-root process. Never auto-apply a potentially permanent change.
                if !Command::new("/usr/bin/id")
                    .arg("-u")
                    .output()
                    .is_ok_and(|o| o.status.success() && o.stdout == b"0\n")
                {
                    return Err(TunerError::RequiresAdmin(
                        "恢复 nice 值需要管理员权限，未修改进程".into(),
                    ));
                }
                if current >= 10 {
                    return Ok(j.result("优先级已降低", None));
                }
                10
            } else {
                let Some(&(s, old)) = saved.get(&pid) else {
                    return Ok(j.result("未调整此进程", None));
                };
                if s != start || current != 10 {
                    return Err(system("进程或优先级已变化"));
                }
                old
            };
            let target = format!("{pid}:{start}");
            if inspect(pid, r)? != (start, current) {
                return Err(system("进程已变化"));
            }
            change(pid, next)?;
            let id = match j.record(
                LedgerCategory::Process,
                "进程优先级",
                &target,
                Some(current.to_string()),
                next.to_string(),
            ) {
                Ok(id) => id,
                Err(e) => return compensate(e, change(pid, current)),
            };
            if suppress {
                saved.insert(pid, (start, current));
            } else {
                saved.remove(&pid);
            }
            Ok(j.result("已调整进程优先级", id))
        }
        pub(crate) fn restore(
            &self,
            r: &Rules,
            target: &str,
            before: &str,
            after: &str,
        ) -> Result<(), TunerError> {
            let (pid, start) = target
                .split_once(':')
                .ok_or_else(|| system("进程标识无效"))?;
            let pid = pid.parse().map_err(system)?;
            let (s, n) = match inspect(pid, r) {
                Err(TunerError::NotFound(_)) => return Ok(()),
                v => v?,
            };
            if s.to_string() != start || n.to_string() == before {
                return Ok(());
            }
            if n.to_string() != after {
                return Err(system("优先级已变化"));
            }
            let old = before.parse().map_err(system)?;
            change(pid, old)?;
            if old == 10 {
                lock(&self.0).insert(pid, (s, n));
            } else {
                lock(&self.0).remove(&pid);
            }
            Ok(())
        }
    }
}

// Scene leases are process-local. -w also releases the assertion on an abrupt daemon exit.
pub(super) struct Awake(std::process::Child);
impl Awake {
    pub(super) fn for_scene(preset: ScenePresetId) -> Result<Option<Self>, TunerError> {
        if !matches!(preset, ScenePresetId::Performance | ScenePresetId::Focus) {
            return Ok(None);
        }
        let mut process = Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .spawn()
            .map_err(system)?;
        if process.try_wait().map_err(system)?.is_some() {
            return Err(system("无法申请防休眠会话"));
        }
        Ok(Some(Self(process)))
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
