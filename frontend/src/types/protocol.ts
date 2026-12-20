// Strict 1:1 mirror of `crates/jarvis-protocol/src/lib.rs`.
// Do not diverge field names or enum variants without updating `jarvis-protocol`.

export type ThemeGrade = "obsidian" | "paper";

export type CoreActivityState =
  | "idle"
  | "scanning"
  | "cleaning"
  | "auditing"
  | "tuning"
  | "gaming"
  | "ai_thinking"
  | "voice_listening"
  | "voice_speaking"
  | "alert";

export type CleanDeleteMode = "dry_run" | "recycle_bin" | "permanent";

export type CleanRiskLevel = "safe" | "moderate" | "caution";

export interface EffectsConfig {
  glass_core: boolean;
  ambient_particles: boolean;
  high_freq_telemetry: boolean;
  dynamic_island: boolean;
  command_palette: boolean;
  radial_menu: boolean;
  boot_briefing: boolean;
  ui_sounds: boolean;
  voice_announcer: boolean;
  reduced_motion: boolean;
}

export interface JarvisConfig {
  theme: ThemeGrade;
  effects: EffectsConfig;
  autostart_enabled: boolean;
  telemetry_interval_ms: number;
  default_delete_mode: CleanDeleteMode;
  close_to_tray?: boolean;
}

export interface DiskTelemetry {
  mount_point: string;
  name: string;
  file_system: string;
  total_bytes: number;
  available_bytes: number;
  used_bytes: number;
}

export interface ProcessBrief {
  pid: number;
  name: string;
  cpu_usage_pct: number;
  memory_bytes: number;
}

export interface TelemetrySnapshot {
  timestamp_ms: number;
  cpu_brand: string;
  cpu_usage_pct: number;
  cpu_per_core_pct: number[];
  memory_total_bytes: number;
  memory_used_bytes: number;
  memory_available_bytes: number;
  disks: DiskTelemetry[];
  net_rx_bytes_per_sec: number;
  net_tx_bytes_per_sec: number;
  gpu_name: string;
  gpu_temp_c?: number | null;
  gpu_power_w?: number | null;
  gpu_power_limit_w?: number | null;
  gpu_fan_pct?: number | null;
  gpu_util_pct?: number | null;
  gpu_vram_used_bytes?: number | null;
  gpu_vram_total_bytes?: number | null;
  cpu_temp_c?: number | null;
  sensor_source?: string | null;
  uptime_secs: number;
  process_count: number;
  top_processes: ProcessBrief[];
}

export interface DaemonStatus {
  version: string;
  protocol_version: string;
  pid: number;
  is_elevated: boolean;
  autostart_task_installed: boolean;
  in_blocking_job: boolean;
  pipe_name: string;
  uptime_secs: number;
  active_state: CoreActivityState;
  platform?: string;
}

export interface CleanItemPreview {
  path: string;
  size_bytes: number;
  modified_epoch_secs: number;
}

export interface CleanCategorySummary {
  id: string;
  name: string;
  group: string;
  description: string;
  risk: CleanRiskLevel;
  default_selected: boolean;
  file_count: number;
  total_bytes: number;
  skipped_reparse_count: number;
  matched_roots: string[];
  top_items: CleanItemPreview[];
}

export interface CleanScanResult {
  scan_id: string;
  duration_ms: number;
  total_files: number;
  total_bytes: number;
  categories: CleanCategorySummary[];
}

export interface LargeFileEntry {
  path: string;
  size_bytes: number;
  extension: string;
  modified_epoch_secs: number;
}

export interface LargeFileScanResult {
  root_path: string;
  duration_ms: number;
  scanned_files: number;
  entries: LargeFileEntry[];
}

export interface CleanExecuteRequest {
  scan_id?: string | null;
  category_ids: string[];
  extra_paths: string[];
  mode: CleanDeleteMode;
}

export interface CleanCategoryOutcome {
  category_id: string;
  deleted_files: number;
  freed_bytes: number;
  skipped_files: number;
  errors: string[];
}

export interface CleanExecuteResult {
  mode: CleanDeleteMode;
  duration_ms: number;
  total_deleted_files: number;
  total_freed_bytes: number;
  total_skipped_files: number;
  outcomes: CleanCategoryOutcome[];
}

export const DEFAULT_EFFECTS_CONFIG: EffectsConfig = {
  glass_core: true,
  ambient_particles: true,
  high_freq_telemetry: true,
  dynamic_island: true,
  command_palette: true,
  radial_menu: true,
  boot_briefing: true,
  ui_sounds: true,
  voice_announcer: false,
  reduced_motion: false,
};

export const DEFAULT_JARVIS_CONFIG: JarvisConfig = {
  theme: "obsidian",
  effects: DEFAULT_EFFECTS_CONFIG,
  autostart_enabled: false,
  telemetry_interval_ms: 1000,
  default_delete_mode: "recycle_bin",
};

export const DAEMON_PIPE_NAME = "\\\\.\\pipe\\jarvis-daemon-v1";
export const AUTOSTART_TASK_NAME = "JarvisAuto";
export const PROTOCOL_VERSION = "1.0.0";

export type LedgerCategory =
  | "registry"
  | "power_plan"
  | "service"
  | "startup_item"
  | "memory"
  | "process"
  | "cleaner"
  | "scene_preset"
  | "game_session"
  | "gpu_preference"
  | "computer_use";

export type LedgerStatus = "pending" | "applied" | "rolled_back" | "failed";

export interface LedgerEntry {
  id: string;
  checkpoint_id: string | null;
  timestamp_ms: number;
  session_id: string;
  category: LedgerCategory;
  title: string;
  target: string;
  previous_value: string | null;
  applied_value: string;
  reversible: boolean;
  auto_restore_on_crash: boolean;
  status: LedgerStatus;
  error: string | null;
}

export interface LedgerCheckpoint {
  id: string;
  name: string;
  created_at_ms: number;
  entry_ids: string[];
  rolled_back: boolean;
}

export interface CrashRecoveryReport {
  had_unclean_shutdown: boolean;
  previous_session_id: string | null;
  recovered_count: number;
  failed_count: number;
  messages: string[];
}

export interface LedgerSnapshot {
  session_id: string;
  entries: LedgerEntry[];
  checkpoints: LedgerCheckpoint[];
  last_crash_recovery: CrashRecoveryReport | null;
}

export interface RollbackOutcome {
  rolled_back_ids: string[];
  skipped_ids: string[];
  errors: string[];
}

export type AuditDomain =
  | "platform_cpu"
  | "memory"
  | "display_gpu"
  | "storage"
  | "network"
  | "startup_health";

export type AuditSeverity = "ok" | "info" | "warn" | "critical";

export interface AuditFinding {
  id: string;
  domain: AuditDomain;
  title: string;
  severity: AuditSeverity;
  summary: string;
  evidence: string;
  current_value: string;
  recommended_value: string;
  fixable: boolean;
  fix_action_id: string | null;
  requires_admin: boolean;
  requires_reboot: boolean;
}

export interface AuditReport {
  report_id: string;
  timestamp_ms: number;
  duration_ms: number;
  health_score: number;
  ok_count: number;
  info_count: number;
  warn_count: number;
  critical_count: number;
  findings: AuditFinding[];
}

export interface AuditFixResult {
  action_id: string;
  applied: boolean;
  ledger_entry_id: string | null;
  requires_reboot: boolean;
  message: string;
}

export interface PowerPlanInfo {
  guid: string;
  name: string;
  active: boolean;
}

export interface StartupItemEntry {
  id: string;
  name: string;
  command: string;
  location: string;
  enabled: boolean;
  requires_admin: boolean;
}

export interface GovernableProcess {
  pid: number;
  name: string;
  memory_bytes: number;
  cpu_usage_pct: number;
  protected: boolean;
  protection_reason: string | null;
  suppressed: boolean;
}

export type ScenePresetId = "balanced" | "focus" | "performance" | "quiet";

export interface TunerSnapshot {
  power_plans: PowerPlanInfo[];
  active_scene: ScenePresetId;
  startup_items: StartupItemEntry[];
  processes: GovernableProcess[];
  suppressed_pids: number[];
  memory_available_bytes: number;
  memory_total_bytes: number;
  protected_rule_count: number;
}

export interface MemoryPurgeResult {
  before_available_bytes: number;
  after_available_bytes: number;
  reclaimed_bytes: number;
  trimmed_processes: number;
  standby_purged: boolean;
  note: string;
  ledger_entry_id: string | null;
}

export interface TunerActionResult {
  ok: boolean;
  message: string;
  ledger_entry_id: string | null;
  checkpoint_id: string | null;
}

export type AiProviderKind = "open_ai_compatible" | "anthropic" | "minimax";
export type VoiceSttMode = "cloud_api" | "local_command" | "browser_speech";
export type VoiceTtsMode = "cloud_api" | "local_sapi" | "browser_speech";
export type AiRole = "user" | "assistant" | "system";
export type AiApprovalStatus =
  | "pending"
  | "approved"
  | "rejected"
  | "executed"
  | "failed"
  | "uncertain"
  | "expired";

export interface AiConfig {
  provider: AiProviderKind;
  base_url: string;
  api_key: string;
  model: string;
  system_prompt: string;
  temperature_pct: number;
  stt_mode: VoiceSttMode;
  stt_base_url: string;
  stt_api_key: string;
  stt_model: string;
  local_stt_command: string;
  tts_mode: VoiceTtsMode;
  tts_base_url: string;
  tts_api_key: string;
  tts_model: string;
  tts_voice: string;
}

export interface AiToolTrace {
  tool_name: string;
  summary: string;
  duration_ms: number;
  ok: boolean;
}

export interface AiPendingApproval {
  id: string;
  tool_name: string;
  title: string;
  description: string;
  risk: CleanRiskLevel;
  reversible: boolean;
  arguments_json: string;
  status: AiApprovalStatus;
  result_message: string | null;
  ledger_entry_id: string | null;
  created_at_ms?: number;
  expires_at_ms?: number | null;
}

export interface AiChatMessage {
  id: string;
  role: AiRole;
  content: string;
  timestamp_ms: number;
  tool_traces: AiToolTrace[];
  approvals: AiPendingApproval[];
  thinking?: string | null;
  thinking_ms?: number | null;
}

export interface AiChatResponse {
  message: AiChatMessage;
  used_fallback: boolean;
  provider_note: string;
}

export interface AiLiveProgress {
  active: boolean;
  started_at_ms: number;
  elapsed_ms: number;
  phase: string;
  active_tool: string | null;
  tool_traces: AiToolTrace[];
  thinking_text: string;
  draft_text: string;
}

export interface AiTestResult {
  ok: boolean;
  latency_ms: number;
  model: string;
  message: string;
}

export interface VoiceCaptureState {
  recording: boolean;
  duration_ms: number;
  rms_level: number;
  device_name: string;
}

export interface VoiceTranscribeResult {
  text: string;
  raw_text: string;
  mode_used: VoiceSttMode;
  duration_ms: number;
  hotwords_applied: number;
}

export interface VoiceSpeakResult {
  mode_used: VoiceTtsMode;
  polished_text: string;
  sentences: string[];
  audio_base64: string | null;
  audio_mime: string | null;
  spoken_locally: boolean;
  note: string;
}

export const DEFAULT_AI_CONFIG: AiConfig = {
  provider: "open_ai_compatible",
  base_url: "https://api.openai.com/v1",
  api_key: "",
  model: "gpt-4o-mini",
  system_prompt:
    "你是 Jarvis（贾维斯），运行在本机 Windows 上的独立个人系统优化与诊断中枢。回答简洁精准，优先基于实测硬件、体检与清理数据给出建议；任何修改系统或删除文件的操作必须发起审批卡片等待用户确认。",
  temperature_pct: 30,
  stt_mode: "cloud_api",
  stt_base_url: "https://api.openai.com/v1",
  stt_api_key: "",
  stt_model: "whisper-1",
  local_stt_command: "",
  tts_mode: "local_sapi",
  tts_base_url: "https://api.minimaxi.com/v1",
  tts_api_key: "",
  tts_model: "speech-2.8-turbo",
  tts_voice: "male-qn-qingse",
};

export type CpuCoreKind = "performance" | "efficiency" | "unified";
export type CpuAffinityPolicy =
  | "all_cores"
  | "physical_no_smt"
  | "p_cores_only"
  | "primary_ccd_only"
  | "custom_mask";
export type GameGuardMode = "smart" | "competitive";

export interface LogicalCpuInfo {
  logical_id: number;
  physical_core_id: number;
  ccd_index: number;
  is_smt_sibling: boolean;
  efficiency_class: number;
  kind: CpuCoreKind;
}

export interface CpuTopologyInfo {
  brand: string;
  logical_count: number;
  physical_count: number;
  ccd_count: number;
  has_hybrid_cores: boolean;
  cores: LogicalCpuInfo[];
}

export interface GpuPolicySummary {
  adapter_name: string;
  vendor: string;
  driver_version: string;
  hags_enabled: boolean | null;
  mpo_disabled: boolean | null;
  game_dvr_disabled: boolean | null;
  shader_cache_dirs: string[];
}

export interface GameProfile {
  id: string;
  name: string;
  exe_name: string;
  exe_path: string;
  source: string;
  enabled: boolean;
  cpu_policy: CpuAffinityPolicy;
  custom_core_mask: number | null;
  priority_boost: boolean;
  suppress_background: boolean;
  gpu_high_perf: boolean;
  disable_fso: boolean;
  power_plan_boost: boolean;
}

export interface ProtectedRuleEntry {
  pattern: string;
  group: string;
  label: string;
  user_added: boolean;
}

export interface ActiveGameSession {
  game_id: string;
  game_name: string;
  exe_name: string;
  pid: number;
  started_at_ms: number;
  applied_mask: number;
  applied_cpu_policy: CpuAffinityPolicy;
  suppressed_count: number;
  suppressed_pids: number[];
  checkpoint_id: string | null;
  power_boosted: boolean;
}

export interface GameGuardSnapshot {
  guard_enabled: boolean;
  mode: GameGuardMode;
  exit_grace_secs: number;
  topology: CpuTopologyInfo;
  gpu: GpuPolicySummary;
  library: GameProfile[];
  active_session: ActiveGameSession | null;
  anticheat_rules: ProtectedRuleEntry[];
  peripheral_rules: ProtectedRuleEntry[];
  user_whitelist: string[];
  last_event: string | null;
}

export interface GameScanReport {
  scanned_sources: string[];
  discovered_count: number;
  added_count: number;
  total_library_count: number;
}

export interface GameActionResult {
  ok: boolean;
  message: string;
  ledger_entry_id: string | null;
  checkpoint_id: string | null;
}

export interface CrashSourceStatus {
  source: string;
  status: string;
  detail: string;
}

export interface CrashModuleCandidate {
  name: string;
  base_hex: string | null;
  size_bytes: number | null;
  version: string | null;
  likely_culprit: boolean;
  note: string | null;
}

export interface CrashHypothesis {
  title: string;
  confidence: string;
  summary: string;
  evidence: string[];
  counterevidence: string[];
  recommended_steps: string[];
}

export interface CrashLedgerLink {
  entry_id: string;
  title: string;
  category: LedgerCategory;
  window_label: string;
  still_active: boolean;
  reversible: boolean;
  note: string;
}

export interface CrashIncident {
  id: string;
  kind: string;
  occurred_at_ms: number;
  time_range_label: string;
  severity: string;
  code_hex: string | null;
  code_name: string | null;
  params_hex: string[];
  source_channel: string;
  provider: string;
  event_id: number | null;
  dump_path: string | null;
  build_version: string | null;
  summary: string;
  modules: CrashModuleCandidate[];
  hypotheses: CrashHypothesis[];
  ledger_links: CrashLedgerLink[];
}

export interface CrashAnalysisReport {
  generated_at_ms: number;
  duration_ms: number;
  lookback_days: number;
  is_elevated: boolean;
  minidump_dir: string;
  minidump_files_found: number;
  sources: CrashSourceStatus[];
  incidents: CrashIncident[];
  summary_headline: string;
}

export interface DiskSlimSummary {
  total_bytes?: number;
  available_bytes?: number;
  hiberfil_bytes: number;
  pagefile_bytes: number;
  winsxs_bytes: number;
  downloads_installers_bytes: number;
  downloads_installers_count: number;
  hibernation_enabled: boolean;
}

export type RegistryHygieneCategory =
  | "orphaned_uninstall"
  | "broken_startup_run"
  | "stale_app_paths";

export interface RegistryHygieneEntry {
  id: string;
  category: RegistryHygieneCategory;
  hive: string;
  key_path: string;
  value_name: string | null;
  display_name: string;
  missing_target: string;
  reason: string;
  requires_admin: boolean;
  risk: CleanRiskLevel;
}

export interface RegistryHygieneReport {
  generated_at_ms: number;
  duration_ms: number;
  entries: RegistryHygieneEntry[];
}

export interface RegistryCleanResult {
  cleaned_count: number;
  skipped_count: number;
  ledger_entry_ids: string[];
  errors: string[];
}

export interface InstalledAppEntry {
  id: string;
  name: string;
  publisher: string;
  version: string;
  install_location: string;
  estimated_size_kb: number;
  uninstall_string: string;
  quiet_uninstall_string: string;
  registry_hive: string;
  registry_key: string;
  is_protected: boolean;
  protected_reason: string | null;
}

export interface InstalledAppsReport {
  generated_at_ms: number;
  duration_ms: number;
  apps: InstalledAppEntry[];
}

export interface AppLeftoverItem {
  kind: "file" | "dir" | "registry" | string;
  path: string;
  size_bytes: number;
  reason: string;
  requires_admin: boolean;
}

export interface AppLeftoverReport {
  app_id: string;
  app_name: string;
  duration_ms: number;
  items: AppLeftoverItem[];
  total_file_bytes: number;
}

export interface AppLeftoverCleanResult {
  deleted_files: number;
  deleted_dirs: number;
  deleted_registry_keys: number;
  freed_bytes: number;
  skipped_count: number;
  ledger_entry_ids: string[];
  errors: string[];
}

export type DaemonRequest =
  | { type: "ping" }
  | { type: "get_status" }
  | { type: "get_config" }
  | { type: "update_config"; payload: JarvisConfig }
  | { type: "get_telemetry" }
  | { type: "scan_cleaner" }
  | {
      type: "scan_large_files";
      payload: {
        root_path: string;
        min_size_mb: number;
        limit: number;
      };
    }
  | { type: "execute_clean"; payload: CleanExecuteRequest }
  | { type: "install_autostart_task" }
  | { type: "uninstall_autostart_task" }
  | { type: "launch_ui" }
  | { type: "shutdown_daemon" }
  | { type: "run_audit" }
  | { type: "apply_audit_fix"; payload: { action_id: string } }
  | { type: "get_tuner_state" }
  | { type: "set_power_plan"; payload: { guid: string } }
  | { type: "purge_memory"; payload: { include_standby: boolean } }
  | { type: "set_startup_item_enabled"; payload: { id: string; enabled: boolean } }
  | { type: "set_process_suppressed"; payload: { pid: number; suppressed: boolean } }
  | { type: "apply_scene_preset"; payload: { preset: ScenePresetId } }
  | { type: "get_ledger" }
  | { type: "rollback_ledger_entry"; payload: { entry_id: string } }
  | { type: "rollback_checkpoint"; payload: { checkpoint_id: string } }
  | { type: "get_ai_config" }
  | { type: "update_ai_config"; payload: AiConfig }
  | { type: "test_ai_connection" }
  | { type: "get_ai_history" }
  | { type: "get_ai_progress" }
  | { type: "clear_ai_history" }
  | {
      type: "send_ai_message";
      payload: { prompt: string; include_system_context: boolean };
    }
  | {
      type: "resolve_ai_approval";
      payload: { approval_id: string; approve: boolean };
    }
  | { type: "voice_start_capture" }
  | { type: "voice_stop_and_transcribe" }
  | { type: "voice_cancel_capture" }
  | { type: "voice_transcribe_audio"; payload: { wav_base64: string } }
  | { type: "voice_speak"; payload: { text: string } }
  | { type: "get_game_state" }
  | {
      type: "set_game_guard";
      payload: { enabled: boolean; mode: GameGuardMode; exit_grace_secs: number };
    }
  | { type: "scan_game_library" }
  | { type: "upsert_game_profile"; payload: GameProfile }
  | { type: "remove_game_profile"; payload: { id: string } }
  | { type: "apply_game_gpu_policy"; payload: { game_id: string } }
  | { type: "add_game_whitelist"; payload: { process_name: string } }
  | { type: "remove_game_whitelist"; payload: { process_name: string } }
  | { type: "poll_game_guard_now" }
  | { type: "restore_game_session" }
  | {
      type: "analyze_crashes";
      payload: { lookback_days: number; custom_dump_path: string | null };
    }
  | { type: "relaunch_elevated" }
  | { type: "get_disk_slim_summary" }
  | { type: "scan_registry_hygiene" }
  | { type: "clean_registry_entries"; payload: { entry_ids: string[] } }
  | { type: "list_installed_apps" }
  | { type: "launch_app_uninstaller"; payload: { app_id: string } }
  | { type: "scan_app_leftovers"; payload: { app_id: string } }
  | {
      type: "clean_app_leftovers";
      payload: {
        app_name: string;
        file_paths: string[];
        registry_keys: string[];
        delete_mode: CleanDeleteMode;
      };
    };

export type DaemonResponse =
  | { type: "pong"; payload: { timestamp_ms: number } }
  | { type: "status"; payload: DaemonStatus }
  | { type: "config"; payload: JarvisConfig }
  | { type: "telemetry"; payload: TelemetrySnapshot }
  | { type: "clean_scan"; payload: CleanScanResult }
  | { type: "large_files"; payload: LargeFileScanResult }
  | { type: "clean_result"; payload: CleanExecuteResult }
  | { type: "ack"; payload: { message: string } }
  | { type: "audit_report"; payload: AuditReport }
  | { type: "audit_fix"; payload: AuditFixResult }
  | { type: "tuner_state"; payload: TunerSnapshot }
  | { type: "memory_purge"; payload: MemoryPurgeResult }
  | { type: "tuner_action"; payload: TunerActionResult }
  | { type: "ledger"; payload: LedgerSnapshot }
  | { type: "rollback"; payload: RollbackOutcome }
  | { type: "ai_config"; payload: AiConfig }
  | { type: "ai_test"; payload: AiTestResult }
  | { type: "ai_history"; payload: AiChatMessage[] }
  | { type: "ai_progress"; payload: AiLiveProgress }
  | { type: "ai_reply"; payload: AiChatResponse }
  | { type: "ai_approval_resolved"; payload: AiPendingApproval }
  | { type: "voice_capture"; payload: VoiceCaptureState }
  | { type: "voice_transcript"; payload: VoiceTranscribeResult }
  | { type: "voice_speech"; payload: VoiceSpeakResult }
  | { type: "game_state"; payload: GameGuardSnapshot }
  | { type: "game_scan"; payload: GameScanReport }
  | { type: "game_action"; payload: GameActionResult }
  | { type: "crash_report"; payload: CrashAnalysisReport }
  | { type: "disk_slim"; payload: DiskSlimSummary }
  | { type: "registry_hygiene"; payload: RegistryHygieneReport }
  | { type: "registry_clean"; payload: RegistryCleanResult }
  | { type: "installed_apps"; payload: InstalledAppsReport }
  | { type: "app_leftovers"; payload: AppLeftoverReport }
  | { type: "app_leftover_clean"; payload: AppLeftoverCleanResult };

export interface IpcRequestEnvelope {
  id: string;
  token: string;
  request: DaemonRequest;
}

export interface IpcResponseEnvelope {
  id: string;
  ok: boolean;
  response: DaemonResponse | null;
  error: string | null;
}
