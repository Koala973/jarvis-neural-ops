use std::{
    env,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Instant,
};

use jarvis_ai::{
    uncertain_error, AiEngine, AiToolRuntime, ReconcileOutcome, ReconcileVerdict,
    ToolExecutionOutcome,
};
use jarvis_audit::AuditEngine;
use jarvis_cleaner::CleanerEngine;
use jarvis_computer_use::{
    ActionVerification, ComputerUseActionOutcome, ComputerUseEngine, ComputerUseError,
    ControlBinding, WindowBinding,
};
use jarvis_crash::CrashEngine;
use jarvis_gamer::GameOrchestrator;
use jarvis_hw_sched::rollback_hw_entry;
use jarvis_ledger::{LedgerStore, NewLedgerRecord};
use jarvis_platform_win::{
    autostart, console_stop_requested, privilege,
    telemetry::{timestamp_ms, TelemetryCollector},
    user_launch,
};
use jarvis_protocol::{
    AuditSeverity, CleanDeleteMode, CleanExecuteRequest, CleanExecuteResult, CoreActivityState,
    DaemonRequest, DaemonResponse, DaemonStatus, IpcRequestEnvelope, IpcResponseEnvelope,
    JarvisConfig, LedgerCategory, LedgerEntry, ScenePresetId, PROTOCOL_VERSION,
};
use jarvis_tuner::TunerEngine;
use jarvis_voice::VoiceEngine;

use crate::{
    config::{ConfigStore, Token},
    AppResult,
};

#[derive(PartialEq, Eq)]
pub enum ConnectionAction {
    Continue,
    Close,
    Shutdown,
}

pub struct Dispatcher {
    store: ConfigStore,
    ledger: LedgerStore,
    tuner: TunerEngine,
    gamer: GameOrchestrator,
    ai: AiEngine,
    voice: VoiceEngine,
    telemetry: Mutex<Option<TelemetryCollector>>,
    activity: Mutex<(CoreActivityState, u64)>,
    voice_activity_token: Mutex<Option<u64>>,
    recovery_complete: bool,
    pub stop: std::sync::Arc<AtomicBool>,
    started: Instant,
    pipe_name: String,
    isolated: bool,
}

impl Dispatcher {
    pub fn new(directory: PathBuf, pipe_name: String, isolated: bool) -> AppResult<Self> {
        let store = ConfigStore::load(directory.clone())?;
        let ledger = LedgerStore::open(&directory)?;
        let tuner = TunerEngine::new_default()?;
        let gamer = GameOrchestrator::open(&directory)?;
        let ai = AiEngine::open(&directory)?;
        let voice = VoiceEngine::open(&directory)?;
        let recovery_complete = isolated
            || ledger
                .run_crash_recovery(|entry| rollback_via_engines(&tuner, &gamer, entry))
                .is_ok_and(|report| report.failed_count == 0);
        let dispatcher = Self {
            store,
            ledger,
            tuner,
            gamer,
            ai,
            voice,
            telemetry: Mutex::new(None),
            activity: Mutex::new((CoreActivityState::Idle, 0)),
            voice_activity_token: Mutex::new(None),
            recovery_complete,
            stop: Default::default(),
            started: Instant::now(),
            pipe_name,
            isolated,
        };
        let _ = dispatcher.ai.reconcile_after_restart(&dispatcher);
        Ok(dispatcher)
    }

    pub fn mark_clean_shutdown(&self) {
        let restored_ok = self
            .gamer
            .restore_active_session(&self.tuner, &self.ledger)
            .map(|res| res.ok)
            .unwrap_or(false);
        if restored_ok && self.recovery_complete {
            let _ = self.ledger.mark_clean_shutdown();
        }
    }

    pub fn poll_game_guard_tick(&self) {
        if !self.isolated && !self.stopping() {
            let _ = self.gamer.poll_once(&self.tuner, &self.ledger);
        }
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire) || console_stop_requested()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn listener_token(&self) -> AppResult<Token> {
        if self.isolated {
            self.store.token()
        } else {
            self.store.rotate_token()
        }
    }

    /// Shutdown and rejection both close the connection after the response.
    pub fn respond(
        &self,
        envelope: IpcRequestEnvelope,
        expected: &Token,
    ) -> (IpcResponseEnvelope, ConnectionAction) {
        let IpcRequestEnvelope { id, token, request } = envelope;
        if !expected.matches(&token) {
            return (
                IpcResponseEnvelope::failure(id, "authentication failed"),
                ConnectionAction::Close,
            );
        }
        let shutdown = matches!(
            request,
            DaemonRequest::ShutdownDaemon | DaemonRequest::RelaunchElevated
        );
        let response = match self.dispatch(request) {
            Ok(response) => IpcResponseEnvelope::success(id, response),
            Err(error) => {
                return (
                    IpcResponseEnvelope::failure(id, error.to_string()),
                    ConnectionAction::Continue,
                )
            }
        };
        (
            response,
            if shutdown {
                ConnectionAction::Shutdown
            } else {
                ConnectionAction::Continue
            },
        )
    }

    pub fn dispatch(&self, request: DaemonRequest) -> AppResult<DaemonResponse> {
        Ok(match request {
            DaemonRequest::Ping => DaemonResponse::Pong {
                timestamp_ms: timestamp_ms(),
            },
            DaemonRequest::GetStatus => {
                let current_activity = self.activity.lock().expect("activity lock poisoned").0;
                let active_state = if current_activity == CoreActivityState::Idle
                    && self.gamer.has_active_session()
                {
                    CoreActivityState::Gaming
                } else {
                    current_activity
                };
                DaemonResponse::Status(DaemonStatus {
                    version: env!("CARGO_PKG_VERSION").into(),
                    protocol_version: PROTOCOL_VERSION.into(),
                    pid: std::process::id(),
                    is_elevated: privilege::is_elevated(),
                    autostart_task_installed: autostart::is_autostart_task_installed(),
                    in_blocking_job: privilege::is_in_blocking_job(),
                    pipe_name: self.pipe_name.clone(),
                    uptime_secs: self.started.elapsed().as_secs(),
                    active_state,
                    platform: std::env::consts::OS.into(),
                })
            }
            DaemonRequest::GetConfig => DaemonResponse::Config(
                self.store
                    .current
                    .lock()
                    .expect("config lock poisoned")
                    .clone(),
            ),
            DaemonRequest::UpdateConfig(config) => {
                DaemonResponse::Config(self.update_config(config)?)
            }
            DaemonRequest::GetTelemetry => DaemonResponse::Telemetry(
                self.telemetry
                    .lock()
                    .expect("telemetry lock poisoned")
                    .get_or_insert_with(TelemetryCollector::new)
                    .sample(),
            ),
            DaemonRequest::GetDiskSlimSummary => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                let summary = CleanerEngine::disk_slim_summary();
                #[cfg(not(windows))]
                let summary = if let Some((total_bytes, available_bytes)) =
                    jarvis_platform_win::telemetry::system_disk_space()
                {
                    jarvis_protocol::DiskSlimSummary {
                        total_bytes,
                        available_bytes,
                        ..summary
                    }
                } else {
                    summary
                };
                DaemonResponse::DiskSlim(summary)
            }
            DaemonRequest::ScanRegistryHygiene => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::RegistryHygiene(CleanerEngine::scan_registry_hygiene())
            }
            DaemonRequest::CleanRegistryEntries { entry_ids } => {
                let _activity = self.begin_activity(CoreActivityState::Cleaning)?;
                DaemonResponse::RegistryClean(CleanerEngine::clean_registry_entries(
                    &entry_ids,
                    |backup| self.record_registry_backup(backup),
                )?)
            }
            DaemonRequest::ListInstalledApps => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::InstalledApps(CleanerEngine::list_installed_apps())
            }
            DaemonRequest::LaunchAppUninstaller { app_id } => {
                let _activity = self.begin_activity(CoreActivityState::Cleaning)?;
                DaemonResponse::Ack {
                    message: CleanerEngine::launch_app_uninstaller(&app_id)?,
                }
            }
            DaemonRequest::ScanAppLeftovers { app_id } => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::AppLeftovers(CleanerEngine::scan_app_leftovers(&app_id)?)
            }
            DaemonRequest::CleanAppLeftovers {
                app_name,
                file_paths,
                registry_keys,
                delete_mode,
            } => {
                let _activity = self.begin_activity(CoreActivityState::Cleaning)?;
                DaemonResponse::AppLeftoverClean(CleanerEngine::clean_app_leftovers(
                    &app_name,
                    &file_paths,
                    &registry_keys,
                    delete_mode,
                    |backup| self.record_registry_backup(backup),
                )?)
            }
            DaemonRequest::ScanCleaner => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::CleanScan(CleanerEngine::new_default()?.scan_all()?)
            }
            DaemonRequest::ScanLargeFiles {
                root_path,
                min_size_mb,
                limit,
            } => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::LargeFiles(CleanerEngine::new_default()?.scan_large_files(
                    Path::new(&root_path),
                    min_size_mb,
                    limit,
                )?)
            }
            DaemonRequest::ExecuteClean(request) => {
                let _activity = self.begin_activity(CoreActivityState::Cleaning)?;
                let outcome = CleanerEngine::new_default()?.execute(&request)?;
                self.record_cleanup("深度清理", &request, &outcome);
                DaemonResponse::CleanResult(outcome)
            }
            DaemonRequest::InstallAutostartTask => {
                self.set_task(true)?;
                acknowledgement("autostart task installed")
            }
            DaemonRequest::UninstallAutostartTask => {
                self.set_task(false)?;
                acknowledgement("autostart task uninstalled")
            }
            DaemonRequest::LaunchUi => {
                user_launch::launch_unelevated(&find_ui()?)?;
                acknowledgement("UI launched")
            }
            DaemonRequest::ShutdownDaemon => {
                self.stop();
                acknowledgement("daemon stopping gracefully")
            }
            DaemonRequest::RunAudit => {
                let _activity = self.begin_activity(CoreActivityState::Auditing)?;
                DaemonResponse::AuditReport(AuditEngine::run_full_audit())
            }
            DaemonRequest::ApplyAuditFix { action_id } => {
                let _activity = self.begin_activity(CoreActivityState::Auditing)?;
                DaemonResponse::AuditFix(AuditEngine::apply_fix(&action_id, &self.ledger)?)
            }
            DaemonRequest::GetTunerState => DaemonResponse::TunerState(self.tuner.snapshot()),
            DaemonRequest::SetPowerPlan { guid } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::TunerAction(self.tuner.set_power_plan(&guid, &self.ledger)?)
            }
            DaemonRequest::PurgeMemory { include_standby } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::MemoryPurge(self.tuner.purge_memory(include_standby, &self.ledger)?)
            }
            DaemonRequest::SetStartupItemEnabled { id, enabled } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::TunerAction(
                    self.tuner.set_startup_enabled(&id, enabled, &self.ledger)?,
                )
            }
            DaemonRequest::SetProcessSuppressed { pid, suppressed } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::TunerAction(
                    self.tuner
                        .set_process_suppressed(pid, suppressed, &self.ledger)?,
                )
            }
            DaemonRequest::ApplyScenePreset { preset } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::TunerAction(self.tuner.apply_scene(preset, &self.ledger)?)
            }
            DaemonRequest::GetLedger => DaemonResponse::Ledger(self.ledger.snapshot()),
            DaemonRequest::RollbackLedgerEntry { entry_id } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::Rollback(self.ledger.rollback_entry(&entry_id, |entry| {
                    rollback_via_engines(&self.tuner, &self.gamer, entry)
                })?)
            }
            DaemonRequest::RollbackCheckpoint { checkpoint_id } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::Rollback(self.ledger.rollback_checkpoint(
                    &checkpoint_id,
                    |entry| rollback_via_engines(&self.tuner, &self.gamer, entry),
                )?)
            }
            // Phase 3: Standalone AI Brain & Dual-Path Voice
            DaemonRequest::GetAiConfig => DaemonResponse::AiConfig(self.ai.get_public_config()),
            DaemonRequest::UpdateAiConfig(cfg) => {
                DaemonResponse::AiConfig(self.ai.update_config_preserving_secrets(cfg)?)
            }
            DaemonRequest::TestAiConnection => {
                DaemonResponse::AiTest(self.ai.test_connection()?)
            }
            DaemonRequest::GetAiHistory => {
                let _ = self.ai.expire_stale_pending(self);
                DaemonResponse::AiHistory(self.ai.get_history())
            }
            DaemonRequest::GetAiProgress => DaemonResponse::AiProgress(self.ai.live_progress()),
            DaemonRequest::ClearAiHistory => {
                self.ai.clear_history()?;
                acknowledgement("AI conversation history cleared")
            }
            DaemonRequest::SendAiMessage {
                prompt,
                include_system_context,
            } => {
                let _activity = self.begin_activity(CoreActivityState::AiThinking)?;
                DaemonResponse::AiReply(self.ai.send_message(
                    &prompt,
                    include_system_context,
                    self,
                )?)
            }
            DaemonRequest::ResolveAiApproval {
                approval_id,
                approve,
            } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::AiApprovalResolved(
                    self.ai.resolve_approval(&approval_id, approve, self)?,
                )
            }
            DaemonRequest::VoiceStartCapture => {
                let mut owner = self
                    .voice_activity_token
                    .lock()
                    .expect("voice lock poisoned");
                let mut activity = self.begin_activity(CoreActivityState::VoiceListening)?;
                let capture = self.voice.start_capture()?;
                // Transfer ownership only after the recorder successfully starts.
                *owner = activity.token.take();
                DaemonResponse::VoiceCapture(capture)
            }
            DaemonRequest::VoiceStopAndTranscribe => {
                let _activity = self.take_voice_activity().ok_or("尚未开始录音")?;
                let ai_cfg = self.ai.get_config();
                DaemonResponse::VoiceTranscript(self.voice.stop_and_transcribe(&ai_cfg)?)
            }
            DaemonRequest::VoiceCancelCapture => {
                // A stop may already own the recorder while transcribing.
                if let Some(_activity) = self.take_voice_activity() {
                    DaemonResponse::VoiceCapture(self.voice.cancel_capture()?)
                } else {
                    DaemonResponse::VoiceCapture(jarvis_protocol::VoiceCaptureState {
                        recording: false,
                        duration_ms: 0,
                        rms_level: 0,
                        device_name: String::new(),
                    })
                }
            }
            DaemonRequest::VoiceTranscribeAudio { wav_base64 } => {
                let ai_cfg = self.ai.get_config();
                DaemonResponse::VoiceTranscript(
                    self.voice.transcribe_wav_base64(&wav_base64, &ai_cfg)?,
                )
            }
            DaemonRequest::VoiceSpeak { text } => {
                let _activity = self.begin_activity(CoreActivityState::VoiceSpeaking)?;
                let ai_cfg = self.ai.get_config();
                DaemonResponse::VoiceSpeech(self.voice.speak(&text, &ai_cfg)?)
            }
            // Phase 4: Hardcore Game Resource Orchestrator
            DaemonRequest::GetGameState => DaemonResponse::GameState(self.gamer.snapshot()),
            DaemonRequest::SetGameGuard {
                enabled,
                mode,
                exit_grace_secs,
            } => DaemonResponse::GameAction(self.gamer.set_guard(
                enabled,
                mode,
                exit_grace_secs,
                &self.tuner,
                &self.ledger,
            )?),
            DaemonRequest::ScanGameLibrary => {
                let _activity = self.begin_activity(CoreActivityState::Scanning)?;
                DaemonResponse::GameScan(self.gamer.scan_library()?)
            }
            DaemonRequest::UpsertGameProfile(profile) => {
                DaemonResponse::GameAction(self.gamer.upsert_profile(profile)?)
            }
            DaemonRequest::RemoveGameProfile { id } => {
                DaemonResponse::GameAction(self.gamer.remove_profile(&id)?)
            }
            DaemonRequest::ApplyGameGpuPolicy { game_id } => {
                let _activity = self.begin_activity(CoreActivityState::Tuning)?;
                DaemonResponse::GameAction(
                    self.gamer.apply_gpu_policy(&game_id, &self.ledger)?,
                )
            }
            DaemonRequest::AddGameWhitelist { process_name } => {
                DaemonResponse::GameAction(self.gamer.add_whitelist(&process_name)?)
            }
            DaemonRequest::RemoveGameWhitelist { process_name } => {
                DaemonResponse::GameAction(self.gamer.remove_whitelist(&process_name)?)
            }
            DaemonRequest::PollGameGuardNow => {
                DaemonResponse::GameAction(self.gamer.poll_once(&self.tuner, &self.ledger)?)
            }
            DaemonRequest::RestoreGameSession => DaemonResponse::GameAction(
                self.gamer
                    .restore_active_session(&self.tuner, &self.ledger)?,
            ),
            DaemonRequest::AnalyzeCrashes {
                lookback_days,
                custom_dump_path,
            } => {
                let _activity = self.begin_activity(CoreActivityState::Auditing)?;
                let ledger_snap = self.ledger.snapshot();
                DaemonResponse::CrashReport(CrashEngine::analyze(
                    lookback_days,
                    custom_dump_path.as_deref(),
                    &ledger_snap,
                    privilege::is_elevated(),
                ))
            }
            DaemonRequest::RelaunchElevated => {
                if privilege::is_elevated() {
                    return Err("守护进程当前已处于管理员高权运行状态".into());
                }
                if self.isolated {
                    return Err("隔离测试模式下不支持提权重启".into());
                }
                let exe = env::current_exe()?;
                user_launch::launch_elevated_self(&exe, Some("--autostart --wait-for-prev"))?;
                self.stop();
                acknowledgement("已发起管理员提权重启，旧守护即将优雅交接并退出")
            }
        })
    }

    fn record_cleanup(
        &self,
        title: &str,
        request: &CleanExecuteRequest,
        result: &CleanExecuteResult,
    ) -> ToolExecutionOutcome {
        let bytes = result.total_freed_bytes;
        let files = result.total_deleted_files;
        let skipped = result.total_skipped_files;
        let message = match result.mode {
            CleanDeleteMode::DryRun => {
                format!("预演可处理 {files} 个文件，共 {bytes} 字节，跳过 {skipped} 个")
            }
            CleanDeleteMode::Permanent => {
                format!("已永久删除 {files} 个文件，已释放 {bytes} 字节，跳过 {skipped} 个")
            }
            CleanDeleteMode::RecycleBin => {
                let bin = if cfg!(target_os = "macos") {
                    "废纸篓"
                } else {
                    "回收站"
                };
                format!("已移入{bin} {bytes} 字节，共 {files} 个文件，跳过 {skipped} 个")
            }
        };
        let ledger_entry_id = if result.mode == CleanDeleteMode::DryRun || files == 0 {
            None
        } else {
            let target = match (request.category_ids.len(), request.extra_paths.len()) {
                (0, paths) => format!("{paths} 个大文件"),
                (categories, 0) => format!("{categories} 个分类"),
                (categories, paths) => format!("{categories} 个分类和 {paths} 个大文件"),
            };
            self.ledger
                .record_applied(NewLedgerRecord {
                    checkpoint_id: None,
                    category: LedgerCategory::Cleaner,
                    title: title.into(),
                    target,
                    previous_value: None,
                    applied_value: message.clone(),
                    reversible: false,
                    auto_restore_on_crash: false,
                })
                .ok()
                .map(|entry| entry.id)
        };
        ToolExecutionOutcome {
            message,
            ledger_entry_id,
        }
    }

    fn record_registry_backup(
        &self,
        backup: &jarvis_cleaner::RegistryBackup,
    ) -> Result<String, String> {
        let previous = serde_json::to_string(backup).map_err(|e| e.to_string())?;
        // Keep GetLedger usable for rollback even with large binary values.
        let used = serde_json::to_vec(&DaemonResponse::Ledger(self.ledger.snapshot()))
            .map_err(|e| e.to_string())?.len();
        let extra = serde_json::to_vec(&previous).map_err(|e| e.to_string())?.len()
            + serde_json::to_vec(&backup.target()).map_err(|e| e.to_string())?.len();
        if used + extra + 4096 >= jarvis_platform_win::named_pipe::MAX_FRAME_BYTES {
            return Err("备份超出账本可读取的大小，已跳过该项".into());
        }
        self.ledger
            .record_applied(NewLedgerRecord {
                checkpoint_id: None,
                category: LedgerCategory::Registry,
                title: "清理注册表项".into(),
                target: backup.target(),
                previous_value: Some(previous),
                applied_value: "已删除".into(),
                reversible: true,
                auto_restore_on_crash: false,
            })
            .map(|entry| entry.id)
            .map_err(|e| e.to_string())
    }

    fn begin_activity(&self, activity: CoreActivityState) -> AppResult<Activity<'_>> {
        let mut current = self.activity.lock().expect("activity lock poisoned");
        if current.0 != CoreActivityState::Idle {
            return Err(format!("当前已有后台任务正在执行（{:?}），请稍候重试", current.0).into());
        }
        let token = current.1.checked_add(1).ok_or("活动编号已耗尽")?;
        *current = (activity, token);
        Ok(Activity::new(&self.activity, token))
    }

    fn take_voice_activity(&self) -> Option<Activity<'_>> {
        self.voice_activity_token
            .lock()
            .expect("voice lock poisoned")
            .take()
            .map(|token| Activity::new(&self.activity, token))
    }

    fn update_config(&self, mut config: JarvisConfig) -> AppResult<JarvisConfig> {
        let mut current = self.store.current.lock().expect("config lock poisoned");
        // Decouple scheduled task registration from ordinary UI preference updates
        // so switching theme/effects never accidentally uninstalls JarvisAuto.
        config.autostart_enabled = current.autostart_enabled;
        self.store.save(&config)?;
        *current = config.clone();
        Ok(config)
    }

    fn set_task(&self, enabled: bool) -> AppResult<()> {
        let mut current = self.store.current.lock().expect("config lock poisoned");
        let updated = JarvisConfig {
            autostart_enabled: enabled,
            ..current.clone()
        };
        self.sync_task_and_save(&updated, enabled)?;
        *current = updated;
        Ok(())
    }

    fn sync_task_and_save(&self, config: &JarvisConfig, force_install: bool) -> AppResult<()> {
        if self.isolated {
            return Err("autostart task changes are disabled during the IPC self-test".into());
        }
        let previous = autostart::is_autostart_task_installed();
        let changed = config.autostart_enabled != previous;
        if changed || force_install {
            apply_task(config.autostart_enabled)?;
        }
        if let Err(error) = self.store.save(config) {
            if changed {
                if let Err(rollback) = apply_task(previous) {
                    return Err(format!(
                        "configuration save failed: {error}; task rollback failed: {rollback}"
                    )
                    .into());
                }
            }
            return Err(error);
        }
        Ok(())
    }
}

struct Activity<'a> {
    slot: &'a Mutex<(CoreActivityState, u64)>,
    token: Option<u64>,
}

impl<'a> Activity<'a> {
    fn new(slot: &'a Mutex<(CoreActivityState, u64)>, token: u64) -> Self {
        Self {
            slot,
            token: Some(token),
        }
    }
}

impl Drop for Activity<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let mut current = self.slot.lock().expect("activity lock poisoned");
            if current.1 == token {
                current.0 = CoreActivityState::Idle;
            }
        }
    }
}

fn apply_task(enabled: bool) -> AppResult<()> {
    if enabled {
        autostart::install_autostart_task(&env::current_exe()?)?;
    } else {
        autostart::uninstall_autostart_task()?;
    }
    Ok(())
}

fn acknowledgement(message: &str) -> DaemonResponse {
    DaemonResponse::Ack {
        message: message.into(),
    }
}

fn rollback_via_engines(
    tuner: &TunerEngine,
    gamer: &GameOrchestrator,
    entry: &LedgerEntry,
) -> Result<String, String> {
    match entry.category {
        LedgerCategory::Registry if entry.target.starts_with("cleaner_reg:") => {
            let json = entry.previous_value.as_deref().ok_or("注册表备份缺失")?;
            let backup = serde_json::from_str(json).map_err(|e| e.to_string())?;
            jarvis_cleaner::rollback_registry_hygiene_backup(&entry.target, &backup)
                .map_err(|e| e.to_string())
        }
        LedgerCategory::Registry => {
            AuditEngine::rollback_entry(entry).map_err(|err| err.to_string())
        }
        LedgerCategory::PowerPlan
        | LedgerCategory::StartupItem
        | LedgerCategory::Process
        | LedgerCategory::ScenePreset => {
            tuner.rollback_entry(entry).map_err(|err| err.to_string())
        }
        LedgerCategory::GpuPreference => {
            rollback_hw_entry(entry).map_err(|err| err.to_string())
        }
        LedgerCategory::GameSession => gamer
            .rollback_entry(entry, tuner)
            .map_err(|err| err.to_string()),
        LedgerCategory::Service
        | LedgerCategory::Memory
        | LedgerCategory::Cleaner
        | LedgerCategory::ComputerUse => Err(format!(
            "category {:?} does not support automatic rollback",
            entry.category
        )),
    }
}

fn opt_str_field(args: &serde_json::Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| format!("invalid {key}")),
    }
}

fn parse_window_binding(args: &serde_json::Value) -> Result<WindowBinding, String> {
    let observation_id = match args.get("observation_id") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| "invalid observation_id".to_string())?),
    };
    let pid = match args.get("pid") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| "invalid pid".to_string())?,
        ),
    };
    Ok(WindowBinding {
        observation_id,
        hwnd_hex: opt_str_field(args, "hwnd_hex")?,
        pid,
        window_title: opt_str_field(args, "window_title")?,
    })
}

fn parse_control_binding(args: &serde_json::Value) -> Result<ControlBinding, String> {
    let win = parse_window_binding(args)?;
    let expected_selected = match args.get("expected_selected") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(
            v.as_bool()
                .ok_or_else(|| "invalid expected_selected".to_string())?,
        ),
    };
    let expected_bounds = match args.get("expected_bounds") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => {
            let arr = v
                .as_array()
                .filter(|a| a.len() == 4)
                .ok_or_else(|| "invalid expected_bounds".to_string())?;
            let mut rect = [0i32; 4];
            for (i, item) in arr.iter().enumerate() {
                rect[i] = item
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(|| "invalid expected_bounds coordinate".to_string())?;
            }
            Some(rect)
        }
    };
    Ok(ControlBinding {
        observation_id: win.observation_id,
        hwnd_hex: win.hwnd_hex,
        pid: win.pid,
        window_title: win.window_title,
        control_type: opt_str_field(args, "control_type")?,
        automation_id: opt_str_field(args, "automation_id")?,
        expected_state: opt_str_field(args, "expected_state")?,
        expected_selected,
        expected_bounds,
    })
}

impl Dispatcher {
    fn finish_computer_use(
        &self,
        title: String,
        result: Result<ComputerUseActionOutcome, ComputerUseError>,
    ) -> Result<ToolExecutionOutcome, String> {
        let res = match result {
            Ok(outcome) => outcome,
            Err(ComputerUseError::Uncertain(msg)) => return Err(uncertain_error(msg)),
            Err(err) => return Err(err.to_string()),
        };
        if !res.ok {
            if res.verification == ActionVerification::SubmittedUnverified {
                return Err(uncertain_error(res.summary));
            }
            return Err(format!("后置证据核验未通过：{}", res.summary));
        }
        let badge = match res.verification {
            ActionVerification::Verified => "[后置核验已证实]",
            ActionVerification::SubmittedUnverified => "[已提交·待二次探测核实]",
            ActionVerification::Unchanged => "[状态未变化]",
        };
        let message = format!("{badge} {}", res.summary);
        let applied_value = match (&res.after_state, &res.evidence) {
            (Some(s), Some(ev)) if !s.contains(ev) => format!("{badge} {s} ({ev})"),
            (Some(s), _) => format!("{badge} {s}"),
            (None, Some(ev)) => format!("{badge} {} ({ev})", res.summary),
            (None, None) => message.clone(),
        };
        let entry_id = self
            .ledger
            .record_applied(NewLedgerRecord {
                checkpoint_id: None,
                category: LedgerCategory::ComputerUse,
                title,
                target: res.target,
                previous_value: res.before_state,
                applied_value,
                reversible: false,
                auto_restore_on_crash: false,
            })
            .ok()
            .map(|e| e.id);
        Ok(ToolExecutionOutcome {
            message,
            ledger_entry_id: entry_id,
        })
    }

    fn inspect_settings_ui_filtered(
        process_name: Option<&str>,
        title_contains: Option<&str>,
    ) -> Result<String, String> {
        if let Some(proc_name) = process_name {
            let snap = ComputerUseEngine::inspect_window_controls(proc_name, title_contains)
                .map_err(|e| e.to_string())?;
            return serde_json::to_string(&snap).map_err(|e| e.to_string());
        }
        let mut last_err = "当前未检测到已打开的 Windows 设置或显卡控制面板窗口".to_string();
        for proc_name in ComputerUseEngine::allowed_ui_processes() {
            match ComputerUseEngine::inspect_window_controls(proc_name, title_contains) {
                Ok(snap) => {
                    return serde_json::to_string(&snap).map_err(|e| e.to_string());
                }
                Err(err) => {
                    last_err = err.to_string();
                }
            }
        }
        Err(last_err)
    }
}

impl AiToolRuntime for Dispatcher {
    fn execute_readonly(&self, tool_name: &str) -> Result<String, String> {
        match tool_name {
            "get_telemetry" => {
                let snap = self
                    .telemetry
                    .lock()
                    .expect("telemetry lock poisoned")
                    .get_or_insert_with(TelemetryCollector::new)
                    .sample();
                serde_json::to_string(&snap).map_err(|e| e.to_string())
            }
            "run_audit" => {
                let report = AuditEngine::run_full_audit();
                serde_json::to_string(&report).map_err(|e| e.to_string())
            }
            "scan_cleaner" => {
                let scan = CleanerEngine::new_default()
                    .and_then(|eng| eng.scan_all())
                    .map_err(|e| e.to_string())?;
                serde_json::to_string(&scan).map_err(|e| e.to_string())
            }
            "get_tuner_state" => {
                let state = self.tuner.snapshot();
                serde_json::to_string(&state).map_err(|e| e.to_string())
            }
            "get_ledger" => {
                let snap = self.ledger.snapshot();
                serde_json::to_string(&snap).map_err(|e| e.to_string())
            }
            "analyze_bsod_crashes" => {
                let ledger_snap = self.ledger.snapshot();
                let report = CrashEngine::analyze(30, None, &ledger_snap, privilege::is_elevated());
                Ok(CrashEngine::summarize_for_ai(&report))
            }
            "inspect_desktop_windows" => {
                let snap = ComputerUseEngine::inspect_desktop();
                serde_json::to_string(&snap).map_err(|e| e.to_string())
            }
            "inspect_settings_ui" => Self::inspect_settings_ui_filtered(None, None),
            other => Err(format!("unsupported read-only tool: {other}")),
        }
    }

    fn execute_readonly_with_args(
        &self,
        tool_name: &str,
        args: &serde_json::Value,
    ) -> Result<String, String> {
        if tool_name == "inspect_settings_ui" {
            let proc_name = args
                .get("process_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let title_contains = args
                .get("title_contains")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            return Self::inspect_settings_ui_filtered(proc_name, title_contains);
        }
        self.execute_readonly(tool_name)
    }

    fn validate_pending_target(
        &self,
        tool_name: &str,
        arguments_json: &str,
    ) -> Result<(), String> {
        let args: serde_json::Value =
            serde_json::from_str(arguments_json).map_err(|_| "审批参数损坏，已自动作废".to_string())?;
        match tool_name {
            "cu_operate_ui_control" => {
                let process_name = args["process_name"]
                    .as_str()
                    .ok_or_else(|| "审批参数缺少目标进程名".to_string())?;
                let binding = parse_window_binding(&args)?;
                if binding.hwnd_hex.is_none() || binding.pid.is_none() || binding.window_title.is_none() {
                    return Err("审批卡缺少强制观察绑定快照，已自动作废，请重新调用 inspect_settings_ui。".into());
                }
                ComputerUseEngine::verify_window_alive(process_name, &binding, true).map_err(|e| {
                    format!("目标窗口已关闭、最小化或状态已漂移（{e}），原审批已自动作废，请重新探测。")
                })
            }
            "cu_manage_window" => {
                let process_name = args["process_name"]
                    .as_str()
                    .ok_or_else(|| "审批参数缺少目标进程名".to_string())?;
                let binding = parse_window_binding(&args)?;
                if binding.hwnd_hex.is_none() || binding.pid.is_none() {
                    return Err("审批卡缺少窗口观察绑定快照，已自动作废，请重新调用 inspect_desktop_windows。".into());
                }
                ComputerUseEngine::verify_window_alive(process_name, &binding, false).map_err(|e| {
                    format!("目标窗口已关闭或句柄已变化（{e}），原审批已自动作废，请重新观测。")
                })
            }
            "set_process_suppressed" => {
                let pid = args["pid"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| "审批参数缺少有效 PID".to_string())?;
                let alive = self
                    .tuner
                    .snapshot()
                    .processes
                    .iter()
                    .any(|p| p.pid == pid);
                if !alive {
                    return Err(format!("目标进程 (PID {pid}) 已退出，原审批已自动作废。"));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn reconcile_uncertain(&self, tool_name: &str, arguments_json: &str) -> ReconcileOutcome {
        let args: serde_json::Value =
            serde_json::from_str(arguments_json).unwrap_or_else(|_| serde_json::json!({}));
        match tool_name {
            "cu_operate_ui_control" => {
                let action = args["action"].as_str().unwrap_or_default();
                let proc_name = args["process_name"].as_str().unwrap_or_default();
                let ctrl_name = args["control_name"].as_str().unwrap_or_default();
                let win_title = args["window_title"].as_str();
                let ctrl_type = args["control_type"].as_str();
                let auto_id = args["automation_id"].as_str();
                if action == "invoke" {
                    return ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "按钮 invoke 操作无持久状态位，请人工检查目标窗口后再决定是否重新发起".into(),
                    };
                }
                let Ok(snap) = ComputerUseEngine::inspect_window_controls(proc_name, win_title)
                else {
                    return ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "目标窗口当前不可见或无法读取控件，请重新打开并调用 inspect_settings_ui 对账".into(),
                    };
                };
                if args["pid"]
                    .as_u64()
                    .is_some_and(|exp_pid| snap.pid as u64 != exp_pid)
                    || args["hwnd_hex"]
                        .as_str()
                        .is_some_and(|exp_hwnd| !snap.hwnd_hex.eq_ignore_ascii_case(exp_hwnd))
                {
                    return ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "原目标窗口句柄或进程实例已变化，请通过 inspect_settings_ui 重新探测确认当前状态".into(),
                    };
                }
                let Some(ctrl) = snap.controls.iter().find(|c| {
                    c.name == ctrl_name
                        && ctrl_type.is_none_or(|t| c.control_type.eq_ignore_ascii_case(t))
                        && auto_id.is_none_or(|id| c.automation_id == id)
                }) else {
                    return ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "目标控件当前不在可见页面中，请先通过 inspect_settings_ui 核实页面状态".into(),
                    };
                };
                if action == "toggle" {
                    let expected = args["expected_state"].as_str();
                    return match (&ctrl.toggle_state, expected) {
                        (Some(cur), Some(exp)) if cur != exp => ReconcileOutcome {
                            verdict: ReconcileVerdict::ConfirmedExecuted,
                            detail: format!(
                                "只读探针对账确认开关状态已变为 {cur}（原状态 {exp}），无需重复点击"
                            ),
                        },
                        (Some(cur), Some(exp)) if cur == exp => ReconcileOutcome {
                            verdict: ReconcileVerdict::ConfirmedUnchanged,
                            detail: format!(
                                "只读探针对账发现开关状态仍为 {cur}，确认未翻转后可重新发起审批"
                            ),
                        },
                        (Some(cur), None) => ReconcileOutcome {
                            verdict: ReconcileVerdict::StillUncertain,
                            detail: format!("当前探测到开关状态为 {cur}，请人工核对是否已达预期"),
                        },
                        _ => ReconcileOutcome {
                            verdict: ReconcileVerdict::StillUncertain,
                            detail: "无法读取控件当前开关状态，请先核实目标界面".into(),
                        },
                    };
                }
                if action == "select" {
                    return match ctrl.is_selected {
                        Some(true) => ReconcileOutcome {
                            verdict: ReconcileVerdict::ConfirmedExecuted,
                            detail: "只读探针对账确认目标项已处于选中状态 (IsSelected=True)".into(),
                        },
                        Some(false) => ReconcileOutcome {
                            verdict: ReconcileVerdict::ConfirmedUnchanged,
                            detail: "只读探针对账发现目标项当前未选中 (IsSelected=False)".into(),
                        },
                        None => ReconcileOutcome {
                            verdict: ReconcileVerdict::StillUncertain,
                            detail: "目标控件未暴露 IsSelected 状态位，请人工确认界面".into(),
                        },
                    };
                }
                ReconcileOutcome {
                    verdict: ReconcileVerdict::StillUncertain,
                    detail: "请先通过 inspect_settings_ui 核实控件当前状态".into(),
                }
            }
            "cu_open_windows_settings" | "cu_manage_window" => {
                let proc_name = args["process_name"]
                    .as_str()
                    .unwrap_or("SystemSettings.exe");
                let hwnd_hex = args["hwnd_hex"].as_str();
                let snap = ComputerUseEngine::inspect_desktop();
                let found = snap.windows.iter().find(|w| {
                    w.process_name.eq_ignore_ascii_case(proc_name)
                        && hwnd_hex.is_none_or(|h| w.hwnd_hex.eq_ignore_ascii_case(h))
                });
                match found {
                    Some(w) => ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: format!(
                            "当前观测到窗口 {} ({}) 存活，前台={}，最小化={}",
                            w.process_name, w.hwnd_hex, w.is_foreground, w.is_minimized
                        ),
                    },
                    None => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedUnchanged,
                        detail: format!("当前桌面上未检测到 {proc_name} 可见窗口"),
                    },
                }
            }
            "set_power_plan" => {
                let guid = args["guid"].as_str().unwrap_or_default();
                let state = self.tuner.snapshot();
                match state.power_plans.iter().find(|p| p.active) {
                    Some(active) if active.guid.eq_ignore_ascii_case(guid) => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedExecuted,
                        detail: format!("对账确认当前激活电源计划已是 {} ({})", active.name, active.guid),
                    },
                    Some(active) => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedUnchanged,
                        detail: format!("对账发现当前激活电源计划仍为 {} ({})", active.name, active.guid),
                    },
                    None => ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "未能读取当前激活电源计划，请先查询调优状态".into(),
                    },
                }
            }
            "apply_scene_preset" => {
                let preset_str = args["preset"].as_str().unwrap_or_default();
                let state = self.tuner.snapshot();
                let active_json = serde_json::to_value(state.active_scene).unwrap_or_default();
                if active_json.as_str() == Some(preset_str) {
                    ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedExecuted,
                        detail: format!("对账确认当前系统场景已是 {preset_str}"),
                    }
                } else {
                    ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedUnchanged,
                        detail: format!(
                            "对账发现当前系统场景为 {}",
                            active_json.as_str().unwrap_or("unknown")
                        ),
                    }
                }
            }
            "set_startup_item_enabled" => {
                let id = args["id"].as_str().unwrap_or_default();
                let wanted = args["enabled"].as_bool();
                let state = self.tuner.snapshot();
                match (state.startup_items.iter().find(|s| s.id == id), wanted) {
                    (Some(item), Some(exp)) if item.enabled == exp => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedExecuted,
                        detail: format!("对账确认启动项「{}」当前 enabled={}", item.name, item.enabled),
                    },
                    (Some(item), _) => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedUnchanged,
                        detail: format!("对账发现启动项「{}」当前 enabled={}", item.name, item.enabled),
                    },
                    (None, _) => ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "未在当前启动项列表中找到目标项，请先查询调优状态".into(),
                    },
                }
            }
            "set_process_suppressed" => {
                let pid = args["pid"].as_u64().and_then(|v| u32::try_from(v).ok());
                let wanted = args["suppressed"].as_bool();
                let state = self.tuner.snapshot();
                match (pid, wanted) {
                    (Some(p), Some(exp)) => {
                        let actual = state.suppressed_pids.contains(&p);
                        if actual == exp {
                            ReconcileOutcome {
                                verdict: ReconcileVerdict::ConfirmedExecuted,
                                detail: format!("对账确认 PID {p} 当前节能限制状态为 {actual}"),
                            }
                        } else {
                            ReconcileOutcome {
                                verdict: ReconcileVerdict::ConfirmedUnchanged,
                                detail: format!("对账发现 PID {p} 当前节能限制状态仍为 {actual}"),
                            }
                        }
                    }
                    _ => ReconcileOutcome {
                        verdict: ReconcileVerdict::StillUncertain,
                        detail: "无法核对目标进程状态，请先刷新进程列表".into(),
                    },
                }
            }
            "apply_audit_fix" => {
                let action_id = args["action_id"].as_str().unwrap_or_default();
                let report = AuditEngine::run_full_audit();
                match report
                    .findings
                    .iter()
                    .find(|f| f.fix_action_id.as_deref() == Some(action_id))
                {
                    None => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedExecuted,
                        detail: format!("只读体检对账确认修复项 {action_id} 已生效"),
                    },
                    Some(f) if f.severity == AuditSeverity::Ok => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedExecuted,
                        detail: format!("只读体检对账确认「{}」当前状态正常（{}）", f.title, f.current_value),
                    },
                    Some(f) => ReconcileOutcome {
                        verdict: ReconcileVerdict::ConfirmedUnchanged,
                        detail: format!("只读体检对账发现「{}」当前值仍为 {}", f.title, f.current_value),
                    },
                }
            }
            _ => ReconcileOutcome {
                verdict: ReconcileVerdict::StillUncertain,
                detail: "该操作具有非幂等副作用，请先核查安全账本与系统当前状态后再决定是否重新发起".into(),
            },
        }
    }

    fn execute_approved(
        &self,
        tool_name: &str,
        arguments_json: &str,
    ) -> Result<ToolExecutionOutcome, String> {
        let args: serde_json::Value =
            serde_json::from_str(arguments_json).unwrap_or_else(|_| serde_json::json!({}));
        match tool_name {
            "apply_audit_fix" => {
                let action_id = args["action_id"]
                    .as_str()
                    .ok_or_else(|| "missing action_id".to_string())?;
                let res = AuditEngine::apply_fix(action_id, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.message,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "purge_memory" => {
                let include_standby = args["include_standby"].as_bool().unwrap_or(false);
                let res = self
                    .tuner
                    .purge_memory(include_standby, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.note,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "apply_scene_preset" => {
                let preset_str = args["preset"]
                    .as_str()
                    .ok_or_else(|| "missing preset".to_string())?;
                let preset: ScenePresetId = serde_json::from_value(serde_json::json!(preset_str))
                    .map_err(|e| format!("invalid preset '{preset_str}': {e}"))?;
                let res = self
                    .tuner
                    .apply_scene(preset, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.message,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "set_power_plan" => {
                let guid = args["guid"]
                    .as_str()
                    .ok_or_else(|| "missing guid".to_string())?;
                let res = self
                    .tuner
                    .set_power_plan(guid, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.message,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "set_startup_item_enabled" => {
                let id = args["id"].as_str().ok_or_else(|| "missing id".to_string())?;
                let enabled = args["enabled"]
                    .as_bool()
                    .ok_or_else(|| "missing enabled".to_string())?;
                let res = self
                    .tuner
                    .set_startup_enabled(id, enabled, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.message,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "set_process_suppressed" => {
                let pid = args["pid"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| "missing pid".to_string())?;
                let suppressed = args["suppressed"]
                    .as_bool()
                    .ok_or_else(|| "missing suppressed".to_string())?;
                let res = self
                    .tuner
                    .set_process_suppressed(pid, suppressed, &self.ledger)
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: res.message,
                    ledger_entry_id: res.ledger_entry_id,
                })
            }
            "execute_clean" => {
                let req: CleanExecuteRequest =
                    serde_json::from_value(args).map_err(|e| format!("invalid clean req: {e}"))?;
                let res = CleanerEngine::new_default()
                    .and_then(|eng| eng.execute(&req))
                    .map_err(|e| e.to_string())?;
                Ok(self.record_cleanup("AI 审批清理", &req, &res))
            }
            "rollback_ledger_entry" => {
                let entry_id = args["entry_id"]
                    .as_str()
                    .ok_or_else(|| "missing entry_id".to_string())?;
                let out = self
                    .ledger
                    .rollback_entry(entry_id, |entry| {
                        rollback_via_engines(&self.tuner, &self.gamer, entry)
                    })
                    .map_err(|e| e.to_string())?;
                Ok(ToolExecutionOutcome {
                    message: format!(
                        "回滚完成：成功 {} 项，跳过 {} 项，错误 {} 项",
                        out.rolled_back_ids.len(),
                        out.skipped_ids.len(),
                        out.errors.len()
                    ),
                    ledger_entry_id: Some(entry_id.to_string()),
                })
            }
            "cu_open_windows_settings" => {
                let uri = args["uri"]
                    .as_str()
                    .ok_or_else(|| "missing uri".to_string())?;
                self.finish_computer_use(
                    "桌面操控 · 打开 Windows 设置".into(),
                    ComputerUseEngine::open_windows_settings(uri),
                )
            }
            "cu_operate_ui_control" => {
                let process_name = args["process_name"]
                    .as_str()
                    .ok_or_else(|| "missing process_name".to_string())?;
                let control_name = args["control_name"]
                    .as_str()
                    .ok_or_else(|| "missing control_name".to_string())?;
                let action = args["action"]
                    .as_str()
                    .ok_or_else(|| "missing action".to_string())?;
                let binding = parse_control_binding(&args)?;
                if binding.hwnd_hex.is_none()
                    || binding.pid.is_none()
                    || binding.window_title.is_none()
                    || binding.control_type.is_none()
                {
                    return Err("缺少强制观察绑定快照（hwnd/pid/window_title/control_type），请先探测控件后再生成审批卡".into());
                }
                self.finish_computer_use(
                    format!("桌面操控 · {action} {control_name}"),
                    ComputerUseEngine::operate_ui_control_bound(
                        process_name,
                        control_name,
                        action,
                        &binding,
                    ),
                )
            }
            "cu_manage_window" => {
                let process_name = args["process_name"]
                    .as_str()
                    .ok_or_else(|| "missing process_name".to_string())?;
                let action = args["action"]
                    .as_str()
                    .ok_or_else(|| "missing action".to_string())?;
                let binding = parse_window_binding(&args)?;
                if binding.hwnd_hex.is_none() || binding.pid.is_none() {
                    return Err("缺少强制窗口观察绑定快照（hwnd/pid），请先观测桌面窗口后再生成审批卡".into());
                }
                self.finish_computer_use(
                    format!("桌面操控 · 窗口 {action}"),
                    ComputerUseEngine::manage_window_bound(process_name, action, &binding),
                )
            }
            other => Err(format!("unsupported approved write tool: {other}")),
        }
    }
}

pub fn find_ui() -> AppResult<PathBuf> {
    let ui = if cfg!(windows) {
        "jarvis-ui.exe"
    } else {
        "jarvis-ui"
    };
    let executable = env::current_exe()?;
    let mut candidates = Vec::new();
    if let Some(parent) = executable.parent() {
        candidates.push(parent.join(ui));
        if parent.file_name().is_some_and(|name| name == "deps") {
            if let Some(profile) = parent.parent() {
                candidates.push(profile.join(ui));
            }
        }
    }

    let mut target_dirs = Vec::new();
    if let Some(target) = env::var_os("CARGO_TARGET_DIR") {
        target_dirs.push(PathBuf::from(target));
    }
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) {
        target_dirs.push(root.join("target"));
    }
    for target in target_dirs {
        for profile in ["debug", "release"] {
            candidates.push(target.join(profile).join(ui));
            candidates.push(target.join("x86_64-pc-windows-gnu").join(profile).join(ui));
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| format!("{ui} was not found").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TestDirectory;

    #[test]
    fn cleanup_ledger_and_summary_distinguish_moved_and_released_bytes() {
        let dir = TestDirectory::new().unwrap();
        let dispatcher = Dispatcher::new(dir.0.clone(), "clean-ledger".into(), true).unwrap();
        for mode in [
            CleanDeleteMode::DryRun,
            CleanDeleteMode::RecycleBin,
            CleanDeleteMode::Permanent,
        ] {
            let req = CleanExecuteRequest {
                scan_id: Some("scan".into()),
                category_ids: vec!["cache".into()],
                extra_paths: vec![],
                mode,
            };
            let result = CleanExecuteResult {
                mode,
                duration_ms: 0,
                total_deleted_files: 2,
                total_freed_bytes: 123,
                total_skipped_files: 1,
                outcomes: vec![],
            };
            let summary = dispatcher.record_cleanup("深度清理", &req, &result);
            assert!(summary.message.contains("123 字节"));
            assert_eq!(
                summary.message.contains("释放"),
                mode == CleanDeleteMode::Permanent
            );
            if mode == CleanDeleteMode::DryRun {
                assert!(summary.ledger_entry_id.is_none());
                assert!(summary.message.contains("预演"));
                continue;
            }
            if mode == CleanDeleteMode::RecycleBin {
                assert!(summary.message.contains("已移入"));
                assert!(!summary.message.contains("删除"));
            }
            let entry = dispatcher
                .ledger
                .get_entry(&summary.ledger_entry_id.unwrap())
                .unwrap();
            assert_eq!(entry.applied_value, summary.message);
        }
        assert_eq!(dispatcher.ledger.snapshot().entries.len(), 2);
    }

    #[test]
    fn registry_backup_is_json_and_reversible_in_ledger() {
        let dir = TestDirectory::new().unwrap();
        let dispatcher = Dispatcher::new(dir.0.clone(), "backup-test".into(), true).unwrap();
        let json = serde_json::json!({
            "hive":"HKCU", "path":r"Software\CleanerFixture", "value_name":null,
            "tree":{"values":{"":{"kind":3,"bytes":[0,255,0]}},"children":{}}
        });
        let backup = serde_json::from_value(json.clone()).unwrap();
        let id = dispatcher.record_registry_backup(&backup).unwrap();
        let entry = dispatcher.ledger.get_entry(&id).unwrap();
        assert_eq!(entry.category, LedgerCategory::Registry);
        assert_eq!(entry.target, r"cleaner_reg:HKCU:Software\CleanerFixture");
        assert!(entry.reversible && !entry.auto_restore_on_crash);
        let stored: serde_json::Value =
            serde_json::from_str(entry.previous_value.as_deref().unwrap()).unwrap();
        assert_eq!(stored, json);
    }

    #[test]
    fn deep_cleaner_readonly_dispatch() {
        let dir = TestDirectory::new().unwrap();
        let dispatcher = Dispatcher::new(dir.0.clone(), "scan-test".into(), true).unwrap();
        let DaemonResponse::DiskSlim(summary) =
            dispatcher.dispatch(DaemonRequest::GetDiskSlimSummary).unwrap()
        else { panic!("unexpected disk response") };
        assert_eq!(summary.hibernation_enabled, summary.hiberfil_bytes > 0);
        let DaemonResponse::InstalledApps(report) =
            dispatcher.dispatch(DaemonRequest::ListInstalledApps).unwrap()
        else { panic!("unexpected app response") };
        assert!(report.apps.windows(2).all(|apps| {
            apps[0].name.to_lowercase() < apps[1].name.to_lowercase()
        }));
        assert!(matches!(
            dispatcher.dispatch(DaemonRequest::ScanRegistryHygiene).unwrap(),
            DaemonResponse::RegistryHygiene(_)
        ));
        assert!(dispatcher.ledger.snapshot().entries.is_empty());
    }

    #[test]
    fn second_pipe_observes_ai_progress_while_first_waits_for_eof() {
        use jarvis_platform_win::named_pipe::PipeConnection;
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            sync::Arc,
            time::Duration,
        };
        let dir = TestDirectory::new().unwrap();
        let name = format!("jarvis-progress-test-{}", std::process::id());
        let dispatcher = Arc::new(Dispatcher::new(dir.0.clone(), name.clone(), true).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        dispatcher
            .ai
            .update_config(jarvis_protocol::AiConfig {
                base_url: format!("http://{}", listener.local_addr().unwrap()),
                ..Default::default()
            })
            .unwrap();
        let worker = crate::service::start(&name, dispatcher.clone()).unwrap();
        let token = std::fs::read_to_string(dir.0.join("ipc.token")).unwrap();
        let connect = || {
            let mut c = PipeConnection::connect(&name, Duration::from_secs(3)).unwrap();
            c.set_io_timeout(Duration::from_secs(3));
            c
        };
        let send = |c: &mut PipeConnection, request| {
            let envelope = IpcRequestEnvelope {
                id: "progress".into(),
                token: token.clone(),
                request,
            };
            c.write_line(&serde_json::to_vec(&envelope).unwrap())
                .unwrap();
        };
        let receive = |c: &mut PipeConnection| {
            let bytes = c.read_line().unwrap().unwrap();
            serde_json::from_slice::<IpcResponseEnvelope>(&bytes)
                .unwrap()
                .response
                .unwrap()
        };
        let mut first = connect();
        send(
            &mut first,
            DaemonRequest::SendAiMessage {
                prompt: "检查电脑".into(),
                include_system_context: false,
            },
        );
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline, "missing model request");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut reader = BufReader::new(&socket);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut head).unwrap() > 0);
        }
        let len = head
            .to_lowercase()
            .lines()
            .find_map(|s| s.strip_prefix("content-length:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        reader.read_exact(&mut vec![0; len]).unwrap();
        let delta = serde_json::json!({"choices":[{"delta":{"reasoning_content":"实时分析"}}]});
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\n").unwrap();
        let mut second = connect();
        let start = Instant::now();
        loop {
            send(&mut second, DaemonRequest::GetAiProgress);
            let DaemonResponse::AiProgress(p) = receive(&mut second) else {
                panic!("missing progress")
            };
            assert!(p.active);
            if p.thinking_text == "实时分析" {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        }
        let end =
            serde_json::json!({"choices":[{"delta":{"content":"完成"},"finish_reason":"stop"}]});
        write!(socket, "data: {end}\n\n").unwrap();
        drop(socket);
        assert!(
            matches!(receive(&mut first),DaemonResponse::AiReply(r) if r.message.content=="完成")
        );
        send(&mut second, DaemonRequest::GetAiProgress);
        assert!(matches!(receive(&mut second),DaemonResponse::AiProgress(p) if !p.active));
        drop((first, second));
        dispatcher.stop();
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn late_voice_cancel_cannot_release_cleaning() {
        let dir = TestDirectory::new().unwrap();
        let d = Dispatcher::new(dir.0.clone(), "late-cancel".into(), true).unwrap();
        let old = d.begin_activity(CoreActivityState::VoiceListening).unwrap();
        let stale = old.token;
        drop(old);
        let cleaning = d.begin_activity(CoreActivityState::Cleaning).unwrap();
        assert!(cleaning.token > stale);
        assert!(d.dispatch(DaemonRequest::VoiceStartCapture).is_err());
        for token in [None, stale] {
            *d.voice_activity_token.lock().unwrap() = token;
            d.dispatch(DaemonRequest::VoiceCancelCapture).unwrap();
            assert!(d.dispatch(DaemonRequest::VoiceStopAndTranscribe).is_err());
            assert_eq!(d.activity.lock().unwrap().0, CoreActivityState::Cleaning);
            assert!(d.begin_activity(CoreActivityState::Auditing).is_err());
        }
        drop(cleaning);
        let mut voice = d.begin_activity(CoreActivityState::VoiceListening).unwrap();
        *d.voice_activity_token.lock().unwrap() = voice.token.take();
        d.dispatch(DaemonRequest::VoiceCancelCapture).unwrap();
        assert_eq!(d.activity.lock().unwrap().0, CoreActivityState::Idle);
    }

    #[test]
    fn failed_recovery_keeps_session_marker_on_shutdown() {
        let dir = TestDirectory::new().unwrap();
        let ledger = LedgerStore::open(&dir.0).unwrap();
        ledger
            .record_applied(NewLedgerRecord {
                checkpoint_id: None,
                category: LedgerCategory::ComputerUse,
                title: "fixture".into(),
                target: "unsupported".into(),
                previous_value: None,
                applied_value: "value".into(),
                reversible: true,
                auto_restore_on_crash: true,
            })
            .unwrap();
        drop(ledger);
        let d = Dispatcher::new(dir.0.clone(), "failed-recovery".into(), false).unwrap();
        assert_eq!(
            d.ledger
                .snapshot()
                .last_crash_recovery
                .unwrap()
                .failed_count,
            1
        );
        d.mark_clean_shutdown();
        drop(d);
        let reopened = LedgerStore::open(&dir.0).unwrap();
        let retry = reopened
            .run_crash_recovery(|_| Err("still failing".into()))
            .unwrap();
        assert!(retry.had_unclean_shutdown);
        assert_eq!(retry.failed_count, 1);
    }

    #[test]
    fn cleaner_activity_is_visible_exclusive_and_resets() {
        let dir = TestDirectory::new().unwrap();
        let dispatcher = Dispatcher::new(dir.0.clone(), "activity-test".into(), true).unwrap();
        let activity = dispatcher
            .begin_activity(CoreActivityState::Scanning)
            .unwrap();
        assert_eq!(
            dispatcher.activity.lock().unwrap().0,
            CoreActivityState::Scanning
        );
        assert!(dispatcher
            .begin_activity(CoreActivityState::Cleaning)
            .is_err());
        drop(activity);
        assert_eq!(
            dispatcher.activity.lock().unwrap().0,
            CoreActivityState::Idle
        );
    }

    #[test]
    fn daemon_enforces_bound_cu_evidence_gate_and_crash_restart_reconciliation() {
        use jarvis_protocol::AiApprovalStatus;

        let dir = TestDirectory::new().unwrap();
        let d1 = Dispatcher::new(dir.0.clone(), "noca-d1".into(), true).unwrap();

        // 1) Execution boundary rejects unbound Computer Use mutations even if called directly.
        assert!(d1
            .execute_approved(
                "cu_operate_ui_control",
                r#"{"process_name":"SystemSettings.exe","control_name":"游戏模式","action":"toggle"}"#
            )
            .unwrap_err()
            .contains("缺少强制观察绑定快照"));
        assert!(d1
            .execute_approved(
                "cu_manage_window",
                r#"{"process_name":"SystemSettings.exe","action":"minimize"}"#
            )
            .unwrap_err()
            .contains("缺少强制窗口观察绑定快照"));

        // 2) Deterministic post-condition evidence gate in finish_computer_use:
        //    - Unchanged (ok=false) fails without polluting the ledger.
        let unchanged_err = d1
            .finish_computer_use(
                "测试开关".into(),
                Ok(ComputerUseActionOutcome {
                    ok: false,
                    verification: ActionVerification::Unchanged,
                    target: "SystemSettings.exe / 游戏模式".into(),
                    summary: "状态未变化（仍为 Off）".into(),
                    before_state: Some("Off".into()),
                    after_state: Some("Off".into()),
                    evidence: Some("toggle_state unchanged: Off".into()),
                }),
            )
            .unwrap_err();
        assert!(unchanged_err.contains("后置证据核验未通过"));
        assert!(d1.ledger.snapshot().entries.is_empty());

        //    - Uncertain error or unreadable toggle post-state propagates [UNCERTAIN] marker.
        let timeout_err = d1
            .finish_computer_use(
                "测试超时".into(),
                Err(ComputerUseError::Uncertain("UIA 8s 超时".into())),
            )
            .unwrap_err();
        assert!(timeout_err.starts_with(jarvis_ai::UNCERTAIN_OUTCOME_PREFIX));
        assert!(d1.ledger.snapshot().entries.is_empty());

        //    - Verified vs SubmittedUnverified outcomes record truthful badges in Ledger.
        let verified_out = d1
            .finish_computer_use(
                "测试已证实".into(),
                Ok(ComputerUseActionOutcome {
                    ok: true,
                    verification: ActionVerification::Verified,
                    target: "SystemSettings.exe / 游戏模式".into(),
                    summary: "已切换控件状态并核验生效（Off -> On）".into(),
                    before_state: Some("Off".into()),
                    after_state: Some("On".into()),
                    evidence: Some("toggle_state: Off -> On".into()),
                }),
            )
            .unwrap();
        assert!(verified_out.message.starts_with("[后置核验已证实]"));
        let entry = d1
            .ledger
            .get_entry(verified_out.ledger_entry_id.as_deref().unwrap())
            .unwrap();
        assert!(entry.applied_value.contains("[后置核验已证实]"));

        // 3) Create a real Pending approval via offline mode, then restart Dispatcher -> auto-expired!
        let DaemonResponse::AiReply(reply) = d1
            .dispatch(DaemonRequest::SendAiMessage {
                prompt: "切换到专注模式".into(),
                include_system_context: false,
            })
            .unwrap()
        else {
            panic!("expected AiReply");
        };
        assert_eq!(reply.message.approvals[0].status, AiApprovalStatus::Pending);
        drop(d1);

        let d2 = Dispatcher::new(dir.0.clone(), "noca-d2".into(), true).unwrap();
        let DaemonResponse::AiHistory(hist) = d2.dispatch(DaemonRequest::GetAiHistory).unwrap()
        else {
            panic!("expected AiHistory");
        };
        assert_eq!(hist[1].approvals[0].status, AiApprovalStatus::Expired);
        assert!(hist[1].approvals[0]
            .result_message
            .as_deref()
            .unwrap()
            .contains("守护进程已重启"));

        // 4) Read-only scene reconciliation reports truthful current scene verdict.
        let rec_match = d2.reconcile_uncertain("apply_scene_preset", r#"{"preset":"balanced"}"#);
        assert_eq!(rec_match.verdict, ReconcileVerdict::ConfirmedExecuted);
        let rec_diff = d2.reconcile_uncertain("apply_scene_preset", r#"{"preset":"focus"}"#);
        assert_eq!(rec_diff.verdict, ReconcileVerdict::ConfirmedUnchanged);
    }
}
