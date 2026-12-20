use serde::{Deserialize, Serialize};

/// Named Pipe path for local communication between `jarvis-ui` (unelevated)
/// and `jarvis-daemon` (elevated or headless).
pub const DAEMON_PIPE_NAME: &str = r"\\.\pipe\jarvis-daemon-v1";
pub const DAEMON_MUTEX_NAME: &str = r"Global\Jarvis_Daemon_Mutex";
pub const DAEMON_SHOW_EVENT_NAME: &str = r"Global\Jarvis_ShowPanel";
pub const AUTOSTART_TASK_NAME: &str = "JarvisAuto";
pub const PROTOCOL_VERSION: &str = "1.0.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ThemeGrade {
    #[default]
    #[serde(alias = "dim")]
    Obsidian,
    Paper,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CoreActivityState {
    #[default]
    Idle,
    Scanning,
    Cleaning,
    Auditing,
    Tuning,
    Gaming,
    AiThinking,
    VoiceListening,
    VoiceSpeaking,
    Alert,
}


/// Every visual and sensory effect can be toggled independently by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectsConfig {
    /// 3D WebGL2 Mobius Glass Core (unmounts WebGL context when false -> 0 GPU usage)
    pub glass_core: bool,
    /// Dot-matrix grid, optical vignette, and ambient glow particles
    pub ambient_particles: bool,
    /// High-frequency side telemetry updates (when false, drops to low-power polling)
    pub high_freq_telemetry: bool,
    /// Top dynamic island status pill
    pub dynamic_island: bool,
    /// Ctrl+Shift+K command palette shortcut and overlay
    pub command_palette: bool,
    /// Alt+Q quick radial wheel menu
    pub radial_menu: bool,
    /// Startup tactical briefing animation
    pub boot_briefing: bool,
    /// Web Audio synthesized micro-interaction sound effects
    pub ui_sounds: bool,
    /// Voice briefing/announcement toggle (Phase 3 ready)
    pub voice_announcer: bool,
    /// Global reduced motion / low-power mode
    pub reduced_motion: bool,
}

impl Default for EffectsConfig {
    fn default() -> Self {
        Self {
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CleanDeleteMode {
    DryRun,
    #[default]
    RecycleBin,
    Permanent,
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JarvisConfig {
    pub theme: ThemeGrade,
    pub effects: EffectsConfig,
    pub autostart_enabled: bool,
    pub telemetry_interval_ms: u64,
    pub default_delete_mode: CleanDeleteMode,
    #[serde(default)]
    pub close_to_tray: bool,
}

impl Default for JarvisConfig {
    fn default() -> Self {
        Self {
            theme: ThemeGrade::Obsidian,
            effects: EffectsConfig::default(),
            autostart_enabled: false,
            telemetry_interval_ms: 1000,
            default_delete_mode: CleanDeleteMode::RecycleBin,
            close_to_tray: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskTelemetry {
    pub mount_point: String,
    pub name: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessBrief {
    pub pid: u32,
    pub name: String,
    pub cpu_usage_pct: f32,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub timestamp_ms: u64,
    pub cpu_brand: String,
    pub cpu_usage_pct: f32,
    pub cpu_per_core_pct: Vec<f32>,
    pub memory_total_bytes: u64,
    pub memory_used_bytes: u64,
    pub memory_available_bytes: u64,
    pub disks: Vec<DiskTelemetry>,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
    pub gpu_name: String,
    pub uptime_secs: u64,
    pub process_count: usize,
    pub top_processes: Vec<ProcessBrief>,
    #[serde(default)]
    pub gpu_temp_c: Option<f32>,
    #[serde(default)]
    pub gpu_power_w: Option<f32>,
    #[serde(default)]
    pub gpu_power_limit_w: Option<f32>,
    #[serde(default)]
    pub gpu_fan_pct: Option<u32>,
    #[serde(default)]
    pub gpu_util_pct: Option<u32>,
    #[serde(default)]
    pub gpu_vram_used_bytes: Option<u64>,
    #[serde(default)]
    pub gpu_vram_total_bytes: Option<u64>,
    #[serde(default)]
    pub cpu_temp_c: Option<f32>,
    #[serde(default)]
    pub sensor_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub version: String,
    pub protocol_version: String,
    pub pid: u32,
    pub is_elevated: bool,
    pub autostart_task_installed: bool,
    pub in_blocking_job: bool,
    pub pipe_name: String,
    pub uptime_secs: u64,
    pub active_state: CoreActivityState,
    #[serde(default)]
    pub platform: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanRiskLevel {
    Safe,
    Moderate,
    Caution,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanItemPreview {
    pub path: String,
    pub size_bytes: u64,
    pub modified_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanCategorySummary {
    pub id: String,
    pub name: String,
    pub group: String,
    pub description: String,
    pub risk: CleanRiskLevel,
    pub default_selected: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub skipped_reparse_count: u64,
    pub matched_roots: Vec<String>,
    pub top_items: Vec<CleanItemPreview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanScanResult {
    pub scan_id: String,
    pub duration_ms: u64,
    pub total_files: u64,
    pub total_bytes: u64,
    pub categories: Vec<CleanCategorySummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargeFileEntry {
    pub path: String,
    pub size_bytes: u64,
    pub extension: String,
    pub modified_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargeFileScanResult {
    pub root_path: String,
    pub duration_ms: u64,
    pub scanned_files: u64,
    pub entries: Vec<LargeFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanExecuteRequest {
    #[serde(default)]
    pub scan_id: Option<String>,
    pub category_ids: Vec<String>,
    pub extra_paths: Vec<String>,
    pub mode: CleanDeleteMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanCategoryOutcome {
    pub category_id: String,
    pub deleted_files: u64,
    pub freed_bytes: u64,
    pub skipped_files: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanExecuteResult {
    pub mode: CleanDeleteMode,
    pub duration_ms: u64,
    pub total_deleted_files: u64,
    pub total_freed_bytes: u64,
    pub total_skipped_files: u64,
    pub outcomes: Vec<CleanCategoryOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerCategory {
    Registry,
    PowerPlan,
    Service,
    StartupItem,
    Memory,
    Process,
    Cleaner,
    ScenePreset,
    GameSession,
    GpuPreference,
    ComputerUse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerStatus {
    Pending,
    Applied,
    RolledBack,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: String,
    pub checkpoint_id: Option<String>,
    pub timestamp_ms: u64,
    pub session_id: String,
    pub category: LedgerCategory,
    pub title: String,
    pub target: String,
    pub previous_value: Option<String>,
    pub applied_value: String,
    pub reversible: bool,
    pub auto_restore_on_crash: bool,
    pub status: LedgerStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerCheckpoint {
    pub id: String,
    pub name: String,
    pub created_at_ms: u64,
    pub entry_ids: Vec<String>,
    pub rolled_back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashRecoveryReport {
    pub had_unclean_shutdown: bool,
    pub previous_session_id: Option<String>,
    pub recovered_count: usize,
    pub failed_count: usize,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub session_id: String,
    pub entries: Vec<LedgerEntry>,
    pub checkpoints: Vec<LedgerCheckpoint>,
    pub last_crash_recovery: Option<CrashRecoveryReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub rolled_back_ids: Vec<String>,
    pub skipped_ids: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDomain {
    PlatformCpu,
    Memory,
    DisplayGpu,
    Storage,
    Network,
    StartupHealth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverity {
    Ok,
    Info,
    Warn,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFinding {
    pub id: String,
    pub domain: AuditDomain,
    pub title: String,
    pub severity: AuditSeverity,
    pub summary: String,
    pub evidence: String,
    pub current_value: String,
    pub recommended_value: String,
    pub fixable: bool,
    pub fix_action_id: Option<String>,
    pub requires_admin: bool,
    pub requires_reboot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    pub report_id: String,
    pub timestamp_ms: u64,
    pub duration_ms: u64,
    pub health_score: u8,
    pub ok_count: usize,
    pub info_count: usize,
    pub warn_count: usize,
    pub critical_count: usize,
    pub findings: Vec<AuditFinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFixResult {
    pub action_id: String,
    pub applied: bool,
    pub ledger_entry_id: Option<String>,
    pub requires_reboot: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerPlanInfo {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupItemEntry {
    pub id: String,
    pub name: String,
    pub command: String,
    pub location: String,
    pub enabled: bool,
    pub requires_admin: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GovernableProcess {
    pub pid: u32,
    pub name: String,
    pub memory_bytes: u64,
    pub cpu_usage_pct: f32,
    pub protected: bool,
    pub protection_reason: Option<String>,
    pub suppressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ScenePresetId {
    #[default]
    Balanced,
    Focus,
    Performance,
    Quiet,
}


#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TunerSnapshot {
    pub power_plans: Vec<PowerPlanInfo>,
    pub active_scene: ScenePresetId,
    pub startup_items: Vec<StartupItemEntry>,
    pub processes: Vec<GovernableProcess>,
    pub suppressed_pids: Vec<u32>,
    pub memory_available_bytes: u64,
    pub memory_total_bytes: u64,
    pub protected_rule_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryPurgeResult {
    pub before_available_bytes: u64,
    pub after_available_bytes: u64,
    pub reclaimed_bytes: u64,
    pub trimmed_processes: usize,
    pub standby_purged: bool,
    pub note: String,
    pub ledger_entry_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunerActionResult {
    pub ok: bool,
    pub message: String,
    pub ledger_entry_id: Option<String>,
    pub checkpoint_id: Option<String>,
}

// ── Phase 3: Standalone AI Brain & Dual-Path Voice ───────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum AiProviderKind {
    #[default]
    OpenAiCompatible,
    Anthropic,
    Minimax,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum VoiceSttMode {
    #[default]
    CloudApi,
    LocalCommand,
    BrowserSpeech,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum VoiceTtsMode {
    CloudApi,
    #[default]
    LocalSapi,
    BrowserSpeech,
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiConfig {
    pub provider: AiProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub temperature_pct: u8,
    pub stt_mode: VoiceSttMode,
    pub stt_base_url: String,
    pub stt_api_key: String,
    pub stt_model: String,
    pub local_stt_command: String,
    pub tts_mode: VoiceTtsMode,
    pub tts_base_url: String,
    pub tts_api_key: String,
    pub tts_model: String,
    pub tts_voice: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: AiProviderKind::OpenAiCompatible,
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "gpt-4o-mini".into(),
            system_prompt: if cfg!(target_os = "macos") {
                "你是 Jarvis（贾维斯），运行在本机 macOS 上的独立个人系统优化与诊断中枢。回答简洁精准，优先基于实测硬件、体检与清理数据给出建议；任何修改系统或删除文件的操作必须发起审批卡片等待用户确认。".into()
            } else {
                "你是 Jarvis（贾维斯），运行在本机 Windows 上的独立个人系统优化与诊断中枢。回答简洁精准，优先基于实测硬件、体检与清理数据给出建议；任何修改系统或删除文件的操作必须发起审批卡片等待用户确认。".into()
            },
            temperature_pct: 30,
            stt_mode: VoiceSttMode::CloudApi,
            stt_base_url: "https://api.openai.com/v1".into(),
            stt_api_key: String::new(),
            stt_model: "whisper-1".into(),
            local_stt_command: String::new(),
            tts_mode: VoiceTtsMode::LocalSapi,
            tts_base_url: "https://api.minimaxi.com/v1".into(),
            tts_api_key: String::new(),
            tts_model: "speech-2.8-turbo".into(),
            tts_voice: "male-qn-qingse".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolTrace {
    pub tool_name: String,
    pub summary: String,
    pub duration_ms: u64,
    pub ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Executed,
    Failed,
    Uncertain,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiPendingApproval {
    pub id: String,
    pub tool_name: String,
    pub title: String,
    pub description: String,
    pub risk: CleanRiskLevel,
    pub reversible: bool,
    pub arguments_json: String,
    pub status: AiApprovalStatus,
    pub result_message: Option<String>,
    pub ledger_entry_id: Option<String>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiChatMessage {
    pub id: String,
    pub role: AiRole,
    pub content: String,
    pub timestamp_ms: u64,
    pub tool_traces: Vec<AiToolTrace>,
    pub approvals: Vec<AiPendingApproval>,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub thinking_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiChatResponse {
    pub message: AiChatMessage,
    pub used_fallback: bool,
    pub provider_note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiLiveProgress {
    pub active: bool,
    pub started_at_ms: u64,
    pub elapsed_ms: u64,
    pub phase: String,
    pub active_tool: Option<String>,
    pub tool_traces: Vec<AiToolTrace>,
    pub thinking_text: String,
    pub draft_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub model: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceCaptureState {
    pub recording: bool,
    pub duration_ms: u64,
    pub rms_level: u8,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTranscribeResult {
    pub text: String,
    pub raw_text: String,
    pub mode_used: VoiceSttMode,
    pub duration_ms: u64,
    pub hotwords_applied: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceSpeakResult {
    pub mode_used: VoiceTtsMode,
    pub polished_text: String,
    pub sentences: Vec<String>,
    pub audio_base64: Option<String>,
    pub audio_mime: Option<String>,
    pub spoken_locally: bool,
    pub note: String,
}

// ── Phase 4: Hardcore Game Resource Orchestrator ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuCoreKind {
    Performance,
    Efficiency,
    Unified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalCpuInfo {
    pub logical_id: u32,
    pub physical_core_id: u32,
    pub ccd_index: u32,
    pub is_smt_sibling: bool,
    pub efficiency_class: u8,
    pub kind: CpuCoreKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuTopologyInfo {
    pub brand: String,
    pub logical_count: usize,
    pub physical_count: usize,
    pub ccd_count: usize,
    pub has_hybrid_cores: bool,
    pub cores: Vec<LogicalCpuInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum CpuAffinityPolicy {
    #[default]
    AllCores,
    PhysicalNoSmt,
    PCoresOnly,
    PrimaryCcdOnly,
    CustomMask,
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuPolicySummary {
    pub adapter_name: String,
    pub vendor: String,
    pub driver_version: String,
    pub hags_enabled: Option<bool>,
    pub mpo_disabled: Option<bool>,
    pub game_dvr_disabled: Option<bool>,
    pub shader_cache_dirs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum GameGuardMode {
    #[default]
    Smart,
    Competitive,
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameProfile {
    pub id: String,
    pub name: String,
    pub exe_name: String,
    pub exe_path: String,
    pub source: String,
    pub enabled: bool,
    pub cpu_policy: CpuAffinityPolicy,
    pub custom_core_mask: Option<u64>,
    pub priority_boost: bool,
    pub suppress_background: bool,
    pub gpu_high_perf: bool,
    pub disable_fso: bool,
    pub power_plan_boost: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedRuleEntry {
    pub pattern: String,
    pub group: String,
    pub label: String,
    pub user_added: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveGameSession {
    pub game_id: String,
    pub game_name: String,
    pub exe_name: String,
    pub pid: u32,
    pub started_at_ms: u64,
    pub applied_mask: u64,
    pub applied_cpu_policy: CpuAffinityPolicy,
    pub suppressed_count: usize,
    pub suppressed_pids: Vec<u32>,
    pub checkpoint_id: Option<String>,
    pub power_boosted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameGuardSnapshot {
    pub guard_enabled: bool,
    pub mode: GameGuardMode,
    pub exit_grace_secs: u64,
    pub topology: CpuTopologyInfo,
    pub gpu: GpuPolicySummary,
    pub library: Vec<GameProfile>,
    pub active_session: Option<ActiveGameSession>,
    pub anticheat_rules: Vec<ProtectedRuleEntry>,
    pub peripheral_rules: Vec<ProtectedRuleEntry>,
    pub user_whitelist: Vec<String>,
    pub last_event: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameScanReport {
    pub scanned_sources: Vec<String>,
    pub discovered_count: usize,
    pub added_count: usize,
    pub total_library_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameActionResult {
    pub ok: bool,
    pub message: String,
    pub ledger_entry_id: Option<String>,
    pub checkpoint_id: Option<String>,
}

// ============================================================================
// Wave 5: BSOD & Crash Forensics
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashSourceStatus {
    pub source: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashModuleCandidate {
    pub name: String,
    pub base_hex: Option<String>,
    pub size_bytes: Option<u64>,
    pub version: Option<String>,
    pub likely_culprit: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashHypothesis {
    pub title: String,
    pub confidence: String,
    pub summary: String,
    pub evidence: Vec<String>,
    pub counterevidence: Vec<String>,
    pub recommended_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashLedgerLink {
    pub entry_id: String,
    pub title: String,
    pub category: LedgerCategory,
    pub window_label: String,
    pub still_active: bool,
    pub reversible: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashIncident {
    pub id: String,
    pub kind: String,
    pub occurred_at_ms: u64,
    pub time_range_label: String,
    pub severity: String,
    pub code_hex: Option<String>,
    pub code_name: Option<String>,
    pub params_hex: Vec<String>,
    pub source_channel: String,
    pub provider: String,
    pub event_id: Option<u32>,
    pub dump_path: Option<String>,
    pub build_version: Option<String>,
    pub summary: String,
    pub modules: Vec<CrashModuleCandidate>,
    pub hypotheses: Vec<CrashHypothesis>,
    pub ledger_links: Vec<CrashLedgerLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashAnalysisReport {
    pub generated_at_ms: u64,
    pub duration_ms: u64,
    pub lookback_days: u32,
    pub is_elevated: bool,
    pub minidump_dir: String,
    pub minidump_files_found: usize,
    pub sources: Vec<CrashSourceStatus>,
    pub incidents: Vec<CrashIncident>,
    pub summary_headline: String,
}

// ============================================================================
// Wave 8: Deep Disk Slimming, Safe Registry Hygiene & Software Uninstaller
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskSlimSummary {
    #[cfg(not(windows))]
    #[serde(default)]
    pub total_bytes: u64,
    #[cfg(not(windows))]
    #[serde(default)]
    pub available_bytes: u64,
    pub hiberfil_bytes: u64,
    pub pagefile_bytes: u64,
    pub winsxs_bytes: u64,
    pub downloads_installers_bytes: u64,
    pub downloads_installers_count: usize,
    pub hibernation_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryHygieneCategory {
    OrphanedUninstall,
    BrokenStartupRun,
    StaleAppPaths,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryHygieneEntry {
    pub id: String,
    pub category: RegistryHygieneCategory,
    pub hive: String,
    pub key_path: String,
    pub value_name: Option<String>,
    pub display_name: String,
    pub missing_target: String,
    pub reason: String,
    pub requires_admin: bool,
    pub risk: CleanRiskLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryHygieneReport {
    pub generated_at_ms: u64,
    pub duration_ms: u64,
    pub entries: Vec<RegistryHygieneEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryCleanResult {
    pub cleaned_count: usize,
    pub skipped_count: usize,
    pub ledger_entry_ids: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppEntry {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub install_location: String,
    pub estimated_size_kb: u64,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    pub registry_hive: String,
    pub registry_key: String,
    pub is_protected: bool,
    pub protected_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledAppsReport {
    pub generated_at_ms: u64,
    pub duration_ms: u64,
    pub apps: Vec<InstalledAppEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLeftoverItem {
    pub kind: String,
    pub path: String,
    pub size_bytes: u64,
    pub reason: String,
    pub requires_admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLeftoverReport {
    pub app_id: String,
    pub app_name: String,
    pub duration_ms: u64,
    pub items: Vec<AppLeftoverItem>,
    pub total_file_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLeftoverCleanResult {
    pub deleted_files: usize,
    pub deleted_dirs: usize,
    pub deleted_registry_keys: usize,
    pub freed_bytes: u64,
    pub skipped_count: usize,
    pub ledger_entry_ids: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    GetStatus,
    GetConfig,
    UpdateConfig(JarvisConfig),
    GetTelemetry,
    ScanCleaner,
    ScanLargeFiles {
        root_path: String,
        min_size_mb: u64,
        limit: usize,
    },
    ExecuteClean(CleanExecuteRequest),
    InstallAutostartTask,
    UninstallAutostartTask,
    LaunchUi,
    ShutdownDaemon,
    // Phase 2: Audit, Tuner, and Ledger
    RunAudit,
    ApplyAuditFix {
        action_id: String,
    },
    GetTunerState,
    SetPowerPlan {
        guid: String,
    },
    PurgeMemory {
        include_standby: bool,
    },
    SetStartupItemEnabled {
        id: String,
        enabled: bool,
    },
    SetProcessSuppressed {
        pid: u32,
        suppressed: bool,
    },
    ApplyScenePreset {
        preset: ScenePresetId,
    },
    GetLedger,
    RollbackLedgerEntry {
        entry_id: String,
    },
    RollbackCheckpoint {
        checkpoint_id: String,
    },
    // Phase 3: Standalone AI Brain & Voice
    GetAiConfig,
    UpdateAiConfig(AiConfig),
    TestAiConnection,
    GetAiHistory,
    GetAiProgress,
    ClearAiHistory,
    SendAiMessage {
        prompt: String,
        include_system_context: bool,
    },
    ResolveAiApproval {
        approval_id: String,
        approve: bool,
    },
    VoiceStartCapture,
    VoiceStopAndTranscribe,
    VoiceCancelCapture,
    VoiceTranscribeAudio {
        wav_base64: String,
    },
    VoiceSpeak {
        text: String,
    },
    // Phase 4: Hardcore Game Resource Orchestrator
    GetGameState,
    SetGameGuard {
        enabled: bool,
        mode: GameGuardMode,
        exit_grace_secs: u64,
    },
    ScanGameLibrary,
    UpsertGameProfile(GameProfile),
    RemoveGameProfile {
        id: String,
    },
    ApplyGameGpuPolicy {
        game_id: String,
    },
    AddGameWhitelist {
        process_name: String,
    },
    RemoveGameWhitelist {
        process_name: String,
    },
    PollGameGuardNow,
    RestoreGameSession,
    // Wave 5: BSOD & Crash Forensics + Elevation Helper
    AnalyzeCrashes {
        lookback_days: u32,
        custom_dump_path: Option<String>,
    },
    RelaunchElevated,
    // Wave 8: Deep Disk Slimming, Safe Registry Hygiene & Software Uninstaller
    GetDiskSlimSummary,
    ScanRegistryHygiene,
    CleanRegistryEntries {
        entry_ids: Vec<String>,
    },
    ListInstalledApps,
    LaunchAppUninstaller {
        app_id: String,
    },
    ScanAppLeftovers {
        app_id: String,
    },
    CleanAppLeftovers {
        app_name: String,
        file_paths: Vec<String>,
        registry_keys: Vec<String>,
        delete_mode: CleanDeleteMode,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum DaemonResponse {
    Pong { timestamp_ms: u64 },
    Status(DaemonStatus),
    Config(JarvisConfig),
    Telemetry(TelemetrySnapshot),
    CleanScan(CleanScanResult),
    LargeFiles(LargeFileScanResult),
    CleanResult(CleanExecuteResult),
    Ack { message: String },
    // Phase 2: Audit, Tuner, and Ledger
    AuditReport(AuditReport),
    AuditFix(AuditFixResult),
    TunerState(TunerSnapshot),
    MemoryPurge(MemoryPurgeResult),
    TunerAction(TunerActionResult),
    Ledger(LedgerSnapshot),
    Rollback(RollbackOutcome),
    // Phase 3: Standalone AI Brain & Voice
    AiConfig(AiConfig),
    AiTest(AiTestResult),
    AiHistory(Vec<AiChatMessage>),
    AiProgress(AiLiveProgress),
    AiReply(AiChatResponse),
    AiApprovalResolved(AiPendingApproval),
    VoiceCapture(VoiceCaptureState),
    VoiceTranscript(VoiceTranscribeResult),
    VoiceSpeech(VoiceSpeakResult),
    // Phase 4: Hardcore Game Resource Orchestrator
    GameState(GameGuardSnapshot),
    GameScan(GameScanReport),
    GameAction(GameActionResult),
    // Wave 5: BSOD & Crash Forensics
    CrashReport(CrashAnalysisReport),
    // Wave 8: Deep Disk Slimming, Safe Registry Hygiene & Software Uninstaller
    DiskSlim(DiskSlimSummary),
    RegistryHygiene(RegistryHygieneReport),
    RegistryClean(RegistryCleanResult),
    InstalledApps(InstalledAppsReport),
    AppLeftovers(AppLeftoverReport),
    AppLeftoverClean(AppLeftoverCleanResult),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcRequestEnvelope {
    pub id: String,
    pub token: String,
    pub request: DaemonRequest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcResponseEnvelope {
    pub id: String,
    pub ok: bool,
    pub response: Option<DaemonResponse>,
    pub error: Option<String>,
}

impl IpcResponseEnvelope {
    pub fn success(id: impl Into<String>, response: DaemonResponse) -> Self {
        Self {
            id: id.into(),
            ok: true,
            response: Some(response),
            error: None,
        }
    }

    pub fn failure(id: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            response: None,
            error: Some(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_request_accepts_legacy_and_snapshot_payloads() {
        let mut payload = serde_json::json!({
            "category_ids": ["cache"], "extra_paths": [], "mode": "dry_run"
        });
        let legacy: CleanExecuteRequest = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(legacy.scan_id, None);
        payload["scan_id"] = serde_json::json!("scan-1");
        let bound: CleanExecuteRequest = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(bound.scan_id.as_deref(), Some("scan-1"));
        assert_eq!(serde_json::to_value(bound).unwrap(), payload);
    }

    #[test]
    fn legacy_telemetry_defaults_to_missing_sensor_readings() {
        let legacy = serde_json::json!({
            "timestamp_ms": 1, "cpu_brand": "CPU", "cpu_usage_pct": 20,
            "cpu_per_core_pct": [20], "memory_total_bytes": 2048,
            "memory_used_bytes": 1024, "memory_available_bytes": 1024,
            "disks": [], "net_rx_bytes_per_sec": 0, "net_tx_bytes_per_sec": 0,
            "gpu_name": "GPU", "uptime_secs": 1, "process_count": 0, "top_processes": []
        });
        let snapshot: TelemetrySnapshot = serde_json::from_value(legacy).unwrap();
        assert_eq!(snapshot.gpu_temp_c, None);
        assert_eq!(snapshot.gpu_power_w, None);
        assert_eq!(snapshot.gpu_power_limit_w, None);
        assert_eq!(snapshot.gpu_fan_pct, None);
        assert_eq!(snapshot.gpu_util_pct, None);
        assert_eq!(snapshot.gpu_vram_used_bytes, None);
        assert_eq!(snapshot.gpu_vram_total_bytes, None);
        assert_eq!(snapshot.cpu_temp_c, None);
        assert_eq!(snapshot.sensor_source, None);
    }

    #[test]
    fn roundtrip_request_and_response_ndjson() {
        let req = IpcRequestEnvelope {
            id: "req-1".into(),
            token: "secret-token".into(),
            request: DaemonRequest::ScanLargeFiles {
                root_path: r"C:\Users".into(),
                min_size_mb: 100,
                limit: 50,
            },
        };
        let encoded = serde_json::to_string(&req).expect("serialize request");
        assert!(!encoded.contains('\n'), "NDJSON frame must be single-line");
        let decoded: IpcRequestEnvelope =
            serde_json::from_str(&encoded).expect("deserialize request");
        assert_eq!(req, decoded);

        let resp = IpcResponseEnvelope::success(
            "req-1",
            DaemonResponse::Config(JarvisConfig::default()),
        );
        let resp_json = serde_json::to_string(&resp).expect("serialize response");
        let resp_decoded: IpcResponseEnvelope =
            serde_json::from_str(&resp_json).expect("deserialize response");
        assert_eq!(resp, resp_decoded);
    }

    #[test]
    fn default_effects_all_toggleable_independently() {
        let mut cfg = EffectsConfig::default();
        assert!(cfg.glass_core);
        cfg.glass_core = false;
        assert!(cfg.ambient_particles);
        assert!(cfg.dynamic_island);
    }
}
