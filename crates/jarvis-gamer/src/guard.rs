use crate::{
    process::{self, Pinned},
    rules::{key, Rules},
    store::{validate, Config},
    success, GamerError, State,
};
use jarvis_hw_sched::{ProcessBoostLease, SessionRuntimeLease};
use jarvis_ledger::LedgerStore;
use jarvis_protocol::{
    ActiveGameSession, GameActionResult, GameGuardMode, GameProfile, GovernableProcess,
    PowerPlanInfo, TunerActionResult,
};
use jarvis_tuner::{TunerEngine, TunerError};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub(super) struct Session {
    pub view: ActiveGameSession,
    created: u64,
    exe_path: String,
    missing_since: Option<Instant>,
    pub(super) restoring: bool,
    lease: Option<ProcessBoostLease>,
    runtime: SessionRuntimeLease,
    install_dir: PathBuf,
    background_active: bool,
    // Individual tuner calls return standalone ledger entries. Own only changes
    // that returned an ID, never another scene's pre-existing suppression.
    tuner_ids: Vec<String>,
    suppressed_names: Vec<String>,
}

fn performance(plans: &[PowerPlanInfo]) -> Option<&PowerPlanInfo> {
    for (guid, zh, en) in [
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
    ] {
        if let Some(plan) = plans.iter().find(|p| {
            p.guid.eq_ignore_ascii_case(guid)
                || p.name.contains(zh)
                || p.name.to_lowercase().contains(en)
        }) {
            return (!plan.active).then_some(plan);
        }
    }
    None
}

fn candidates<'a, T>(
    processes: &'a [GovernableProcess],
    config: &Config,
    rules: &Rules,
    game: u32,
    foreground: u32,
    eligible: impl Fn(&GovernableProcess) -> Option<T>,
) -> Vec<(&'a GovernableProcess, T)> {
    let mut list = processes
        .iter()
        .filter(|p| {
            p.pid > 4
                && p.pid != game
                && p.pid != foreground
                && p.pid != std::process::id()
                && !p.protected
                && !p.suppressed
                && p.memory_bytes >= 128 * 1024 * 1024
                && !rules.protects(&p.name)
                && !config
                    .library
                    .iter()
                    .any(|g| key(&g.exe_name) == key(&p.name))
        })
        .collect::<Vec<_>>();
    list.sort_unstable_by_key(|p| (std::cmp::Reverse(p.memory_bytes), p.pid));
    let limit = match config.mode {
        GameGuardMode::Smart => 8,
        GameGuardMode::Competitive => 16,
    };
    list.into_iter()
        .filter_map(|p| eligible(p).map(|pin| (p, pin)))
        .take(limit)
        .collect()
}

fn in_install_dir(dir: &Path, image: &Path) -> bool {
    !dir.as_os_str().is_empty()
        && Path::new(&image.to_string_lossy().to_lowercase())
            .starts_with(dir.to_string_lossy().to_lowercase())
}

fn related(
    game: u32,
    parent: Option<u32>,
    dir: &Path,
    pid: u32,
    child_of: Option<u32>,
    image: &Path,
) -> bool {
    pid == game || parent == Some(pid) || child_of == Some(game) || in_install_dir(dir, image)
}

fn undo_tuner(id: &str, tuner: &TunerEngine, ledger: &LedgerStore) -> Result<(), String> {
    let outcome = ledger
        .rollback_entry(id, |e| {
            tuner.rollback_entry(e).map_err(|err| err.to_string())
        })
        .map_err(|e| e.to_string())?;
    if outcome.errors.is_empty() {
        Ok(())
    } else {
        Err(outcome.errors.join("，"))
    }
}

#[cfg(windows)]
fn foreground() -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    }
    pid
}

impl Session {
    // Unknown foreground (e.g. during Alt-Tab) is not a transition.
    fn sync_background(
        &mut self,
        enabled: bool,
        mode: GameGuardMode,
        front: u32,
        image: Option<&Path>,
        apply: impl FnOnce(&mut Self, &mut Vec<String>),
        mut undo: impl FnMut(&str) -> Result<(), String>,
    ) -> Option<String> {
        if enabled && front == 0 {
            return None;
        }
        let desired = enabled
            && (mode == GameGuardMode::Competitive
                || front == self.view.pid
                || image.is_some_and(|path| in_install_dir(&self.install_dir, path)));
        if desired == self.background_active && (desired || self.view.suppressed_pids.is_empty()) {
            return None;
        }
        let mut errors = vec![];
        if desired {
            apply(self, &mut errors);
            self.background_active = true;
        } else {
            // Only background records are appended after the power-plan entry.
            let offset = self.tuner_ids.len() - self.view.suppressed_pids.len();
            for i in (0..self.view.suppressed_pids.len()).rev() {
                match undo(&self.tuner_ids[offset + i]) {
                    Ok(()) => {
                        self.tuner_ids.remove(offset + i);
                        self.view.suppressed_pids.remove(i);
                        self.suppressed_names.remove(i);
                    }
                    Err(e) => errors.push(e),
                }
            }
            // Keep failed entries owned and retry while the game is out of focus.
            self.background_active = false;
        }
        self.view.suppressed_count = self.view.suppressed_pids.len();
        Some(if !errors.is_empty() {
            format!("后台调度未完成（{}）", errors.join("，"))
        } else if desired {
            format!("已恢复后台压制 · {} 个进程", self.view.suppressed_count)
        } else {
            "已释放后台压制".to_owned()
        })
    }

    fn govern(
        &mut self,
        enabled: bool,
        config: &Config,
        rules: &Rules,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Option<String> {
        if !enabled && !self.background_active && self.view.suppressed_pids.is_empty() {
            return None;
        }
        let front = foreground();
        let pin =
            (enabled && config.mode == GameGuardMode::Smart && front != self.view.pid && front > 4)
                .then(|| Pinned::open(front).ok().flatten())
                .flatten();
        self.sync_background(
            enabled,
            config.mode,
            front,
            pin.as_ref().map(|p| p.path.as_path()),
            |session, warnings| {
                let mut system = System::new();
                system.refresh_processes_specifics(
                    ProcessesToUpdate::All,
                    true,
                    ProcessRefreshKind::nothing(),
                );
                let pid = session.view.pid;
                let Some(game) = system.process(Pid::from_u32(pid)) else {
                    return;
                };
                let Some(desktop) = game.session_id() else {
                    return;
                };
                let parent = game.parent().map(|p| p.as_u32());
                let snapshot = tuner.snapshot();
                // Pin and exclude relatives before the limit so helpers don't occupy slots.
                let eligible = |bg: &GovernableProcess| {
                    let proc = system.process(Pid::from_u32(bg.pid))?;
                    if proc.session_id() != Some(desktop) {
                        return None;
                    }
                    let check = Pinned::open(bg.pid).ok().flatten()?;
                    if key(&check.name) != key(&bg.name)
                        || rules.protects(&check.name)
                        || related(
                            pid,
                            parent,
                            &session.install_dir,
                            bg.pid,
                            proc.parent().map(|p| p.as_u32()),
                            &check.path,
                        )
                    {
                        return None;
                    }
                    Some(check)
                };
                for (bg, _pin) in
                    candidates(&snapshot.processes, config, rules, pid, front, eligible)
                {
                    let current = foreground();
                    if current == 0
                        || current == bg.pid
                        || (config.mode == GameGuardMode::Smart && current != front)
                    {
                        continue;
                    }
                    if session.track(tuner.set_process_suppressed(bg.pid, true, ledger), warnings) {
                        session.view.suppressed_pids.push(bg.pid);
                        session.suppressed_names.push(bg.name.clone());
                    }
                }
            },
            |id| undo_tuner(id, tuner, ledger),
        )
    }

    fn expired(&mut self, present: bool, now: Instant, grace: u64) -> bool {
        if self.restoring {
            return true;
        }
        if present {
            self.missing_since = None;
            return false;
        }
        now.duration_since(*self.missing_since.get_or_insert(now)) >= Duration::from_secs(grace)
    }

    fn track(
        &mut self,
        result: Result<TunerActionResult, TunerError>,
        warnings: &mut Vec<String>,
    ) -> bool {
        match result {
            Ok(action) if !action.ok => warnings.push(action.message),
            Ok(action) => {
                if let Some(id) = action.ledger_entry_id {
                    self.tuner_ids.push(id);
                    return true;
                }
            }
            Err(e) => warnings.push(e.to_string()),
        }
        false
    }
}

impl State {
    pub(super) fn poll(
        &mut self,
        rules: &Rules,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
        boost: impl Fn(
            &Pinned,
            &GameProfile,
            &str,
            &LedgerStore,
        ) -> Result<Option<(String, ProcessBoostLease)>, GamerError>,
    ) -> Result<GameActionResult, GamerError> {
        if let Some(session) = &mut self.active {
            if session.restoring
                || rules.protects(&session.view.exe_name)
                || session
                    .suppressed_names
                    .iter()
                    .any(|name| rules.protects(name))
                || !self.config.library.iter().any(|g| {
                    g.enabled
                        && g.id == session.view.game_id
                        && g.exe_path == session.exe_path
                        && key(&g.exe_name) == key(&session.view.exe_name)
                })
            {
                return self.restore(tuner, ledger);
            }
            let pin = Pinned::open(session.view.pid)
                .ok()
                .flatten()
                .filter(|p| p.created == session.created);
            if pin.is_some() {
                let enabled = self
                    .config
                    .library
                    .iter()
                    .any(|g| g.id == session.view.game_id && g.suppress_background);
                if let Some(message) = session.govern(enabled, &self.config, rules, tuner, ledger) {
                    self.last_event = Some(message);
                }
            }
            return self.tick(pin.is_some(), Instant::now(), tuner, ledger);
        }
        if let Some((pid, created)) = self.dismissed_process {
            if Pinned::open(pid).is_ok_and(|pin| pin.is_none_or(|p| p.created != created)) {
                self.dismissed_process = None;
                self.last_event = Some("上局游戏已退出，等待游戏启动".into());
            }
        }
        self.failed_processes
            .retain(|_, time| time.elapsed() < Duration::from_secs(30));
        if !self.config.library.iter().any(|g| g.enabled) {
            return Ok(success("等待游戏启动"));
        }
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let mut by_name = HashMap::new();
        for p in system.processes().values() {
            by_name
                .entry(key(&p.name().to_string_lossy()))
                .or_insert_with(Vec::new)
                .push(p);
        }
        for profile in &self.config.library {
            let exe = key(&profile.exe_name);
            let Some(processes) = by_name.get(&exe) else {
                continue;
            };
            if !profile.enabled || validate(profile, rules).is_err() {
                continue;
            }
            for p in processes {
                let pin = match Pinned::open(p.pid().as_u32()) {
                    Ok(Some(pin)) => pin,
                    Ok(None) => continue,
                    Err(_) => {
                        self.last_event = Some(format!(
                            "无法核验《{}》进程路径或权限，已跳过调度。请检查系统或反作弊保护。",
                            profile.name
                        ));
                        continue;
                    }
                };
                let instance = (pin.pid, pin.created);
                if self.dismissed_process == Some(instance)
                    || self.failed_processes.contains_key(&instance)
                    || key(&pin.name) != exe
                    || rules.protects(&pin.name)
                {
                    continue;
                }
                match pin.matches_path(&profile.exe_path) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => {
                        self.last_event = Some(format!(
                            "无法核验《{}》完整路径，已跳过调度。请检查安装位置和访问权限。",
                            profile.name
                        ));
                        continue;
                    }
                }
                let cp = ledger.create_checkpoint(format!("游戏会话 · {}", profile.name))?;
                let mut session = Session::new(
                    profile,
                    pin.pid,
                    pin.created,
                    cp.id.clone(),
                    cp.created_at_ms,
                );
                let mut warnings = vec![];
                let mut result = success(format!("已进入游戏 · {}", profile.name));
                result.checkpoint_id = Some(cp.id.clone());
                match boost(&pin, profile, &cp.id, ledger) {
                    Ok(Some((id, lease))) if lease.changed() => {
                        result.ledger_entry_id = Some(id);
                        session.view.applied_mask = lease.applied_affinity;
                        session.lease = Some(lease);
                    }
                    Ok(_) => {}
                    Err(e) => warnings.push(e.to_string()),
                }
                session.install_dir = pin.path.parent().unwrap_or(Path::new("")).to_owned();
                if profile.power_plan_boost {
                    if let Some(plan) = performance(&tuner.snapshot().power_plans) {
                        session.view.power_boosted =
                            session.track(tuner.set_power_plan(&plan.guid, ledger), &mut warnings);
                    }
                }
                if let Some(message) = session.govern(
                    profile.suppress_background,
                    &self.config,
                    rules,
                    tuner,
                    ledger,
                ) {
                    result.message.push_str(&format!(" · {message}"));
                }
                #[cfg(not(windows))]
                {
                    session.runtime = SessionRuntimeLease::acquire(true, true);
                }
                if session.lease.is_none()
                    && session.tuner_ids.is_empty()
                    && !session.runtime.display_awake_active()
                {
                    self.failed_processes.insert(instance, Instant::now());
                    let reason = if warnings.is_empty() {
                        "当前设置无需更改或没有可调度的后台进程，请检查游戏策略".to_owned()
                    } else {
                        format!(
                            "可能权限不足或受系统、反作弊保护，可尝试以管理员身份重启（{}）",
                            warnings.join("，")
                        )
                    };
                    result.ok = false;
                    result.message = format!("检测到《{}》，未应用调度。{}", profile.name, reason);
                    // Close the unused checkpoint, retry any outstanding compensation.
                    if let Err(message) = session.rollback(tuner, ledger) {
                        result.message.push_str(&format!("。{message}"));
                        self.active = Some(session);
                    }
                    self.last_event = Some(result.message.clone());
                    return Ok(result);
                }
                #[cfg(windows)]
                {
                    session.runtime = SessionRuntimeLease::acquire(true, true);
                }
                #[cfg(windows)]
                if session.runtime.timer_actual_100ns().is_some() {
                    result.message.push_str(" · 高精度计时器");
                } else {
                    warnings.push("高精度计时器".into());
                }
                if session.runtime.display_awake_active() {
                    result.message.push_str(" · 防熄屏");
                } else {
                    warnings.push("防熄屏".into());
                }
                if !warnings.is_empty() {
                    result
                        .message
                        .push_str(&format!("，部分调度未生效（{}）", warnings.join("，")));
                }
                self.active = Some(session);
                self.last_event = Some(result.message.clone());
                return Ok(result);
            }
        }
        Ok(success("等待游戏启动"))
    }

    fn tick(
        &mut self,
        present: bool,
        now: Instant,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        if self
            .active
            .as_mut()
            .is_some_and(|s| s.expired(present, now, self.config.exit_grace_secs))
        {
            return self.restore(tuner, ledger);
        }
        Ok(success(if present {
            "游戏守护中"
        } else {
            "等待游戏重新启动"
        }))
    }

    pub(super) fn dismiss(
        &mut self,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        if let Some(session) = &self.active {
            self.dismissed_process = Some((session.view.pid, session.created));
        }
        self.restore(tuner, ledger)
    }

    pub(super) fn restore(
        &mut self,
        tuner: &TunerEngine,
        ledger: &LedgerStore,
    ) -> Result<GameActionResult, GamerError> {
        let Some(session) = &mut self.active else {
            return Ok(success("当前没有游戏会话"));
        };
        let cp = session.view.checkpoint_id.clone();
        if let Err(message) = session.rollback(tuner, ledger) {
            self.last_event = Some(message.clone());
            return Ok(GameActionResult {
                ok: false,
                checkpoint_id: cp,
                ..success(message)
            });
        }
        let mut message = format!("已还原游戏会话 · {}", session.view.game_name);
        if self.dismissed_process == Some((session.view.pid, session.created)) {
            message.push_str("，已手动暂停本局调度");
        }
        self.last_event = Some(message.clone());
        self.active = None;
        Ok(GameActionResult {
            checkpoint_id: cp,
            ..success(message)
        })
    }
}

impl Session {
    fn rollback(&mut self, tuner: &TunerEngine, ledger: &LedgerStore) -> Result<(), String> {
        self.restoring = true;
        self.runtime.release();
        let mut errors = vec![];
        for id in self.tuner_ids.iter().rev() {
            if let Err(e) = undo_tuner(id, tuner, ledger) {
                errors.push(e);
            }
        }
        let cp = self.view.checkpoint_id.clone();
        if let Some(id) = &cp {
            match ledger.rollback_checkpoint(id, |e| {
                process::rollback(e, self.lease.as_ref()).map_err(|err| err.to_string())
            }) {
                Ok(outcome) => errors.extend(outcome.errors),
                Err(e) => errors.push(e.to_string()),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "游戏会话还原未完成，等待重试（{}）",
                errors.join("，")
            ))
        }
    }

    fn new(
        profile: &GameProfile,
        pid: u32,
        created: u64,
        checkpoint: String,
        started_at_ms: u64,
    ) -> Self {
        Self {
            view: ActiveGameSession {
                game_id: profile.id.clone(),
                game_name: profile.name.clone(),
                exe_name: profile.exe_name.clone(),
                pid,
                started_at_ms,
                applied_mask: 0,
                applied_cpu_policy: profile.cpu_policy,
                suppressed_count: 0,
                suppressed_pids: vec![],
                checkpoint_id: Some(checkpoint),
                power_boosted: false,
            },
            created,
            exe_path: profile.exe_path.clone(),
            missing_since: None,
            restoring: false,
            lease: None,
            runtime: SessionRuntimeLease::default(),
            install_dir: PathBuf::new(),
            background_active: false,
            tuner_ids: vec![],
            suppressed_names: vec![],
        }
    }
}

#[cfg(not(windows))]
fn foreground() -> u32 {
    std::process::Command::new("/usr/bin/osascript").args(["-e",r#"tell application "System Events" to get unix id of first application process whose frontmost is true"#]).output().ok().and_then(|o|String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or_default()
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    use crate::{
        tests::{profile, Temp},
        GameOrchestrator,
    };
    use jarvis_ledger::NewLedgerRecord;
    use jarvis_protocol::{LedgerCategory, LedgerStatus};

    fn with_game(
        test: impl FnOnce(&GameOrchestrator, &LedgerStore, &TunerEngine, &Rules, GameProfile, u32),
    ) {
        use std::process::{Command, Stdio};
        if std::env::var_os("JARVIS_GAME_TEST_CHILD").is_some() {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            return;
        }
        // Use a disposable child of this test executable that waits on stdin.
        let tmp = Temp::new();
        let name = format!("JarvisGameTest{}.exe", std::process::id());
        let exe = tmp.0.join(&name);
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut child = Command::new(&exe)
            .env("JARVIS_GAME_TEST_CHILD", "1")
            .arg("manual_restore_excludes_only_this_instance_and_guard_restart_resets_it")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let games = GameOrchestrator::open(&tmp.0).unwrap();
        let ledger = LedgerStore::open(&tmp.0).unwrap();
        let tuner = TunerEngine::new_default().unwrap();
        let mut game = profile(&name);
        game.exe_path = exe.to_string_lossy().into_owned();
        games.upsert_profile(game.clone()).unwrap();
        games
            .set_guard(true, GameGuardMode::Smart, 0, &tuner, &ledger)
            .unwrap();
        let rules = Rules::load(&tmp.0, &[]);
        test(&games, &ledger, &tuner, &rules, game, child.id());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn rejects_other_absolute_path_with_identical_basename() {
        with_game(|games, ledger, tuner, rules, mut game, pid| {
            let name = game.exe_name.clone();
            let other = games.data_dir().join("other");
            std::fs::create_dir(&other).unwrap();
            let other = other.join(&name);
            std::fs::write(&other, []).unwrap();
            game.exe_path = other.to_string_lossy().into_owned();
            games.upsert_profile(game.clone()).unwrap();
            games
                .lock()
                .poll(rules, tuner, ledger, |_, _, _, _| {
                    panic!("same name, wrong path")
                })
                .unwrap();
            assert!(ledger.snapshot().checkpoints.is_empty());
            game.exe_path = games
                .data_dir()
                .join(name.to_uppercase())
                .to_string_lossy()
                .into_owned();
            games.upsert_profile(game).unwrap();
            games
                .lock()
                .poll(rules, tuner, ledger, |pin, _, _, _| {
                    assert_eq!(pin.pid, pid);
                    Ok(None)
                })
                .unwrap();
            assert_eq!(ledger.snapshot().checkpoints.len(), 1);
        });
    }

    #[test]
    fn failed_or_unchanged_boost_never_goes_live_or_spams_checkpoints() {
        with_game(|games, ledger, tuner, rules, game, _| {
            let failure = games
                .lock()
                .poll(rules, tuner, ledger, |_, _, _, _| {
                    Err(GamerError::Invalid("拒绝访问".into()))
                })
                .unwrap();
            assert!(!failure.ok && failure.message.contains("权限"));
            assert!(!games.has_active_session());
            assert!(ledger.snapshot().checkpoints[0].rolled_back);
            games
                .lock()
                .poll(rules, tuner, ledger, |_, _, _, _| panic!("retry too soon"))
                .unwrap();
            assert_eq!(ledger.snapshot().checkpoints.len(), 1);
            games.upsert_profile(game.clone()).unwrap();
            let noop = games
                .lock()
                .poll(rules, tuner, ledger, |_, _, _, _| Ok(None))
                .unwrap();
            assert!(!noop.ok && !games.has_active_session());
        });
    }

    #[test]
    fn manual_restore_excludes_only_this_instance_and_guard_restart_resets_it() {
        with_game(|games, ledger, tuner, rules, game, pid| {
            let enter = || {
                games
                    .lock()
                    .poll(rules, tuner, ledger, |pin, _, _, _| {
                        assert_eq!(pin.pid, pid);
                        Ok(Some((
                            "mock".into(),
                            ProcessBoostLease {
                                pid: pin.pid,
                                previous_affinity: 3,
                                applied_affinity: 1,
                                previous_priority: 32,
                                priority_changed: false,
                                previous_qos: None,
                            },
                        )))
                    })
                    .unwrap()
                    .checkpoint_id
                    .unwrap()
            };
            let first = enter();
            {
                let state = games.lock();
                assert!(state
                    .last_event
                    .as_ref()
                    .unwrap()
                    .contains("高精度计时器 · 防熄屏"));
                assert!(state
                    .active
                    .as_ref()
                    .unwrap()
                    .runtime
                    .display_awake_active());
            }
            games.poll_once(tuner, ledger).unwrap();
            assert!(games.has_active_session());
            assert_eq!(ledger.snapshot().checkpoints.len(), 1);
            let dismissed = games.restore_active_session(tuner, ledger).unwrap();
            assert!(dismissed.ok && dismissed.message.contains("已手动暂停本局调度"));
            assert!(ledger.get_checkpoint(&first).unwrap().rolled_back);
            for _ in 0..2 {
                games
                    .lock()
                    .poll(rules, tuner, ledger, |_, _, _, _| {
                        panic!("manual restore must suppress this instance")
                    })
                    .unwrap();
            }
            assert!(!games.has_active_session());
            assert_eq!(ledger.snapshot().checkpoints.len(), 1);
            assert!(games
                .lock()
                .last_event
                .as_ref()
                .unwrap()
                .contains("手动暂停"));
            // Simulate the same PID with a different creation timestamp.
            games.lock().dismissed_process.as_mut().unwrap().1 -= 1;
            enter();
            assert!(games.lock().dismissed_process.is_none());
            games.restore_active_session(tuner, ledger).unwrap();
            for enabled in [false, true] {
                games
                    .set_guard(enabled, GameGuardMode::Smart, 0, tuner, ledger)
                    .unwrap();
            }
            let cp = enter();
            games.add_whitelist(&game.exe_name).unwrap();
            games.poll_once(tuner, ledger).unwrap();
            assert!(!games.has_active_session());
            assert!(ledger.get_checkpoint(&cp).unwrap().rolled_back);
        });
    }

    #[test]
    fn ledger_only_restore_keeps_external_priority_after_affinity_only_boost() {
        use windows_sys::Win32::System::Threading::*;
        with_game(|games, ledger, tuner, _, mut game, pid| {
            let pin = Pinned::open(pid).unwrap().unwrap();
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION,
                    0,
                    pid,
                )
            };
            assert!(!raw.is_null());
            use std::os::windows::io::{FromRawHandle, OwnedHandle};
            let _owned = unsafe { OwnedHandle::from_raw_handle(raw) };
            let read = || {
                let (mut current, mut system) = (0, 0);
                assert_ne!(
                    unsafe { GetProcessAffinityMask(raw, &mut current, &mut system) },
                    0
                );
                (current, unsafe { GetPriorityClass(raw) })
            };
            let (initial, _) = read();
            if initial.count_ones() < 2 {
                return;
            }
            let cp = ledger.create_checkpoint("recovery").unwrap();
            game.cpu_policy = jarvis_protocol::CpuAffinityPolicy::CustomMask;
            let first = initial.isolate_lowest_one();
            game.custom_core_mask = Some(first as u64);
            let (id, _) = pin.boost(&game, &cp.id, ledger).unwrap().unwrap();
            assert_eq!(read().0, first);
            assert_ne!(
                unsafe { SetPriorityClass(raw, BELOW_NORMAL_PRIORITY_CLASS) },
                0
            );
            let outcome = ledger
                .rollback_entry(&id, |entry| {
                    games
                        .rollback_entry(entry, tuner)
                        .map_err(|e| e.to_string())
                })
                .unwrap();
            assert!(outcome.errors.is_empty());
            assert_eq!(read(), (initial, BELOW_NORMAL_PRIORITY_CLASS));
        });
    }

    #[test]
    fn failed_restore_is_retryable() {
        let tmp = Temp::new();
        let games = GameOrchestrator::open(&tmp.0).unwrap();
        let ledger = LedgerStore::open(&tmp.0).unwrap();
        let tuner = TunerEngine::new_default().unwrap();
        let cp = ledger.create_checkpoint("test").unwrap();
        let mut session = Session::new(&profile("Game.exe"), 100, 1, cp.id, 0);
        let conflict = ledger
            .record_applied(NewLedgerRecord {
                checkpoint_id: None,
                category: LedgerCategory::ScenePreset,
                title: "模拟冲突".into(),
                target: "active_scene".into(),
                previous_value: Some("\"quiet\"".into()),
                applied_value: "\"focus\"".into(),
                reversible: true,
                auto_restore_on_crash: true,
            })
            .unwrap();
        session.tuner_ids.push(conflict.id.clone());
        games.lock().active = Some(session);
        assert!(!games.restore_active_session(&tuner, &ledger).unwrap().ok);
        assert!(games
            .lock()
            .last_event
            .as_ref()
            .unwrap()
            .contains("等待重试"));
        assert!(games.has_active_session());
        ledger.mark_rolled_back(&conflict.id).unwrap();
        games.poll_once(&tuner, &ledger).unwrap();
        assert!(!games.has_active_session());
    }

    #[test]
    fn family_boundaries_respect_components_case_and_parent_links() {
        let dir = Path::new(r"D:\Games\Arena");
        let family =
            |pid, parent, image: &str| related(10, Some(9), dir, pid, parent, Path::new(image));
        assert!(family(11, None, "d:/games/ARENA/bin/helper.exe"));
        assert!(family(9, None, "C:/launcher.exe"));
        assert!(family(12, Some(10), "C:/external.exe"));
        assert!(!family(13, Some(11), "D:/Games/Arena2/browser.exe"));
        assert!(!family(14, None, "E:/Games/Arena/chat.exe"));
    }

    #[test]
    fn smart_switches_only_owned_background_entries_and_competitive_holds() {
        use GameGuardMode::*;
        let mut session = Session::new(&profile("g.exe"), 10, 1, "cp".into(), 0);
        session.install_dir = "D:/Arena".into();
        session.tuner_ids.push("power".into());
        session.view.power_boosted = true;
        session.view.applied_mask = 7;
        let mut generation = 0;
        let mut switch = |s: &mut Session, mode, front, image: Option<&str>, fail| {
            s.sync_background(
                true,
                mode,
                front,
                image.map(Path::new),
                |s, _| {
                    generation += 1;
                    s.tuner_ids.push(format!("bg{generation}"));
                    s.view.suppressed_pids.push(20);
                    s.suppressed_names.push("browser.exe".into());
                },
                |id| {
                    assert!(id.starts_with("bg"));
                    if fail {
                        Err("busy".into())
                    } else {
                        Ok(())
                    }
                },
            )
        };
        assert!(switch(&mut session, Smart, 20, None, false).is_none());
        switch(&mut session, Smart, 10, None, false);
        assert_eq!(session.view.suppressed_count, 1);
        assert!(switch(&mut session, Smart, 0, None, false).is_none());
        assert!(switch(
            &mut session,
            Smart,
            11,
            Some("d:/arena/bin/helper.exe"),
            false
        )
        .is_none());
        assert!(switch(&mut session, Competitive, 20, None, false).is_none());
        assert!(switch(&mut session, Smart, 20, None, true)
            .unwrap()
            .contains("busy"));
        assert_eq!(session.tuner_ids, ["power", "bg1"]);
        switch(&mut session, Smart, 20, None, false);
        assert_eq!(session.tuner_ids, ["power"]);
        assert_eq!(session.view.suppressed_count, 0);
        assert!(session.view.suppressed_pids.is_empty() && session.suppressed_names.is_empty());
        assert!(session.view.power_boosted);
        assert_eq!(session.view.applied_mask, 7);
        switch(&mut session, Smart, 10, None, false);
        assert_eq!(session.tuner_ids, ["power", "bg2"]);
        assert_eq!(session.view.suppressed_pids, [20]);
        assert!(switch(&mut session, Smart, 10, None, false).is_none());
    }

    #[test]
    fn background_ranking_and_protection() {
        let tmp = Temp::new();
        let mut config = Config {
            library: vec![profile("game.exe")],
            user_whitelist: vec!["Personal.exe".into()],
            ..Default::default()
        };
        let rules = Rules::load(&tmp.0, &config.user_whitelist);
        let mut list = (101..=120)
            .map(|pid| GovernableProcess {
                pid,
                name: format!("app{pid}.exe"),
                memory_bytes: pid as u64 * 2 * 1024 * 1024,
                cpu_usage_pct: 0.0,
                protected: false,
                protection_reason: None,
                suppressed: false,
            })
            .collect::<Vec<_>>();
        for (i, name) in [
            "SGUARD64.exe",
            "vGc.EXE",
            "discord.exe",
            "STEAM.exe",
            "GAME.EXE",
            "PERSONAL",
            "svchost",
        ]
        .into_iter()
        .enumerate()
        {
            list.push(GovernableProcess {
                pid: 300 + i as u32,
                name: name.into(),
                memory_bytes: u64::MAX,
                ..list[0].clone()
            });
        }
        list[19].suppressed = true;
        list[18].protected = true;
        for (mode, n) in [(GameGuardMode::Smart, 8), (GameGuardMode::Competitive, 16)] {
            config.mode = mode;
            let result = candidates(&list, &config, &rules, 118, 117, |_| Some(()));
            assert_eq!(result.len(), n);
            assert_eq!(result[0].0.pid, 116);
            assert!(result.iter().all(|(p, _)| p.pid <= 116));
        }
    }

    #[test]
    fn grace_resets_then_rolls_back_exact_entries_in_reverse() {
        let tmp = Temp::new();
        let games = GameOrchestrator::open(&tmp.0).unwrap();
        let ledger = LedgerStore::open(&tmp.0).unwrap();
        let tuner = TunerEngine::new_default().unwrap();
        let cp = ledger.create_checkpoint("test").unwrap();
        let mut session = Session::new(&profile("Game.exe"), 100, 1, cp.id.clone(), 0);
        // In-memory scene entries exercise the real ledger/tuner rollback path
        // without writing power settings or changing a real process.
        for (before, after) in [("quiet", "focus"), ("focus", "balanced")] {
            let entry = ledger
                .record_applied(NewLedgerRecord {
                    checkpoint_id: None,
                    category: LedgerCategory::ScenePreset,
                    title: "模拟".into(),
                    target: "active_scene".into(),
                    previous_value: Some(format!("\"{before}\"")),
                    applied_value: format!("\"{after}\""),
                    reversible: true,
                    auto_restore_on_crash: true,
                })
                .unwrap();
            session.tuner_ids.push(entry.id);
        }
        let mut state = games.lock();
        state.active = Some(session);
        let start = Instant::now();
        let mut tick = |present, s| {
            state
                .tick(present, start + Duration::from_secs(s), &tuner, &ledger)
                .unwrap()
        };
        tick(false, 0);
        tick(true, 4);
        tick(false, 5);
        tick(false, 9);
        assert!(!ledger.get_checkpoint(&cp.id).unwrap().rolled_back);
        assert!(ledger
            .snapshot()
            .entries
            .iter()
            .all(|e| e.status == LedgerStatus::Applied));
        tick(false, 10);
        assert!(ledger.get_checkpoint(&cp.id).unwrap().rolled_back);
        assert!(ledger
            .snapshot()
            .entries
            .iter()
            .all(|e| e.status == LedgerStatus::RolledBack));
        assert!(state.active.is_none());
        drop(state);
        assert!(games.restore_active_session(&tuner, &ledger).unwrap().ok);
    }

    #[test]
    fn disable_restores_without_grace_and_dead_pid_recovery_is_idempotent() {
        let tmp = Temp::new();
        let games = GameOrchestrator::open(&tmp.0).unwrap();
        let ledger = LedgerStore::open(&tmp.0).unwrap();
        let tuner = TunerEngine::new_default().unwrap();
        let cp = ledger.create_checkpoint("test").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        drop(child);
        let entry = ledger.record_applied(NewLedgerRecord {
            checkpoint_id:Some(cp.id.clone()),category:LedgerCategory::GameSession,title:"模拟".into(),target:pid.to_string(),
            previous_value:Some(serde_json::json!({"pid":pid,"created":1,"name":"game.exe","previous_affinity":7,"previous_priority":32,"applied_affinity":3}).to_string()),
            applied_value:"3".into(),reversible:true,auto_restore_on_crash:true,
        }).unwrap();
        games.lock().active = Some(Session::new(&profile("game.exe"), pid, 1, cp.id.clone(), 0));
        assert!(games.has_active_session());
        games
            .set_guard(false, GameGuardMode::Smart, 999, &tuner, &ledger)
            .unwrap();
        assert!(!games.has_active_session());
        assert!(ledger.get_checkpoint(&cp.id).unwrap().rolled_back);
        assert_eq!(
            ledger.get_entry(&entry.id).unwrap().status,
            LedgerStatus::RolledBack
        );
        assert!(games.rollback_entry(&entry, &tuner).is_ok());
        assert!(games.poll_once(&tuner, &ledger).unwrap().ok);
    }

    #[test]
    fn picks_ultimate_without_downgrading_active_plan() {
        let mut plans = [
            PowerPlanInfo {
                guid: "a".into(),
                name: "High performance".into(),
                active: false,
            },
            PowerPlanInfo {
                guid: "b".into(),
                name: "卓越性能".into(),
                active: false,
            },
        ];
        assert_eq!(performance(&plans).unwrap().guid, "b");
        plans[1].active = true;
        assert!(performance(&plans).is_none());
    }
}
