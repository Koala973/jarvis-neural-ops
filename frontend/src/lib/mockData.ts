import { formatBytes } from "./format";
import { computePolicyMask, CPU_POLICY_META, formatMaskHex } from "./gameTopology";
import {
  AiChatMessage,
  AiChatResponse,
  AiConfig,
  AiPendingApproval,
  AiTestResult,
  AiToolTrace,
  CleanRiskLevel,
  DEFAULT_AI_CONFIG,
  VoiceCaptureState,
  VoiceSpeakResult,
  VoiceTranscribeResult,
  AuditDomain,
  AuditFinding,
  AuditFixResult,
  AuditReport,
  AuditSeverity,
  CleanExecuteRequest,
  CleanExecuteResult,
  CleanScanResult,
  CoreActivityState,
  CrashRecoveryReport,
  DAEMON_PIPE_NAME,
  DaemonStatus,
  GameActionResult,
  GameGuardMode,
  GameGuardSnapshot,
  GameProfile,
  GameScanReport,
  GpuPolicySummary,
  GovernableProcess,
  LogicalCpuInfo,
  ProtectedRuleEntry,
  ActiveGameSession,
  CpuTopologyInfo,
  LargeFileScanResult,
  LedgerCategory,
  LedgerCheckpoint,
  LedgerEntry,
  LedgerSnapshot,
  MemoryPurgeResult,
  PowerPlanInfo,
  PROTOCOL_VERSION,
  RollbackOutcome,
  ScenePresetId,
  StartupItemEntry,
  TelemetrySnapshot,
  TunerActionResult,
  TunerSnapshot,
} from "../types/protocol";

let mockTick = 0;

export function createMockStatus(
  activeState: CoreActivityState,
  autostartInstalled: boolean
): DaemonStatus {
  return {
    version: "0.1.0-demo",
    protocol_version: PROTOCOL_VERSION,
    pid: 14820,
    is_elevated: true,
    autostart_task_installed: autostartInstalled,
    in_blocking_job: false,
    pipe_name: DAEMON_PIPE_NAME,
    uptime_secs: 18640 + mockTick * 2,
    active_state: activeState,
  };
}

export function createMockTelemetry(): TelemetrySnapshot {
  mockTick += 1;
  const wave = Math.sin(mockTick * 0.45);
  const wave2 = Math.cos(mockTick * 0.31);
  const cpuTotal = Math.max(4, Math.min(92, 24.5 + wave * 11.2 + wave2 * 4.8));
  const coreCount = 16;
  const perCore = Array.from({ length: coreCount }, (_, i) => {
    const base = cpuTotal + Math.sin(mockTick * 0.6 + i * 0.85) * 18;
    return Math.round(Math.max(2, Math.min(98, base)) * 10) / 10;
  });

  const memTotal = 32 * 1024 * 1024 * 1024;
  const memUsed = Math.round(memTotal * (0.46 + wave2 * 0.025));

  return {
    timestamp_ms: Date.now(),
    cpu_brand: "AMD Ryzen 9 7950X 16-Core Processor",
    cpu_usage_pct: Math.round(cpuTotal * 10) / 10,
    cpu_per_core_pct: perCore,
    memory_total_bytes: memTotal,
    memory_used_bytes: memUsed,
    memory_available_bytes: memTotal - memUsed,
    disks: [
      {
        mount_point: "C:\\",
        name: "SYSTEM NVME",
        file_system: "NTFS",
        total_bytes: 1000 * 1024 * 1024 * 1024,
        used_bytes: 682 * 1024 * 1024 * 1024,
        available_bytes: 318 * 1024 * 1024 * 1024,
      },
      {
        mount_point: "D:\\",
        name: "WORKSPACE",
        file_system: "NTFS",
        total_bytes: 2000 * 1024 * 1024 * 1024,
        used_bytes: 1120 * 1024 * 1024 * 1024,
        available_bytes: 880 * 1024 * 1024 * 1024,
      },
      {
        mount_point: "E:\\",
        name: "ARCHIVE",
        file_system: "NTFS",
        total_bytes: 2000 * 1024 * 1024 * 1024,
        used_bytes: 1740 * 1024 * 1024 * 1024,
        available_bytes: 260 * 1024 * 1024 * 1024,
      },
    ],
    net_rx_bytes_per_sec: Math.round(480_000 + Math.abs(wave) * 2_450_000),
    net_tx_bytes_per_sec: Math.round(125_000 + Math.abs(wave2) * 640_000),
    gpu_name: "NVIDIA GeForce RTX 4080 SUPER",
    gpu_temp_c: Math.round(46 + wave2 * 3),
    gpu_power_w: Math.round(32 + wave * 9),
    gpu_power_limit_w: 320,
    gpu_fan_pct: Math.round(34 + wave2 * 4),
    gpu_util_pct: Math.round(18 + wave * 8),
    gpu_vram_used_bytes: Math.round((2.6 + wave2 * 0.2) * 1024 ** 3),
    gpu_vram_total_bytes: 16 * 1024 ** 3,
    cpu_temp_c: Math.round(51 + wave * 5),
    sensor_source: "DEMO · NVML",
    uptime_secs: 18640 + mockTick * 2,
    process_count: 238 + (mockTick % 5),
    top_processes: [
      {
        pid: 9412,
        name: "msedgewebview2.exe",
        cpu_usage_pct: Math.round((6.4 + Math.abs(wave) * 3.1) * 10) / 10,
        memory_bytes: 912 * 1024 * 1024,
      },
      {
        pid: 6218,
        name: "Code.exe",
        cpu_usage_pct: Math.round((4.8 + Math.abs(wave2) * 2.4) * 10) / 10,
        memory_bytes: 1420 * 1024 * 1024,
      },
      {
        pid: 4120,
        name: "rust-analyzer.exe",
        cpu_usage_pct: Math.round((3.9 + Math.abs(wave) * 4.2) * 10) / 10,
        memory_bytes: 1180 * 1024 * 1024,
      },
      {
        pid: 14820,
        name: "jarvis-daemon.exe",
        cpu_usage_pct: 0.4,
        memory_bytes: 14 * 1024 * 1024,
      },
      {
        pid: 2884,
        name: "dwm.exe",
        cpu_usage_pct: 2.1,
        memory_bytes: 284 * 1024 * 1024,
      },
    ],
  };
}

export function createMockCleanerScan(): CleanScanResult {
  const nowSec = Math.floor(Date.now() / 1000);
  const categories = [
    {
      id: "win_user_temp",
      name: "用户临时文件",
      group: "系统",
      description: "Windows %TEMP% 目录下的安装残留与一次性临时文件",
      risk: "safe" as const,
      default_selected: true,
      file_count: 1428,
      total_bytes: 1_284_505_600,
      skipped_reparse_count: 3,
      matched_roots: ["C:\\Users\\User\\AppData\\Local\\Temp"],
      top_items: [
        {
          path: "C:\\Users\\User\\AppData\\Local\\Temp\\setup_bundle_8821.tmp",
          size_bytes: 268_435_456,
          modified_epoch_secs: nowSec - 7200,
        },
        {
          path: "C:\\Users\\User\\AppData\\Local\\Temp\\crash_dump_renderer.dmp",
          size_bytes: 142_606_336,
          modified_epoch_secs: nowSec - 38400,
        },
        {
          path: "C:\\Users\\User\\AppData\\Local\\Temp\\msi_unpack_4410.cab",
          size_bytes: 98_566_144,
          modified_epoch_secs: nowSec - 94000,
        },
      ],
    },
    {
      id: "win_update_cache",
      name: "Windows 更新下载缓存",
      group: "系统",
      description: "SoftwareDistribution\\Download 已安装更新包缓存",
      risk: "safe" as const,
      default_selected: true,
      file_count: 312,
      total_bytes: 2_318_024_704,
      skipped_reparse_count: 0,
      matched_roots: ["C:\\Windows\\SoftwareDistribution\\Download"],
      top_items: [
        {
          path: "C:\\Windows\\SoftwareDistribution\\Download\\windows11.0-kb5048667.psf",
          size_bytes: 894_124_032,
          modified_epoch_secs: nowSec - 260000,
        },
        {
          path: "C:\\Windows\\SoftwareDistribution\\Download\\uup_feature_pack.esd",
          size_bytes: 612_400_128,
          modified_epoch_secs: nowSec - 280000,
        },
      ],
    },
    {
      id: "shader_dx_nv",
      name: "DirectX / GPU 着色器缓存",
      group: "缓存",
      description: "D3DSCache 与 NVIDIA DXCache 编译着色器，删除后按需重建",
      risk: "safe" as const,
      default_selected: true,
      file_count: 684,
      total_bytes: 742_391_808,
      skipped_reparse_count: 1,
      matched_roots: [
        "C:\\Users\\User\\AppData\\Local\\D3DSCache",
        "C:\\Users\\User\\AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\DXCache",
      ],
      top_items: [
        {
          path: "C:\\Users\\User\\AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\DXCache\\7a8c9f21.bin",
          size_bytes: 184_549_376,
          modified_epoch_secs: nowSec - 54000,
        },
      ],
    },
    {
      id: "browser_chromium_cache",
      name: "Edge / Chrome 网页与媒体缓存",
      group: "浏览器",
      description: "Chromium 内核浏览器的磁盘缓存与代码缓存（保留 Cookie 与登录态）",
      risk: "safe" as const,
      default_selected: true,
      file_count: 4920,
      total_bytes: 1_942_081_536,
      skipped_reparse_count: 2,
      matched_roots: [
        "C:\\Users\\User\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Cache",
        "C:\\Users\\User\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Cache",
      ],
      top_items: [
        {
          path: "C:\\Users\\User\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Cache\\Cache_Data\\data_3",
          size_bytes: 318_767_104,
          modified_epoch_secs: nowSec - 1800,
        },
        {
          path: "C:\\Users\\User\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Code Cache\\js\\bundle_74a.bin",
          size_bytes: 112_197_632,
          modified_epoch_secs: nowSec - 9400,
        },
      ],
    },
    {
      id: "dev_npm_pip_cargo",
      name: "开发工具包缓存 (npm / pip / Cargo)",
      group: "开发工具",
      description: "本地包管理器下载缓存，清理后下次拉取新依赖需重新下载",
      risk: "moderate" as const,
      default_selected: false,
      file_count: 11280,
      total_bytes: 3_624_181_760,
      skipped_reparse_count: 14,
      matched_roots: [
        "C:\\Users\\User\\AppData\\Local\\npm-cache",
        "C:\\Users\\User\\AppData\\Local\\pip\\cache",
        "C:\\Users\\User\\.cargo\\registry\\cache",
      ],
      top_items: [
        {
          path: "C:\\Users\\User\\AppData\\Local\\pip\\cache\\wheels\\torch-2.6.0-cp312-win_amd64.whl",
          size_bytes: 782_237_696,
          modified_epoch_secs: nowSec - 410000,
        },
        {
          path: "C:\\Users\\User\\.cargo\\registry\\cache\\index.crates.io\\windows-sys-0.59.0.crate",
          size_bytes: 2_516_582,
          modified_epoch_secs: nowSec - 120000,
        },
      ],
    },
    {
      id: "dev_vscode_cache",
      name: "VS Code 扩展与工作区缓存",
      group: "开发工具",
      description: "CachedData / CachedExtensionVSIXs 与旧版日志",
      risk: "safe" as const,
      default_selected: true,
      file_count: 892,
      total_bytes: 618_659_840,
      skipped_reparse_count: 0,
      matched_roots: ["C:\\Users\\User\\AppData\\Roaming\\Code\\CachedData"],
      top_items: [
        {
          path: "C:\\Users\\User\\AppData\\Roaming\\Code\\CachedExtensionVSIXs\\ms-vscode.cpptools-1.23.vsix",
          size_bytes: 164_626_432,
          modified_epoch_secs: nowSec - 620000,
        },
      ],
    },
    {
      id: "app_im_media_cache",
      name: "微信 / 飞书 / 常用客户端缓存",
      group: "常用软件",
      description: "高频办公与通讯软件的临时图片与视频缓存（请确认聊天文件已备份）",
      risk: "caution" as const,
      default_selected: false,
      file_count: 3410,
      total_bytes: 2_890_137_600,
      skipped_reparse_count: 5,
      matched_roots: [
        "C:\\Users\\User\\AppData\\Roaming\\LarkShell\\cache",
        "C:\\Users\\User\\Documents\\WeChat Files\\Cache",
      ],
      top_items: [
        {
          path: "C:\\Users\\User\\Documents\\WeChat Files\\Cache\\video_preview_202612.mp4",
          size_bytes: 428_867_584,
          modified_epoch_secs: nowSec - 86400,
        },
      ],
    },
  ];

  return {
    scan_id: `demo-scan-${Date.now().toString(36)}`,
    duration_ms: 412,
    total_files: categories.reduce((acc, c) => acc + c.file_count, 0),
    total_bytes: categories.reduce((acc, c) => acc + c.total_bytes, 0),
    categories,
  };
}

export function createMockLargeFileScan(
  rootPath: string,
  minSizeMb: number,
  limit: number
): LargeFileScanResult {
  const nowSec = Math.floor(Date.now() / 1000);
  const base = rootPath.replace(/[\\/]+$/, "") || "C:\\Users";
  const all = [
    {
      path: `${base}\\User\\Downloads\\Win11_24H2_Chinese_Simplified_x64.iso`,
      size_bytes: 5_842_010_112,
      extension: "iso",
      modified_epoch_secs: nowSec - 432000,
    },
    {
      path: `${base}\\User\\AppData\\Local\\Docker\\wsl\\disk\\docker_data.vhdx`,
      size_bytes: 4_128_923_648,
      extension: "vhdx",
      modified_epoch_secs: nowSec - 14400,
    },
    {
      path: `${base}\\User\\Videos\\Captures\\cockpit_4k60_master.mov`,
      size_bytes: 2_694_840_320,
      extension: "mov",
      modified_epoch_secs: nowSec - 91200,
    },
    {
      path: `${base}\\User\\Downloads\\models\\llama-3.3-8b-q6_k.gguf`,
      size_bytes: 1_948_254_208,
      extension: "gguf",
      modified_epoch_secs: nowSec - 720000,
    },
    {
      path: `${base}\\User\\Desktop\\archive_workspace_backup.7z`,
      size_bytes: 842_006_528,
      extension: "7z",
      modified_epoch_secs: nowSec - 280000,
    },
    {
      path: `${base}\\User\\Downloads\\NVIDIA_RTX_Driver_572.16.exe`,
      size_bytes: 694_157_312,
      extension: "exe",
      modified_epoch_secs: nowSec - 518400,
    },
    {
      path: `${base}\\User\\AppData\\Local\\Temp\\symbol_cache_dump.pdb`,
      size_bytes: 286_261_248,
      extension: "pdb",
      modified_epoch_secs: nowSec - 64000,
    },
  ];
  const minBytes = Math.max(1, minSizeMb) * 1024 * 1024;
  const filtered = all
    .filter((f) => f.size_bytes >= minBytes)
    .slice(0, Math.max(1, limit));

  return {
    root_path: rootPath,
    duration_ms: 628,
    scanned_files: 48_912,
    entries: filtered,
  };
}

export function createMockCleanExecute(
  req: CleanExecuteRequest,
  lastScan: CleanScanResult | null
): CleanExecuteResult {
  const outcomes = req.category_ids.map((id) => {
    const cat = lastScan?.categories.find((c) => c.id === id);
    const files = cat ? Math.max(1, cat.file_count - 2) : 48;
    const bytes = cat ? Math.round(cat.total_bytes * 0.96) : 128 * 1024 * 1024;
    const skipped = cat && cat.file_count > 10 ? 2 : 0;
    return {
      category_id: id,
      deleted_files: files,
      freed_bytes: bytes,
      skipped_files: skipped,
      errors:
        skipped > 0
          ? [`[演示态] ${skipped} 个文件正在被进程占用，已安全跳过`]
          : [],
    };
  });

  if (req.extra_paths.length > 0) {
    outcomes.push({
      category_id: "extra_paths",
      deleted_files: req.extra_paths.length,
      freed_bytes: req.extra_paths.length * 420 * 1024 * 1024,
      skipped_files: 0,
      errors: [],
    });
  }

  return {
    mode: req.mode,
    duration_ms: 340,
    total_deleted_files: outcomes.reduce((a, b) => a + b.deleted_files, 0),
    total_freed_bytes: outcomes.reduce((a, b) => a + b.freed_bytes, 0),
    total_skipped_files: outcomes.reduce((a, b) => a + b.skipped_files, 0),
    outcomes,
  };
}


// ── Phase 2 · Offline demo engine (audit / tuner / ledger) ───────────────────
// A small stateful in-memory simulation so the offline cockpit can walk the full
// audit → fix → ledger → rollback loop without a daemon. Every mutating call
// writes a ledger entry with an undo closure, mirroring the daemon contract.

const GB = 1024 * 1024 * 1024;
const MB = 1024 * 1024;

const PLAN_BALANCED = "381b4222-f694-41f0-9685-ff5bb260df2e";
const PLAN_HIGH = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const PLAN_SAVER = "a1841308-3541-4fab-bc81-f71556f20b4a";
const PLAN_ULTIMATE = "e9a42b02-d5df-448d-aa00-03f14749eb61";

const HKCU_RUN = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const HKLM_RUN = "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
const HKLM_RUN32 =
  "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";

const PREV_SESSION_ID = "sess-7f3a21c4";

interface DemoEngine {
  seq: number;
  sessionId: string;
  powerPlans: PowerPlanInfo[];
  activeScene: ScenePresetId;
  startupItems: StartupItemEntry[];
  processes: GovernableProcess[];
  memTotal: number;
  memAvailable: number;
  entries: LedgerEntry[];
  checkpoints: LedgerCheckpoint[];
  undo: Map<string, () => void>;
  fixedActions: Set<string>;
  crash: CrashRecoveryReport | null;
}

interface RecordInput {
  category: LedgerCategory;
  title: string;
  target: string;
  previous: string | null;
  applied: string;
  reversible: boolean;
  autoRestore?: boolean;
  checkpointId?: string | null;
}

interface CatalogFix {
  title: string;
  target: string;
  previous: string;
  applied: string;
  requiresReboot: boolean;
  message: string;
}

const FIX_CATALOG: Record<string, CatalogFix> = {
  "audit.gpu.enable_hags": {
    title: "开启硬件加速 GPU 计划",
    target: "HKLM\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers\\HwSchMode",
    previous: "1（关闭）",
    applied: "2（开启）",
    requiresReboot: true,
    message: "已开启硬件加速 GPU 计划，重启后生效；原值已写入安全账本。",
  },
  "audit.display.max_refresh": {
    title: "主显示器刷新率提升至面板上限",
    target: "\\\\.\\DISPLAY1 · DEVMODE.dmDisplayFrequency",
    previous: "60 Hz",
    applied: "144 Hz",
    requiresReboot: false,
    message: "DISPLAY1 已切换至 144 Hz，原刷新率已写入安全账本。",
  },
  "audit.net.throttling_off": {
    title: "关闭多媒体网络限流",
    target:
      "HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Multimedia\\SystemProfile\\NetworkThrottlingIndex",
    previous: "0x0000000a（10）",
    applied: "0xffffffff（关闭限流）",
    requiresReboot: false,
    message: "已关闭 NetworkThrottlingIndex 限流，原注册表值已备份。",
  },
  "audit.boot.disable_fast_startup": {
    title: "关闭快速启动（混合关机）",
    target:
      "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power\\HiberbootEnabled",
    previous: "1（开启）",
    applied: "0（关闭）",
    requiresReboot: false,
    message: "已关闭快速启动，下次关机将完整释放内核会话。",
  },
};

const ACTION_POWER_PLAN = "audit.cpu.power_plan_high";
const ACTION_MEMORY = "audit.memory.trim_standby";

const SCENE_DEFS: Record<
  ScenePresetId,
  { label: string; plan: string; suppress: string[] }
> = {
  balanced: { label: "均衡 Balanced", plan: PLAN_BALANCED, suppress: [] },
  focus: {
    label: "专注 Focus",
    plan: PLAN_BALANCED,
    suppress: ["ms-teams.exe", "WeChat.exe", "Lark.exe", "steamwebhelper.exe"],
  },
  performance: {
    label: "性能 Performance",
    plan: PLAN_ULTIMATE,
    suppress: ["OneDrive.exe", "steamwebhelper.exe", "ms-teams.exe"],
  },
  quiet: {
    label: "静音 Quiet",
    plan: PLAN_SAVER,
    suppress: ["OneDrive.exe", "steamwebhelper.exe", "rust-analyzer.exe"],
  },
};

function demoStamp(ms: number): string {
  const d = new Date(ms);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mi = String(d.getMinutes()).padStart(2, "0");
  return `${d.getFullYear()}-${mm}-${dd} ${hh}:${mi}`;
}

function createDemoEngine(): DemoEngine {
  const now = Date.now();
  const e: DemoEngine = {
    seq: 100,
    sessionId: `sess-${now.toString(36).slice(-8)}`,
    powerPlans: [
      { guid: PLAN_BALANCED, name: "平衡", active: true },
      { guid: PLAN_HIGH, name: "高性能", active: false },
      { guid: PLAN_ULTIMATE, name: "卓越性能", active: false },
      { guid: PLAN_SAVER, name: "节能", active: false },
    ],
    activeScene: "balanced",
    startupItems: [
      {
        id: "hkcu-onedrive",
        name: "Microsoft OneDrive",
        command: "\"C:\\Program Files\\Microsoft OneDrive\\OneDrive.exe\" /background",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hkcu-teams",
        name: "Microsoft Teams",
        command: "\"C:\\Users\\User\\AppData\\Local\\Microsoft\\WindowsApps\\ms-teams.exe\" msteams:system-initiated",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hkcu-steam",
        name: "Steam",
        command: "\"C:\\Program Files (x86)\\Steam\\steam.exe\" -silent",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hkcu-lark",
        name: "飞书 Lark",
        command: "\"C:\\Users\\User\\AppData\\Local\\Feishu\\Feishu.exe\" --autostart",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hkcu-wechat",
        name: "微信 WeChat",
        command: "\"C:\\Program Files\\Tencent\\WeChat\\WeChat.exe\" /autorun",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hkcu-docker",
        name: "Docker Desktop",
        command: "\"C:\\Program Files\\Docker\\Docker\\Docker Desktop.exe\" -Autostart",
        location: HKCU_RUN,
        enabled: true,
        requires_admin: false,
      },
      {
        id: "hklm-logi",
        name: "Logi Options+",
        command: "\"C:\\Program Files\\LogiOptionsPlus\\logioptionsplus_agent.exe\" /minimized",
        location: HKLM_RUN,
        enabled: true,
        requires_admin: true,
      },
      {
        id: "hklm-rtk-audio",
        name: "Realtek 音频控制台",
        command: "\"C:\\Windows\\System32\\RtkAudUService64.exe\" -background",
        location: HKLM_RUN,
        enabled: true,
        requires_admin: true,
      },
      {
        id: "hklm32-adobe-gc",
        name: "Adobe GC Invoker Utility",
        command: "\"C:\\Program Files (x86)\\Common Files\\Adobe\\AdobeGCClient\\AGCInvokerUtility.exe\"",
        location: HKLM_RUN32,
        enabled: false,
        requires_admin: true,
      },
    ],
    processes: [
      { pid: 712, name: "csrss.exe", memory_bytes: 6 * MB, cpu_usage_pct: 0.2, protected: true, protection_reason: "Windows 关键会话进程，终止将导致蓝屏", suppressed: false },
      { pid: 2884, name: "dwm.exe", memory_bytes: 284 * MB, cpu_usage_pct: 2.1, protected: true, protection_reason: "桌面窗口管理器，抑制会导致画面卡顿", suppressed: false },
      { pid: 5120, name: "explorer.exe", memory_bytes: 312 * MB, cpu_usage_pct: 0.9, protected: true, protection_reason: "Shell 外壳与任务栏", suppressed: false },
      { pid: 3410, name: "MsMpEng.exe", memory_bytes: 268 * MB, cpu_usage_pct: 1.4, protected: true, protection_reason: "Defender 实时防护引擎", suppressed: false },
      { pid: 14820, name: "jarvis-daemon.exe", memory_bytes: 14 * MB, cpu_usage_pct: 0.4, protected: true, protection_reason: "JARVIS 自身守护进程", suppressed: false },
      { pid: 9412, name: "chrome.exe", memory_bytes: 1884 * MB, cpu_usage_pct: 6.4, protected: false, protection_reason: null, suppressed: false },
      { pid: 6218, name: "Code.exe", memory_bytes: 1420 * MB, cpu_usage_pct: 4.8, protected: false, protection_reason: null, suppressed: false },
      { pid: 4120, name: "rust-analyzer.exe", memory_bytes: 1180 * MB, cpu_usage_pct: 3.9, protected: false, protection_reason: null, suppressed: false },
      { pid: 8840, name: "ms-teams.exe", memory_bytes: 640 * MB, cpu_usage_pct: 1.6, protected: false, protection_reason: null, suppressed: false },
      { pid: 13260, name: "Lark.exe", memory_bytes: 522 * MB, cpu_usage_pct: 1.1, protected: false, protection_reason: null, suppressed: false },
      { pid: 12044, name: "WeChat.exe", memory_bytes: 410 * MB, cpu_usage_pct: 0.4, protected: false, protection_reason: null, suppressed: false },
      { pid: 11804, name: "steamwebhelper.exe", memory_bytes: 380 * MB, cpu_usage_pct: 0.6, protected: false, protection_reason: null, suppressed: false },
      { pid: 7720, name: "OneDrive.exe", memory_bytes: 210 * MB, cpu_usage_pct: 0.8, protected: false, protection_reason: null, suppressed: false },
    ],
    memTotal: 32 * GB,
    memAvailable: Math.round(32 * GB * 0.17),
    entries: [],
    checkpoints: [],
    undo: new Map(),
    fixedActions: new Set(),
    crash: null,
  };

  // Previous session history: one non-reversible clean + a scene switch that was
  // auto-restored by crash recovery after an unclean shutdown.
  const cpPrev = "cp-prev-01";
  e.entries.push(
    {
      id: "led-prev-01",
      checkpoint_id: null,
      timestamp_ms: now - 27 * 3600_000,
      session_id: PREV_SESSION_ID,
      category: "cleaner",
      title: "深度清理 · 6 个分类移入回收站",
      target: "Windows 回收站",
      previous_value: null,
      applied_value: "已移入回收站 9.18 GB · 12,036 个文件",
      reversible: false,
      auto_restore_on_crash: false,
      status: "applied",
      error: null,
    },
    {
      id: "led-prev-02",
      checkpoint_id: cpPrev,
      timestamp_ms: now - 26 * 3600_000,
      session_id: PREV_SESSION_ID,
      category: "power_plan",
      title: "场景切换 · 电源方案切至卓越性能",
      target: "powercfg /setactive",
      previous_value: "平衡",
      applied_value: "卓越性能",
      reversible: true,
      auto_restore_on_crash: true,
      status: "rolled_back",
      error: null,
    },
    {
      id: "led-prev-03",
      checkpoint_id: cpPrev,
      timestamp_ms: now - 26 * 3600_000 + 800,
      session_id: PREV_SESSION_ID,
      category: "process",
      title: "场景切换 · EcoQoS 抑制 3 个后台进程",
      target: "OneDrive.exe / steamwebhelper.exe / ms-teams.exe",
      previous_value: "正常调度",
      applied_value: "EcoQoS 效率模式",
      reversible: true,
      auto_restore_on_crash: true,
      status: "rolled_back",
      error: null,
    }
  );
  e.checkpoints.push({
    id: cpPrev,
    name: "场景切换 · 性能 Performance",
    created_at_ms: now - 26 * 3600_000,
    entry_ids: ["led-prev-02", "led-prev-03"],
    rolled_back: true,
  });
  e.crash = {
    had_unclean_shutdown: true,
    previous_session_id: PREV_SESSION_ID,
    recovered_count: 2,
    failed_count: 0,
    messages: [
      "检测到上次会话未正常退出（Kernel-Power 41 意外断电）",
      "已还原电源方案：卓越性能 → 平衡",
      "已解除 3 个后台进程的 EcoQoS 抑制",
    ],
  };

  // Current session: Adobe GC startup item was disabled earlier and can be restored.
  const adobe = e.startupItems.find((s) => s.id === "hklm32-adobe-gc");
  const adobeEntry = recordEntry(e, {
    category: "startup_item",
    title: "禁用启动项 · Adobe GC Invoker Utility",
    target: `${HKLM_RUN32}\\AdobeGCInvoker-1.0`,
    previous: "已启用",
    applied: "已禁用（值已备份至账本）",
    reversible: true,
  }, () => {
    if (adobe) adobe.enabled = true;
  });
  adobeEntry.timestamp_ms = now - 40 * 60_000;

  return e;
}

let demoEngine: DemoEngine | null = null;

function engine(): DemoEngine {
  if (!demoEngine) demoEngine = createDemoEngine();
  return demoEngine;
}

function nextId(e: DemoEngine, prefix: string): string {
  e.seq += 1;
  return `${prefix}-${e.seq.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

function recordEntry(
  e: DemoEngine,
  input: RecordInput,
  undo?: () => void
): LedgerEntry {
  const entry: LedgerEntry = {
    id: nextId(e, "led"),
    checkpoint_id: input.checkpointId ?? null,
    timestamp_ms: Date.now(),
    session_id: e.sessionId,
    category: input.category,
    title: input.title,
    target: input.target,
    previous_value: input.previous,
    applied_value: input.applied,
    reversible: input.reversible,
    auto_restore_on_crash: input.autoRestore ?? input.reversible,
    status: "applied",
    error: null,
  };
  e.entries.push(entry);
  if (undo) e.undo.set(entry.id, undo);
  return entry;
}

function activePlan(e: DemoEngine): PowerPlanInfo {
  return e.powerPlans.find((p) => p.active) ?? e.powerPlans[0];
}

function activatePlan(e: DemoEngine, guid: string): void {
  e.powerPlans = e.powerPlans.map((p) => ({ ...p, active: p.guid === guid }));
}

function planName(e: DemoEngine, guid: string): string {
  return e.powerPlans.find((p) => p.guid === guid)?.name ?? guid;
}

function changePlan(
  e: DemoEngine,
  guid: string,
  title: string,
  checkpointId: string | null
): LedgerEntry | null {
  const prev = activePlan(e);
  if (prev.guid === guid) return null;
  activatePlan(e, guid);
  return recordEntry(
    e,
    {
      category: "power_plan",
      title,
      target: `powercfg /setactive ${guid}`,
      previous: prev.name,
      applied: planName(e, guid),
      reversible: true,
      checkpointId,
    },
    () => activatePlan(e, prev.guid)
  );
}

function changeSuppression(
  e: DemoEngine,
  proc: GovernableProcess,
  suppressed: boolean,
  checkpointId: string | null
): LedgerEntry {
  proc.suppressed = suppressed;
  return recordEntry(
    e,
    {
      category: "process",
      title: suppressed
        ? `EcoQoS 抑制 · ${proc.name}`
        : `解除 EcoQoS 抑制 · ${proc.name}`,
      target: `PID ${proc.pid} · ${proc.name}`,
      previous: suppressed ? "正常调度" : "EcoQoS 效率模式",
      applied: suppressed ? "EcoQoS 效率模式" : "正常调度",
      reversible: true,
      checkpointId,
    },
    () => {
      proc.suppressed = !suppressed;
    }
  );
}

function runPurge(e: DemoEngine, includeStandby: boolean): MemoryPurgeResult {
  const before = e.memAvailable;
  const trimmed = 64 + Math.round(Math.random() * 40);
  const wsBytes = Math.round((0.55 + Math.random() * 0.45) * GB);
  const standbyBytes = includeStandby
    ? Math.round((1.8 + Math.random() * 1.6) * GB)
    : 0;
  const ceiling = Math.round(e.memTotal * 0.62);
  const after = Math.min(ceiling, before + wsBytes + standbyBytes);
  const reclaimed = Math.max(0, after - before);
  e.memAvailable = after;
  const entry = recordEntry(e, {
    category: "memory",
    title: includeStandby ? "深度释放内存 · 工作集 + Standby" : "释放进程工作集",
    target: includeStandby
      ? `EmptyWorkingSet × ${trimmed} · MemoryPurgeStandbyList`
      : `EmptyWorkingSet × ${trimmed}`,
    previous: `可用 ${(before / GB).toFixed(2)} GB`,
    applied: `可用 ${(after / GB).toFixed(2)} GB（+${Math.round(reclaimed / MB)} MB）`,
    reversible: false,
    autoRestore: false,
  });
  return {
    before_available_bytes: before,
    after_available_bytes: after,
    reclaimed_bytes: reclaimed,
    trimmed_processes: trimmed,
    standby_purged: includeStandby,
    note: includeStandby
      ? "已裁剪进程工作集并清空 Standby 待机列表，常用程序首次切换可能略有冷启动。"
      : "已裁剪后台进程工作集，Standby 待机列表保持不变。",
    ledger_entry_id: entry.id,
  };
}

function finding(
  id: string,
  domain: AuditDomain,
  severity: AuditSeverity,
  title: string,
  summary: string,
  evidence: string,
  current: string,
  recommended: string,
  fixAction: string | null,
  requiresAdmin: boolean,
  requiresReboot: boolean
): AuditFinding {
  return {
    id,
    domain,
    title,
    severity,
    summary,
    evidence,
    current_value: current,
    recommended_value: recommended,
    fixable: fixAction !== null,
    fix_action_id: fixAction,
    requires_admin: requiresAdmin,
    requires_reboot: requiresReboot,
  };
}

function catalogFinding(
  e: DemoEngine,
  id: string,
  domain: AuditDomain,
  severity: AuditSeverity,
  action: string,
  title: string,
  summary: string,
  evidence: string,
  current: string,
  recommended: string,
  requiresAdmin: boolean
): AuditFinding {
  const fix = FIX_CATALOG[action];
  if (e.fixedActions.has(action)) {
    return finding(
      id,
      domain,
      "ok",
      `${fix.title}（已修复）`,
      "已由 JARVIS 安全修复，原值已写入安全账本，可随时一键回滚。",
      `${fix.target}\n→ ${fix.applied}`,
      recommended,
      recommended,
      null,
      requiresAdmin,
      false
    );
  }
  return finding(
    id,
    domain,
    severity,
    title,
    summary,
    evidence,
    current,
    recommended,
    action,
    requiresAdmin,
    fix.requiresReboot
  );
}

function buildDemoFindings(e: DemoEngine): AuditFinding[] {
  const plan = activePlan(e);
  const perfPlan = plan.guid === PLAN_HIGH || plan.guid === PLAN_ULTIMATE;
  const memUsedPct = (1 - e.memAvailable / e.memTotal) * 100;
  const enabledStartup = e.startupItems.filter((s) => s.enabled);
  const crashAt = demoStamp(Date.now() - 26 * 3600_000);

  return [
    // ── 平台与 CPU
    perfPlan
      ? finding(
          "cpu.power_plan",
          "platform_cpu",
          "ok",
          "电源方案已处于性能档",
          `当前方案「${plan.name}」最小处理器状态 100%，睿频响应无额外延迟。`,
          `powercfg /getactivescheme\n→ ${plan.guid}  (${plan.name})\nPROCTHROTTLEMIN (AC) = 100%`,
          plan.name,
          "高性能 / 卓越性能",
          null,
          false,
          false
        )
      : finding(
          "cpu.power_plan",
          "platform_cpu",
          "warn",
          "电源方案限制 CPU 睿频响应",
          `当前方案「${plan.name}」最小处理器状态仅 5%，高负载切换时睿频爬升存在明显延迟。`,
          `powercfg /getactivescheme\n→ ${plan.guid}  (${plan.name})\nPROCTHROTTLEMIN (AC) = 5%\nPERFBOOSTMODE (AC) = 1（已启用）`,
          plan.name,
          "高性能 / 卓越性能",
          ACTION_POWER_PLAN,
          false,
          false
        ),
    finding(
      "cpu.virtualization",
      "platform_cpu",
      "ok",
      "硬件虚拟化 (SVM) 已启用",
      "WSL2 / Hyper-V / 内存完整性所需的硬件虚拟化处于开启状态。",
      "Win32_Processor.VirtualizationFirmwareEnabled = True\nWin32_ComputerSystem.HypervisorPresent = True",
      "已启用",
      "已启用",
      null,
      false,
      false
    ),
    finding(
      "cpu.thermal",
      "platform_cpu",
      "info",
      "CPU 封装温度偏高但未降频",
      "近 10 分钟封装温度峰值 84°C，未触发 PROCHOT 热降频，建议检查机箱风道与硅脂状态。",
      "MSAcpi_ThermalZoneTemperature → 357.2 K（84.0°C）\nProcessor Information\\% Performance Limit = 100\nPROCHOT 事件：0 次（近 10 分钟）",
      "峰值 84°C",
      "持续负载 < 80°C",
      null,
      false,
      false
    ),
    // ── 内存
    memUsedPct > 80
      ? finding(
          "mem.pressure",
          "memory",
          "warn",
          "物理内存占用偏高",
          `可用内存仅 ${(e.memAvailable / GB).toFixed(1)} GB，Standby 待机列表占用约 6.8 GB，前台切换可能触发换页。`,
          `GlobalMemoryStatusEx → dwMemoryLoad = ${memUsedPct.toFixed(0)}%\nullAvailPhys = ${(e.memAvailable / GB).toFixed(2)} GB / ${(e.memTotal / GB).toFixed(0)} GB\nStandby List (Normal Priority) ≈ 6.8 GB`,
          `${memUsedPct.toFixed(0)}% 已用`,
          "< 80%",
          ACTION_MEMORY,
          true,
          false
        )
      : finding(
          "mem.pressure",
          "memory",
          "ok",
          "物理内存余量充足",
          `可用内存 ${(e.memAvailable / GB).toFixed(1)} GB，当前无换页压力。`,
          `GlobalMemoryStatusEx → dwMemoryLoad = ${memUsedPct.toFixed(0)}%`,
          `${memUsedPct.toFixed(0)}% 已用`,
          "< 80%",
          null,
          false,
          false
        ),
    finding(
      "mem.expo",
      "memory",
      "info",
      "内存未运行在 EXPO 额定频率",
      "DDR5 当前以 4800 MT/s JEDEC 默认频率运行，额定 6000 MT/s，需在 BIOS 中开启 EXPO / XMP。",
      "Win32_PhysicalMemory.ConfiguredClockSpeed = 4800\nWin32_PhysicalMemory.Speed = 6000\n模组：2 × 16 GB DDR5",
      "4800 MT/s",
      "6000 MT/s（EXPO）",
      null,
      false,
      true
    ),
    finding(
      "mem.pagefile",
      "memory",
      "ok",
      "页面文件由系统自动托管",
      "C:\\pagefile.sys 由系统托管大小，当前峰值使用 2.1 GB。",
      "Win32_PageFileUsage → C:\\pagefile.sys · AllocatedBaseSize = 4864 MB · PeakUsage = 2150 MB",
      "系统托管",
      "系统托管",
      null,
      false,
      false
    ),
    // ── 显示与显卡
    catalogFinding(
      e,
      "gpu.hags",
      "display_gpu",
      "warn",
      "audit.gpu.enable_hags",
      "硬件加速 GPU 计划未开启",
      "开启后由 GPU 自主调度显存，可降低游戏与 3D 渲染的输入延迟。",
      "HKLM\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers\\HwSchMode = 1\nWDDM 3.1 · 驱动支持 HAGS：是",
      "关闭",
      "开启",
      true
    ),
    catalogFinding(
      e,
      "display.refresh",
      "display_gpu",
      "warn",
      "audit.display.max_refresh",
      "主显示器刷新率未达到面板上限",
      "DISPLAY1 当前以 60 Hz 运行，面板 EDID 声明支持 144 Hz。",
      "EnumDisplaySettings(\\\\.\\DISPLAY1)\n→ 2560 × 1440 @ 60 Hz\nEDID 最大刷新率 = 144 Hz（DisplayPort 1.4）",
      "60 Hz",
      "144 Hz",
      false
    ),
    finding(
      "gpu.driver",
      "display_gpu",
      "ok",
      "显卡驱动为近期稳定版本",
      "NVIDIA GeForce RTX 4080 SUPER · 驱动 572.16 WHQL，发布于 31 天内。",
      "Win32_VideoController.DriverVersion = 32.0.15.7216\nDriverDate = 2026-11-14",
      "572.16 WHQL",
      "≥ 570.x WHQL",
      null,
      false,
      false
    ),
    // ── 存储
    finding(
      "disk.capacity",
      "storage",
      "warn",
      "E:\\ 归档盘剩余空间不足 15%",
      "E:\\ ARCHIVE 仅剩 260 GB（13%），写入放大与碎片风险上升，建议在「深度清理 → 大文件透视」中处理。",
      "GetDiskFreeSpaceEx(E:\\)\n→ 总容量 2.00 TB · 可用 260 GB（13.0%）",
      "可用 13%",
      "可用 ≥ 15%",
      null,
      false,
      false
    ),
    finding(
      "disk.trim",
      "storage",
      "ok",
      "SSD TRIM 已启用",
      "NTFS 删除通知处于开启状态，SSD 可持续回收空闲块。",
      "fsutil behavior query DisableDeleteNotify\n→ NTFS DisableDeleteNotify = 0（已启用）",
      "已启用",
      "已启用",
      null,
      false,
      false
    ),
    finding(
      "disk.smart",
      "storage",
      "ok",
      "NVMe 健康状态良好",
      "可用备用空间 100%，已用寿命 3%，无不可纠正介质错误。",
      "MSFT_StorageReliabilityCounter (SYSTEM NVME)\n→ Wear = 3% · Temperature = 41°C · ReadErrorsUncorrected = 0",
      "磨损 3%",
      "磨损 < 80%",
      null,
      false,
      false
    ),
    // ── 网络
    catalogFinding(
      e,
      "net.throttling",
      "network",
      "warn",
      "audit.net.throttling_off",
      "多媒体网络限流索引处于默认值",
      "NetworkThrottlingIndex = 10 会在多媒体播放时限制非多媒体流量的包处理速率。",
      "HKLM\\...\\Multimedia\\SystemProfile\\NetworkThrottlingIndex = 0x0000000a\nSystemResponsiveness = 20",
      "10",
      "0xffffffff（关闭）",
      true
    ),
    finding(
      "net.dns",
      "network",
      "info",
      "DNS 解析延迟偏高",
      "当前首选 DNS 平均解析 68 ms，可考虑更换为就近的公共 DNS。",
      "Resolve-DnsName × 8 次\n→ 平均 68 ms · P95 112 ms · 服务器 192.168.1.1",
      "68 ms",
      "< 30 ms",
      null,
      false,
      false
    ),
    finding(
      "net.link",
      "network",
      "ok",
      "有线网卡协商速率正常",
      "Intel I226-V 以 2.5 Gbps 全双工连接，近 1 小时无丢包。",
      "Get-NetAdapter → Ethernet · LinkSpeed = 2.5 Gbps · FullDuplex = True",
      "2.5 Gbps",
      "≥ 1 Gbps",
      null,
      false,
      false
    ),
    // ── 启动与健康
    enabledStartup.length > 6
      ? finding(
          "boot.startup_count",
          "startup_health",
          "warn",
          "开机启动项偏多",
          `共 ${enabledStartup.length} 个启动项处于启用状态，可在「设备调优 → 启动项管理」按需禁用，改动自动备份到账本。`,
          `Run 键枚举（HKCU + HKLM + WOW6432Node）\n→ ${enabledStartup.map((s) => s.name).join(" · ")}`,
          `${enabledStartup.length} 个`,
          "≤ 6 个",
          null,
          false,
          false
        )
      : finding(
          "boot.startup_count",
          "startup_health",
          "ok",
          "开机启动项数量合理",
          `当前 ${enabledStartup.length} 个启动项处于启用状态。`,
          `Run 键枚举 → ${enabledStartup.map((s) => s.name).join(" · ") || "无"}`,
          `${enabledStartup.length} 个`,
          "≤ 6 个",
          null,
          false,
          false
        ),
    catalogFinding(
      e,
      "boot.fast_startup",
      "startup_health",
      "info",
      "audit.boot.disable_fast_startup",
      "快速启动导致关机不完全",
      "快速启动会在关机时休眠内核会话，可能导致驱动状态残留与双系统磁盘锁定。",
      "HKLM\\...\\Session Manager\\Power\\HiberbootEnabled = 1\npowercfg /a → 快速启动：可用",
      "开启",
      "关闭",
      true
    ),
    finding(
      "health.crash",
      "startup_health",
      "critical",
      "检测到意外关机与应用崩溃",
      "近 7 天出现 1 次 Kernel-Power 41 意外断电与 2 次应用崩溃；JARVIS 已在启动时完成账本崩溃自愈。",
      `Get-WinEvent System · Id 41 (Kernel-Power) × 1 · ${crashAt}\nGet-WinEvent Application · Id 1000 (Application Error) × 2\n  └ explorer.exe 0xc0000005 · msedgewebview2.exe 0x80000003`,
      "1 次意外关机 / 2 次崩溃",
      "0 次",
      null,
      false,
      false
    ),
  ];
}

export function createMockAuditReport(): AuditReport {
  const e = engine();
  const findings = buildDemoFindings(e);
  const count = (s: AuditSeverity) => findings.filter((f) => f.severity === s).length;
  const critical = count("critical");
  const warn = count("warn");
  const info = count("info");
  const score = Math.max(0, Math.min(100, 100 - critical * 10 - warn * 4 - info));
  return {
    report_id: nextId(e, "audit"),
    timestamp_ms: Date.now(),
    duration_ms: 1180 + Math.round(Math.random() * 360),
    health_score: score,
    ok_count: count("ok"),
    info_count: info,
    warn_count: warn,
    critical_count: critical,
    findings,
  };
}

export function mockApplyAuditFix(actionId: string): AuditFixResult {
  const e = engine();
  if (actionId === ACTION_POWER_PLAN) {
    const entry = changePlan(e, PLAN_HIGH, "体检修复 · 电源方案切至高性能", null);
    return {
      action_id: actionId,
      applied: entry !== null,
      ledger_entry_id: entry?.id ?? null,
      requires_reboot: false,
      message: entry
        ? `电源方案已由「${entry.previous_value}」切换至「高性能」，原方案已写入安全账本。`
        : "电源方案已处于高性能，无需修复。",
    };
  }
  if (actionId === ACTION_MEMORY) {
    const purge = runPurge(e, true);
    return {
      action_id: actionId,
      applied: true,
      ledger_entry_id: purge.ledger_entry_id,
      requires_reboot: false,
      message: `已深度释放 ${Math.round(purge.reclaimed_bytes / MB)} MB 内存（工作集 + Standby）。`,
    };
  }
  const fix = FIX_CATALOG[actionId];
  if (!fix) {
    throw new Error(`未知的修复动作：${actionId}`);
  }
  if (e.fixedActions.has(actionId)) {
    return {
      action_id: actionId,
      applied: false,
      ledger_entry_id: null,
      requires_reboot: false,
      message: "该项已修复，无需重复执行。",
    };
  }
  e.fixedActions.add(actionId);
  const entry = recordEntry(
    e,
    {
      category: "registry",
      title: `体检修复 · ${fix.title}`,
      target: fix.target,
      previous: fix.previous,
      applied: fix.applied,
      reversible: true,
    },
    () => {
      e.fixedActions.delete(actionId);
    }
  );
  return {
    action_id: actionId,
    applied: true,
    ledger_entry_id: entry.id,
    requires_reboot: fix.requiresReboot,
    message: fix.message,
  };
}

export function createMockTunerSnapshot(): TunerSnapshot {
  const e = engine();
  return structuredClone({
    power_plans: e.powerPlans,
    active_scene: e.activeScene,
    startup_items: e.startupItems,
    processes: e.processes,
    suppressed_pids: e.processes.filter((p) => p.suppressed).map((p) => p.pid),
    memory_available_bytes: e.memAvailable,
    memory_total_bytes: e.memTotal,
    protected_rule_count: 42,
  });
}

export function mockSetPowerPlan(guid: string): TunerActionResult {
  const e = engine();
  if (!e.powerPlans.some((p) => p.guid === guid)) {
    throw new Error("未找到该电源方案");
  }
  const entry = changePlan(e, guid, `切换电源方案 · ${planName(e, guid)}`, null);
  return {
    ok: true,
    message: entry
      ? `电源方案已切换至「${planName(e, guid)}」，原方案「${entry.previous_value}」已写入账本。`
      : `电源方案已是「${planName(e, guid)}」。`,
    ledger_entry_id: entry?.id ?? null,
    checkpoint_id: null,
  };
}

export function mockPurgeMemory(includeStandby: boolean): MemoryPurgeResult {
  return runPurge(engine(), includeStandby);
}

export function mockSetStartupItemEnabled(
  id: string,
  enabled: boolean
): TunerActionResult {
  const e = engine();
  const item = e.startupItems.find((s) => s.id === id);
  if (!item) throw new Error("未找到该启动项");
  if (item.enabled === enabled) {
    return {
      ok: true,
      message: `「${item.name}」已处于${enabled ? "启用" : "禁用"}状态。`,
      ledger_entry_id: null,
      checkpoint_id: null,
    };
  }
  item.enabled = enabled;
  const entry = recordEntry(
    e,
    {
      category: "startup_item",
      title: `${enabled ? "启用" : "禁用"}启动项 · ${item.name}`,
      target: `${item.location}\\${item.name}`,
      previous: enabled ? "已禁用" : "已启用",
      applied: enabled ? "已启用" : "已禁用（值已备份至账本）",
      reversible: true,
    },
    () => {
      item.enabled = !enabled;
    }
  );
  return {
    ok: true,
    message: enabled
      ? `已恢复启动项「${item.name}」。`
      : `已禁用启动项「${item.name}」，原注册表值已备份，可在安全账本一键还原。`,
    ledger_entry_id: entry.id,
    checkpoint_id: null,
  };
}

export function mockSetProcessSuppressed(
  pid: number,
  suppressed: boolean
): TunerActionResult {
  const e = engine();
  const proc = e.processes.find((p) => p.pid === pid);
  if (!proc) throw new Error(`进程 PID ${pid} 已退出`);
  if (proc.protected) {
    throw new Error(`「${proc.name}」受保护：${proc.protection_reason ?? "系统关键进程"}`);
  }
  if (proc.suppressed === suppressed) {
    return {
      ok: true,
      message: `「${proc.name}」状态未变化。`,
      ledger_entry_id: null,
      checkpoint_id: null,
    };
  }
  const entry = changeSuppression(e, proc, suppressed, null);
  return {
    ok: true,
    message: suppressed
      ? `已对「${proc.name}」启用 EcoQoS 效率模式，后台能耗与调度优先级下调。`
      : `已解除「${proc.name}」的 EcoQoS 抑制。`,
    ledger_entry_id: entry.id,
    checkpoint_id: null,
  };
}

export function mockApplyScenePreset(preset: ScenePresetId): TunerActionResult {
  const e = engine();
  const def = SCENE_DEFS[preset];
  const prevScene = e.activeScene;
  const checkpointId = nextId(e, "cp");
  const entryIds: string[] = [];

  const sceneEntry = recordEntry(
    e,
    {
      category: "scene_preset",
      title: `场景切换 · ${def.label}`,
      target: "JARVIS Scene Engine",
      previous: SCENE_DEFS[prevScene].label,
      applied: def.label,
      reversible: true,
      checkpointId,
    },
    () => {
      e.activeScene = prevScene;
    }
  );
  e.activeScene = preset;
  entryIds.push(sceneEntry.id);

  const planEntry = changePlan(
    e,
    def.plan,
    `场景切换 · 电源方案切至${planName(e, def.plan)}`,
    checkpointId
  );
  if (planEntry) entryIds.push(planEntry.id);

  for (const proc of e.processes) {
    if (proc.protected) continue;
    const want = def.suppress.includes(proc.name);
    if (proc.suppressed !== want) {
      entryIds.push(changeSuppression(e, proc, want, checkpointId).id);
    }
  }

  e.checkpoints.push({
    id: checkpointId,
    name: `场景切换 · ${def.label}`,
    created_at_ms: Date.now(),
    entry_ids: entryIds,
    rolled_back: false,
  });

  return {
    ok: true,
    message: `已切换至「${def.label}」场景（${entryIds.length} 项改动），已写入检查点，可随时整组回滚。`,
    ledger_entry_id: sceneEntry.id,
    checkpoint_id: checkpointId,
  };
}

export function createMockLedgerSnapshot(): LedgerSnapshot {
  const e = engine();
  return structuredClone({
    session_id: e.sessionId,
    entries: e.entries,
    checkpoints: e.checkpoints,
    last_crash_recovery: e.crash,
  });
}

function rollbackOne(e: DemoEngine, id: string, out: RollbackOutcome): void {
  const entry = e.entries.find((x) => x.id === id);
  if (!entry) {
    out.errors.push(`未找到账本记录 ${id}`);
    return;
  }
  if (!entry.reversible || entry.status !== "applied") {
    out.skipped_ids.push(id);
    return;
  }
  try {
    e.undo.get(id)?.();
    e.undo.delete(id);
    entry.status = "rolled_back";
    out.rolled_back_ids.push(id);
  } catch (err) {
    entry.status = "failed";
    entry.error = err instanceof Error ? err.message : "回滚失败";
    out.errors.push(`${entry.title}：${entry.error}`);
  }
}

function syncCheckpointFlags(e: DemoEngine): void {
  for (const cp of e.checkpoints) {
    if (cp.rolled_back) continue;
    const members = e.entries.filter((x) => cp.entry_ids.includes(x.id));
    if (members.length > 0 && members.every((x) => x.status !== "applied")) {
      cp.rolled_back = true;
    }
  }
}

export function mockRollbackLedgerEntry(entryId: string): RollbackOutcome {
  const e = engine();
  const out: RollbackOutcome = { rolled_back_ids: [], skipped_ids: [], errors: [] };
  rollbackOne(e, entryId, out);
  syncCheckpointFlags(e);
  return out;
}

export function mockRollbackCheckpoint(checkpointId: string): RollbackOutcome {
  const e = engine();
  const out: RollbackOutcome = { rolled_back_ids: [], skipped_ids: [], errors: [] };
  const cp = e.checkpoints.find((c) => c.id === checkpointId);
  if (!cp) {
    out.errors.push(`未找到检查点 ${checkpointId}`);
    return out;
  }
  for (const id of [...cp.entry_ids].reverse()) {
    rollbackOne(e, id, out);
  }
  cp.rolled_back = true;
  return out;
}


// ── Phase 3 · Offline demo AI cortex & voice pipeline ────────────────────────
// Rule-based local Q&A that walks the same contract as the daemon: read-only
// probes run automatically (tool traces), every write becomes an
// `AiPendingApproval` that only executes after an explicit confirm, and each
// executed approval lands in the demo ledger with a real entry id.

interface DemoApprovalRecord {
  approval: AiPendingApproval;
  execute: () => { message: string; ledgerEntryId: string | null };
}

interface DemoAiState {
  config: AiConfig;
  history: AiChatMessage[];
  approvals: Map<string, DemoApprovalRecord>;
  seq: number;
  voiceTurn: number;
  captureStartedAt: number | null;
}

let demoAi: DemoAiState | null = null;

function aiState(): DemoAiState {
  if (!demoAi) {
    demoAi = {
      config: { ...DEFAULT_AI_CONFIG },
      history: [],
      approvals: new Map(),
      seq: 0,
      voiceTurn: 0,
      captureStartedAt: null,
    };
  }
  return demoAi;
}

function aiId(s: DemoAiState, prefix: string): string {
  s.seq += 1;
  return `${prefix}-${s.seq.toString(36)}${Date.now().toString(36).slice(-5)}`;
}

function probe(toolName: string, summary: string, minMs: number, maxMs: number): AiToolTrace {
  return {
    tool_name: toolName,
    summary,
    duration_ms: Math.round(minMs + Math.random() * (maxMs - minMs)),
    ok: true,
  };
}

interface ApprovalInput {
  toolName: string;
  title: string;
  description: string;
  risk: CleanRiskLevel;
  reversible: boolean;
  args: Record<string, unknown>;
}

function propose(
  s: DemoAiState,
  input: ApprovalInput,
  execute: DemoApprovalRecord["execute"]
): AiPendingApproval {
  const approval: AiPendingApproval = {
    id: aiId(s, "apv"),
    tool_name: input.toolName,
    title: input.title,
    description: input.description,
    risk: input.risk,
    reversible: input.reversible,
    arguments_json: JSON.stringify(input.args, null, 2),
    status: "pending",
    result_message: null,
    ledger_entry_id: null,
  };
  s.approvals.set(approval.id, { approval, execute });
  return approval;
}

interface DemoReply {
  content: string;
  traces: AiToolTrace[];
  approvals: AiPendingApproval[];
}

const PRESET_WORDS: Array<[RegExp, ScenePresetId]> = [
  [/专注|focus|工作模式|写代码|学习/i, "focus"],
  [/性能|游戏|performance|渲染|编译/i, "performance"],
  [/静音|安静|quiet|省电|续航|会议/i, "quiet"],
  [/均衡|平衡|balanced|恢复默认/i, "balanced"],
];

function replyScene(s: DemoAiState, prompt: string): DemoReply {
  const preset = PRESET_WORDS.find(([re]) => re.test(prompt))?.[1] ?? "focus";
  const def = SCENE_DEFS[preset];
  const e = engine();
  const traces = [
    probe("get_tuner_state", `当前场景 ${SCENE_DEFS[e.activeScene].label} · 电源方案 ${activePlan(e).name}`, 14, 38),
  ];
  if (e.activeScene === preset) {
    return {
      content: `当前已经处于 **${def.label}** 场景，无需重复切换。\n\n如需撤销之前的场景改动，可以在「安全账本」里整组回滚对应检查点。`,
      traces,
      approvals: [],
    };
  }
  const suppress = def.suppress.length
    ? def.suppress.map((n) => `\`${n}\``).join("、")
    : "无（全部恢复正常调度）";
  const content = [
    `### 场景切换预案 · ${def.label}`,
    `我读取了当前调优状态：场景为 **${SCENE_DEFS[e.activeScene].label}**，电源方案「${activePlan(e).name}」。切换后将发生：`,
    "",
    `1. 电源方案切至「${planName(e, def.plan)}」`,
    `2. 对后台进程启用 EcoQoS 效率模式：${suppress}`,
    "3. 全部改动写入同一个检查点，可一键整组回滚",
    "",
    "该操作会修改系统设置，请在下方审批卡确认后执行。",
  ].join("\n");
  const approval = propose(
    s,
    {
      toolName: "apply_scene_preset",
      title: `切换至「${def.label}」场景`,
      description: `调整电源方案并对 ${def.suppress.length} 个后台进程启用 EcoQoS，所有改动写入检查点。`,
      risk: "safe",
      reversible: true,
      args: { preset },
    },
    () => {
      const res = mockApplyScenePreset(preset);
      return { message: res.message, ledgerEntryId: res.ledger_entry_id };
    }
  );
  return { content, traces, approvals: [approval] };
}

function replyMemory(s: DemoAiState): DemoReply {
  const e = engine();
  const usedPct = Math.round((1 - e.memAvailable / e.memTotal) * 100);
  const heavy = e.processes
    .filter((p) => !p.protected)
    .sort((a, b) => b.memory_bytes - a.memory_bytes)
    .slice(0, 3);
  const traces = [
    probe("get_telemetry", `内存占用 ${usedPct}% · 可用 ${formatBytes(e.memAvailable)}`, 8, 22),
    probe("get_tuner_state", `可治理进程 ${e.processes.filter((p) => !p.protected).length} 个`, 12, 34),
  ];
  const content = [
    `### 内存释放评估`,
    `当前物理内存 **${formatBytes(e.memTotal)}**，已用 **${usedPct}%**，可用 ${formatBytes(e.memAvailable)}。占用最高的后台进程：`,
    "",
    ...heavy.map((p) => `- \`${p.name}\` · ${formatBytes(p.memory_bytes)}（PID ${p.pid}）`),
    "",
    "**执行后的影响：**",
    "- 裁剪各进程工作集并清空 Standby 待机列表，通常可回收 2–4 GB",
    "- 常用程序首次切回时会有短暂冷启动（约 1–2 秒）",
    "- 不会结束任何进程，也不会丢失未保存的数据",
    "",
    "内存释放无法回滚，但会记录到安全账本，确认后执行。",
  ].join("\n");
  const approval = propose(
    s,
    {
      toolName: "purge_memory",
      title: "深度释放内存（工作集 + Standby）",
      description: "裁剪后台进程工作集并清空 Standby 待机列表，不结束任何进程。",
      risk: "moderate",
      reversible: false,
      args: { include_standby: true },
    },
    () => {
      const res = runPurge(engine(), true);
      return {
        message: `已回收 ${Math.round(res.reclaimed_bytes / MB).toLocaleString()} MB，可用内存 ${formatBytes(res.after_available_bytes)}。${res.note}`,
        ledgerEntryId: res.ledger_entry_id,
      };
    }
  );
  return { content, traces, approvals: [approval] };
}

function proposeClean(
  s: DemoAiState,
  scan: CleanScanResult,
  ids: string[],
  risk: CleanRiskLevel,
  title: string,
  description: string
): AiPendingApproval {
  return propose(
    s,
    {
      toolName: "execute_clean",
      title,
      description,
      risk,
      reversible: false,
      args: { category_ids: ids, extra_paths: [], mode: "recycle_bin" },
    },
    () => {
      const res = createMockCleanExecute(
        { category_ids: ids, extra_paths: [], mode: "recycle_bin" },
        scan
      );
      const entry = recordEntry(engine(), {
        category: "cleaner",
        title: `AI 审批 · 深度清理 ${ids.length} 个分类移入回收站`,
        target: "Windows 回收站",
        previous: null,
        applied: `已移入回收站 ${formatBytes(res.total_freed_bytes)} · ${res.total_deleted_files.toLocaleString()} 个文件`,
        reversible: false,
        autoRestore: false,
      });
      return {
        message: `已移入回收站 ${res.total_deleted_files.toLocaleString()} 个文件，共 ${formatBytes(res.total_freed_bytes)}${
          res.total_skipped_files > 0 ? `，${res.total_skipped_files} 个占用中的文件已安全跳过` : ""
        }。`,
        ledgerEntryId: entry.id,
      };
    }
  );
}

function replyCleaner(s: DemoAiState): DemoReply {
  const scan = createMockCleanerScan();
  const safe = scan.categories.filter((c) => c.risk === "safe" && c.default_selected);
  const caution = scan.categories.filter((c) => c.risk === "caution");
  const moderate = scan.categories.filter((c) => c.risk === "moderate");
  const safeBytes = safe.reduce((a, c) => a + c.total_bytes, 0);
  const traces = [
    probe("scan_cleaner", `${scan.categories.length} 个分类 · ${formatBytes(scan.total_bytes)}`, 160, 260),
  ];
  const content = [
    `### 缓存扫描结果`,
    `只读扫描共发现 **${scan.categories.length}** 个可清理分类，合计 ${formatBytes(scan.total_bytes)}。其中可以放心清理的安全项：`,
    "",
    ...safe.map(
      (c) => `- **${c.name}** · ${formatBytes(c.total_bytes)} · ${c.file_count.toLocaleString()} 个文件`
    ),
    "",
    `安全项合计约 **${formatBytes(safeBytes)}**，删除后会自动重建，不影响任何软件使用。`,
    "",
    "**需要你自己判断的：**",
    ...moderate.map((c) => `- ${c.name}：${c.description}`),
    ...caution.map((c) => `- ${c.name}：可能包含聊天图片与文件，建议先在对应软件内确认`),
    "",
    "两张审批卡均以「移入回收站」方式执行，可从回收站手动还原。",
  ].join("\n");
  const approvals = [
    proposeClean(
      s,
      scan,
      safe.map((c) => c.id),
      "moderate",
      `清理 ${safe.length} 个安全缓存分类（约 ${formatBytes(safeBytes)}）`,
      "系统临时文件、更新缓存、着色器与浏览器缓存等，会自动重建。"
    ),
  ];
  if (caution.length > 0) {
    approvals.push(
      proposeClean(
        s,
        scan,
        caution.map((c) => c.id),
        "caution",
        `清理即时通讯媒体缓存（${formatBytes(caution.reduce((a, c) => a + c.total_bytes, 0))}）`,
        "包含聊天图片、视频与文件缓存，清理后需重新下载，请谨慎确认。"
      )
    );
  }
  return { content, traces, approvals };
}

function replyAudit(s: DemoAiState): DemoReply {
  const report = createMockAuditReport();
  const rank = (sev: AuditSeverity) => (sev === "critical" ? 0 : sev === "warn" ? 1 : 2);
  const issues = report.findings
    .filter((f) => f.severity === "warn" || f.severity === "critical")
    .sort((a, b) => rank(a.severity) - rank(b.severity));
  const traces = [
    probe("get_telemetry", "采集 CPU / 内存 / 磁盘实时读数", 8, 20),
    probe("run_audit", `健康评分 ${report.health_score} · ${issues.length} 个待处理问题`, 150, 230),
  ];
  if (issues.length === 0) {
    return {
      content: `### 体检结论 · 健康评分 ${report.health_score}\n\n六维体检未发现需要处理的问题，当前配置已经很健康。保持定期清理缓存即可。`,
      traces,
      approvals: [],
    };
  }
  const content = [
    `### 体检结论 · 健康评分 ${report.health_score}`,
    `本次六维体检耗时 ${report.duration_ms} ms：严重 **${report.critical_count}** · 警告 **${report.warn_count}** · 提示 ${report.info_count}。按优先级排序：`,
    "",
    ...issues
      .slice(0, 4)
      .map(
        (f, i) =>
          `${i + 1}. **${f.title}** — ${f.summary}（当前 \`${f.current_value}\` → 建议 \`${f.recommended_value}\`）`
      ),
    "",
    "**优化建议：**",
    "- 先处理可一键修复的项，每次修改都会写入安全账本，随时可回滚",
    "- 标注需要重启的项，建议在下次关机前统一处理",
    "- 修复完成后重新体检，确认评分回升",
  ].join("\n");
  const target = issues.find((f) => f.fixable && f.fix_action_id);
  const approvals: AiPendingApproval[] = [];
  if (target?.fix_action_id) {
    const actionId = target.fix_action_id;
    approvals.push(
      propose(
        s,
        {
          toolName: "apply_audit_fix",
          title: `修复：${target.title}`,
          description: `${target.current_value} → ${target.recommended_value}${
            target.requires_reboot ? "（需重启生效）" : ""
          }`,
          risk: target.requires_reboot || target.requires_admin ? "moderate" : "safe",
          reversible: true,
          args: { action_id: actionId },
        },
        () => {
          const res = mockApplyAuditFix(actionId);
          return { message: res.message, ledgerEntryId: res.ledger_entry_id };
        }
      )
    );
  }
  return { content, traces, approvals };
}

function replyStartup(s: DemoAiState): DemoReply {
  const e = engine();
  const enabled = e.startupItems.filter((it) => it.enabled);
  const traces = [probe("get_tuner_state", `启动项 ${e.startupItems.length} 个 · 已启用 ${enabled.length} 个`, 12, 30)];
  const pick = ["hkcu-teams", "hkcu-docker", "hkcu-steam", "hkcu-onedrive"]
    .map((id) => enabled.find((it) => it.id === id))
    .find((it) => it !== undefined);
  const content = [
    `### 开机启动项分析`,
    `当前共有 **${enabled.length}** 个已启用的启动项：`,
    "",
    ...enabled.map((it) => `- ${it.name}${it.requires_admin ? "（需管理员）" : ""}`),
    "",
    pick
      ? `建议优先禁用 **${pick.name}**：开机自启收益低、拖慢登录。禁用会备份原注册表值，可随时还原。`
      : "常见的高开销启动项都已禁用，暂无进一步建议。",
  ].join("\n");
  const approvals: AiPendingApproval[] = [];
  if (pick) {
    approvals.push(
      propose(
        s,
        {
          toolName: "set_startup_item_enabled",
          title: `禁用启动项「${pick.name}」`,
          description: `${pick.location} · 原值备份至安全账本`,
          risk: "safe",
          reversible: true,
          args: { id: pick.id, enabled: false },
        },
        () => {
          const res = mockSetStartupItemEnabled(pick.id, false);
          return { message: res.message, ledgerEntryId: res.ledger_entry_id };
        }
      )
    );
  }
  return { content, traces, approvals };
}

function replyLedger(): DemoReply {
  const e = engine();
  const recent = [...e.entries].sort((a, b) => b.timestamp_ms - a.timestamp_ms).slice(0, 5);
  const statusLabel: Record<LedgerEntry["status"], string> = {
    pending: "待执行",
    applied: "已生效",
    rolled_back: "已回滚",
    failed: "失败",
  };
  return {
    content: [
      `### 安全账本摘要`,
      `本会话 \`${e.sessionId}\` 共记录 **${e.entries.length}** 条改动，最近 ${recent.length} 条：`,
      "",
      ...recent.map(
        (x) =>
          `- **${x.title}** · ${statusLabel[x.status]}${x.reversible ? " · 可回滚" : ""}（\`${x.id}\`）`
      ),
      "",
      "回滚需要在「安全账本」页面手动操作，我不会自动撤销任何改动。",
    ].join("\n"),
    traces: [probe("get_ledger", `${e.entries.length} 条记录 · ${e.checkpoints.length} 个检查点`, 6, 16)],
    approvals: [],
  };
}

function replyCommands(): DemoReply {
  return {
    content: [
      "### 常用只读诊断命令",
      "下面这些命令只读取信息、不修改系统，可以放心在终端里运行：",
      "",
      "```powershell",
      "powercfg /list                 # 查看电源方案",
      "Get-CimInstance Win32_StartupCommand | Select Name, Command",
      "Get-Process | Sort WS -Descending | Select -First 8 Name, WS",
      "```",
      "",
      "需要修改系统时直接告诉我目标，我会生成审批卡让你确认。",
    ].join("\n"),
    traces: [],
    approvals: [],
  };
}

function replyGreeting(): DemoReply {
  return {
    content: [
      "### 你好，我是 JARVIS 神经中枢",
      "我运行在本机，直接通过你配置的 API 调用大模型，不依赖任何外部插件。我可以：",
      "",
      "1. **读取实时状态**：遥测、体检、清理扫描、调优状态与安全账本（只读，自动执行）",
      "2. **给出建议**：结合实测数据解释问题、排定优先级",
      "3. **代你执行**：清理、释放内存、切换场景、修复体检项——每一步都先生成审批卡，你确认后才执行并记账",
      "",
      "试试下方的快捷指令，或按住麦克风直接说话。",
    ].join("\n"),
    traces: [],
    approvals: [],
  };
}

function replyDefault(prompt: string): DemoReply {
  const short = prompt.length > 40 ? `${prompt.slice(0, 40)}…` : prompt;
  return {
    content: [
      `收到：「${short}」。`,
      "",
      "当前是**离线演示引擎**，只能理解与本机优化相关的指令。连接守护进程并配置 API 后，我会把问题交给你选择的大模型完整回答。",
      "",
      "你可以试试：",
      "- 结合当前体检报告给出优化建议",
      "- 扫描有哪些缓存可以安全清理",
      "- 帮我释放内存并说明影响",
      "- 切换到专注工作模式",
    ].join("\n"),
    traces: [],
    approvals: [],
  };
}

function routeDemoPrompt(s: DemoAiState, prompt: string): DemoReply {
  // Match desktop requests before broad "模式" / "体检" rules can propose unrelated changes.
  const uri = prompt.match(/ms-settings:(?:display-advancedgraphics|display-advanced|powersleep|gaming-gamemode)(?=）)/)?.[0];
  if (uri) {
    const approval = propose(s, {
      toolName: "cu_open_windows_settings",
      title: "桌面操控 · 打开 Windows 系统设置页",
      description: "仅演示打开页面的审批流程，不会修改 Windows 设置。",
      risk: "safe",
      reversible: false,
      args: { uri },
    }, () => ({ message: "演示完成，未打开本机设置。", ledgerEntryId: null }));
    return {
      content: "离线演示无法读取本机配置。连接后，Jarvis 会先核查系统状态，再申请打开对应的设置页。操作控件需要另行确认。",
      traces: [],
      approvals: [approval],
    };
  }
  if (prompt.includes("inspect_desktop_windows")) {
    return {
      content: "离线演示无法读取本机窗口。连接后，Jarvis 会列出可整理的窗口，等你选择后再申请最小化或聚焦。",
      traces: [],
      approvals: [],
    };
  }
  if (/场景|模式|专注|静音|均衡|focus|quiet|balanced|performance/i.test(prompt)) {
    return replyScene(s, prompt);
  }
  if (/内存|ram|standby|卡顿/i.test(prompt)) return replyMemory(s);
  if (/缓存|清理|垃圾|磁盘空间|cache|clean/i.test(prompt)) return replyCleaner(s);
  if (/体检|优化|建议|诊断|健康|故障|audit/i.test(prompt)) return replyAudit(s);
  if (/启动项|开机|自启|startup/i.test(prompt)) return replyStartup(s);
  if (/账本|回滚|记录|撤销|ledger/i.test(prompt)) return replyLedger();
  if (/命令|powershell|cmd|终端|脚本/i.test(prompt)) return replyCommands();
  if (/你好|您好|hello|^hi\b|是谁|能做什么|帮助|help|介绍/i.test(prompt)) return replyGreeting();
  return replyDefault(prompt);
}

const PROVIDER_LABEL: Record<AiConfig["provider"], string> = {
  open_ai_compatible: "OpenAI 兼容",
  anthropic: "Anthropic",
  minimax: "MiniMax",
};

function isLocalEndpoint(url: string): boolean {
  return /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?/i.test(url.trim());
}

export function createMockAiConfig(): AiConfig {
  return { ...aiState().config };
}

export function mockUpdateAiConfig(config: AiConfig): AiConfig {
  const s = aiState();
  s.config = {
    ...config,
    temperature_pct: Math.max(0, Math.min(200, Math.round(config.temperature_pct))),
  };
  return { ...s.config };
}

export function mockTestAiConnection(): AiTestResult {
  const cfg = aiState().config;
  if (!cfg.base_url.trim()) {
    return { ok: false, latency_ms: 0, model: cfg.model, message: "Base URL 为空，请先填写接口地址。" };
  }
  if (!cfg.api_key.trim() && !isLocalEndpoint(cfg.base_url)) {
    return {
      ok: false,
      latency_ms: 0,
      model: cfg.model,
      message: `未填写 ${PROVIDER_LABEL[cfg.provider]} API Key。演示态下仍可使用离线演示引擎对话。`,
    };
  }
  return {
    ok: true,
    latency_ms: Math.round(180 + Math.random() * 260),
    model: cfg.model,
    message: "演示态：配置格式校验通过（未发起真实网络请求），连接守护进程后将实测连通性。",
  };
}

export function createMockAiHistory(): AiChatMessage[] {
  return structuredClone(aiState().history);
}

export function mockClearAiHistory(): { message: string } {
  const s = aiState();
  s.history = [];
  s.approvals.clear();
  return { message: "演示态：会话历史已清空" };
}

export function mockSendAiMessage(prompt: string, includeSystemContext: boolean): AiChatResponse {
  const s = aiState();
  const text = prompt.trim();
  if (!text) throw new Error("消息内容为空");
  const now = Date.now();
  s.history.push({
    id: aiId(s, "msg"),
    role: "user",
    content: text,
    timestamp_ms: now,
    tool_traces: [],
    approvals: [],
  });

  const reply = routeDemoPrompt(s, text);
  const traces = [...reply.traces];
  let content = reply.content;
  if (includeSystemContext) {
    const tel = createMockTelemetry();
    const memPct = Math.round((tel.memory_used_bytes / tel.memory_total_bytes) * 100);
    if (!traces.some((t) => t.tool_name === "get_telemetry")) {
      traces.unshift(probe("get_telemetry", "附带实时系统上下文快照", 6, 14));
    }
    content = `> 已附带实时上下文：CPU ${tel.cpu_usage_pct.toFixed(0)}% · 内存 ${memPct}% · 进程 ${tel.process_count}\n\n${content}`;
  }

  const message: AiChatMessage = {
    id: aiId(s, "msg"),
    role: "assistant",
    content,
    timestamp_ms: Date.now(),
    tool_traces: traces,
    approvals: reply.approvals,
  };
  s.history.push(message);
  return {
    message: structuredClone(message),
    used_fallback: true,
    provider_note: "离线演示引擎 · 未调用外部大模型",
  };
}

export function mockResolveAiApproval(approvalId: string, approve: boolean): AiPendingApproval {
  const s = aiState();
  const record = s.approvals.get(approvalId);
  if (!record) throw new Error("未找到该审批，可能会话已被清空");
  const a = record.approval;
  if (a.status !== "pending") throw new Error("该审批已处理，不能重复执行");
  if (!approve) {
    a.status = "rejected";
    a.result_message = "已拒绝，未对系统做任何修改。";
  } else {
    try {
      const out = record.execute();
      a.status = "executed";
      a.result_message = out.message;
      a.ledger_entry_id = out.ledgerEntryId;
    } catch (err) {
      a.status = "failed";
      a.result_message = err instanceof Error ? err.message : "执行失败";
    }
  }
  return { ...a };
}

const DEMO_TRANSCRIPTS: Array<{ raw: string; text: string; hotwords: number }> = [
  { raw: "嗯那个帮我扫描一下有哪些缓存可以安全清理", text: "帮我扫描一下有哪些缓存可以安全清理。", hotwords: 1 },
  { raw: "结合当前的体检报告呃给出优化建议", text: "结合当前体检报告给出优化建议。", hotwords: 1 },
  { raw: "帮我释放一下内存然后说明一下影响", text: "帮我释放内存并说明影响。", hotwords: 0 },
  { raw: "就是切换到专注工作模式吧", text: "切换到专注工作模式。", hotwords: 1 },
];

function nextTranscript(durationMs: number): VoiceTranscribeResult {
  const s = aiState();
  const pick = DEMO_TRANSCRIPTS[s.voiceTurn % DEMO_TRANSCRIPTS.length];
  s.voiceTurn += 1;
  return {
    text: pick.text,
    raw_text: pick.raw,
    mode_used: s.config.stt_mode,
    duration_ms: Math.max(0, Math.round(durationMs)),
    hotwords_applied: pick.hotwords,
  };
}

export function mockVoiceStartCapture(): VoiceCaptureState {
  const s = aiState();
  s.captureStartedAt = Date.now();
  return { recording: true, duration_ms: 0, rms_level: 0.04, device_name: "演示麦克风阵列（虚拟）" };
}

export function mockVoiceStopAndTranscribe(): VoiceTranscribeResult {
  const s = aiState();
  if (s.captureStartedAt === null) throw new Error("当前没有进行中的录音");
  const duration = Date.now() - s.captureStartedAt;
  s.captureStartedAt = null;
  return nextTranscript(duration);
}

export function mockVoiceTranscribeAudio(wavBase64: string): VoiceTranscribeResult {
  const bytes = Math.floor((wavBase64.length * 3) / 4);
  const durationMs = Math.max(0, ((bytes - 44) / 32000) * 1000);
  if (durationMs < 300) throw new Error("录音过短（不足 0.3 秒），请说完整一句话");
  return nextTranscript(durationMs);
}

/** Spoken-Chinese cleanup: strip Markdown, code and symbols that read badly aloud. */
function polishForSpeech(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, "（代码片段略）。")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/^\s{0,3}#{1,6}\s*/gm, "")
    .replace(/^\s*>\s?/gm, "")
    .replace(/^\s*(?:[-*+]|\d+[.)])\s+/gm, "")
    .replace(/\*\*|__|\*/g, "")
    .replace(/\s*→\s*/g, "，调整为")
    .replace(/\s*[·|]\s*/g, "，")
    .replace(/[（(]\s*[)）]/g, "")
    .split(/\n+/)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => (/[。！？!?；;：:，,]$/.test(line) ? line : `${line}。`))
    .join("")
    .replace(/[：:]。/g, "：")
    .slice(0, 900);
}

export function mockVoiceSpeak(text: string): VoiceSpeakResult {
  const polished = polishForSpeech(text);
  const sentences = polished
    .split(/(?<=[。！？!?；;])/)
    .map((x) => x.trim())
    .filter((x) => x.length > 0);
  const mode = aiState().config.tts_mode;
  const note =
    mode === "cloud_api"
      ? "演示态：未调用云端 TTS，已回退浏览器中文朗读"
      : mode === "local_sapi"
        ? "演示态：未连接守护进程，Windows 本地语音已回退浏览器朗读"
        : "浏览器中文朗读";
  return {
    mode_used: "browser_speech",
    polished_text: polished,
    sentences,
    audio_base64: null,
    audio_mime: null,
    spoken_locally: false,
    note,
  };
}

// ── Phase 4 · Offline demo game resource scheduler ───────────────────────────
// Stateful simulation of the daemon's GameOrchestrator. Session entry/exit writes
// into the shared Phase 2 ledger engine (game_session / power_plan / process /
// gpu_preference) so the ledger page can audit and roll back every change.

interface DemoGameState {
  guardEnabled: boolean;
  mode: GameGuardMode;
  exitGrace: number;
  topology: CpuTopologyInfo;
  gpu: GpuPolicySummary;
  library: GameProfile[];
  session: ActiveGameSession | null;
  anticheat: ProtectedRuleEntry[];
  peripheral: ProtectedRuleEntry[];
  whitelist: string[];
  lastEvent: string | null;
  pidSeed: number;
}

function demoTopology(): CpuTopologyInfo {
  // AMD Ryzen 7 3700X: 8 cores / 16 threads split across two L3 cache domains.
  const cores: LogicalCpuInfo[] = Array.from({ length: 16 }, (_, logical) => {
    const physical = Math.floor(logical / 2);
    return {
      logical_id: logical,
      physical_core_id: physical,
      ccd_index: physical < 4 ? 0 : 1,
      is_smt_sibling: logical % 2 === 1,
      efficiency_class: 0,
      kind: "unified",
    };
  });
  return {
    brand: "AMD Ryzen 7 3700X 8-Core Processor",
    logical_count: 16,
    physical_count: 8,
    ccd_count: 2,
    has_hybrid_cores: false,
    cores,
  };
}

function demoGame(
  id: string,
  name: string,
  exePath: string,
  source: string,
  overrides: Partial<GameProfile> = {}
): GameProfile {
  const exeName = exePath.split("\\").pop() ?? exePath;
  return {
    id,
    name,
    exe_name: exeName,
    exe_path: exePath,
    source,
    enabled: true,
    cpu_policy: "all_cores",
    custom_core_mask: null,
    priority_boost: true,
    suppress_background: true,
    gpu_high_perf: true,
    disable_fso: false,
    power_plan_boost: true,
    ...overrides,
  };
}

const DEMO_SCAN_CATALOG: GameProfile[] = [
  demoGame(
    "steam-730",
    "Counter-Strike 2",
    "D:\\SteamLibrary\\steamapps\\common\\Counter-Strike Global Offensive\\game\\bin\\win64\\cs2.exe",
    "steam",
    { cpu_policy: "physical_no_smt", disable_fso: true }
  ),
  demoGame(
    "wegame-2001918",
    "黑神话：悟空",
    "D:\\WeGameApps\\rail_apps\\BlackMythWukong\\b1\\Binaries\\Win64\\b1-Win64-Shipping.exe",
    "wegame",
    { cpu_policy: "all_cores", suppress_background: true }
  ),
  demoGame(
    "epic-fortnite",
    "Fortnite",
    "C:\\Program Files\\Epic Games\\Fortnite\\FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe",
    "epic",
    { cpu_policy: "primary_ccd_only", power_plan_boost: false }
  ),
  demoGame(
    "steam-1172470",
    "Apex Legends",
    "D:\\SteamLibrary\\steamapps\\common\\Apex Legends\\r5apex.exe",
    "steam",
    { cpu_policy: "physical_no_smt", disable_fso: true }
  ),
  demoGame(
    "wegame-valorant",
    "无畏契约",
    "D:\\WeGameApps\\VALORANT\\live\\ShooterGame\\Binaries\\Win64\\VALORANT-Win64-Shipping.exe",
    "wegame",
    { cpu_policy: "primary_ccd_only" }
  ),
  demoGame(
    "epic-rocketleague",
    "Rocket League",
    "C:\\Program Files\\Epic Games\\rocketleague\\Binaries\\Win64\\RocketLeague.exe",
    "epic",
    { priority_boost: false, suppress_background: false, power_plan_boost: false }
  ),
];

function rule(pattern: string, group: string, label: string): ProtectedRuleEntry {
  return { pattern, group, label, user_added: false };
}

function createDemoGameState(): DemoGameState {
  const now = Date.now();
  return {
    guardEnabled: true,
    mode: "smart",
    exitGrace: 5,
    topology: demoTopology(),
    gpu: {
      adapter_name: "NVIDIA GeForce RTX 4070 Ti SUPER",
      vendor: "NVIDIA",
      driver_version: "32.0.15.6614",
      hags_enabled: true,
      mpo_disabled: false,
      game_dvr_disabled: false,
      shader_cache_dirs: [
        "C:\\Users\\User\\AppData\\Local\\NVIDIA\\DXCache",
        "C:\\Users\\User\\AppData\\Local\\NVIDIA\\GLCache",
        "C:\\Users\\User\\AppData\\Local\\D3DSCache",
        "D:\\SteamLibrary\\steamapps\\shadercache",
      ],
    },
    library: DEMO_SCAN_CATALOG.slice(0, 3).map((g) => ({ ...g })),
    session: null,
    anticheat: [
      rule("SGuard64.exe", "anticheat", "腾讯 ACE 反作弊 · SGuard"),
      rule("ACE-Tray.exe", "anticheat", "腾讯 ACE 反作弊 · 托盘"),
      rule("EasyAntiCheat.exe", "anticheat", "Easy Anti-Cheat"),
      rule("EasyAntiCheat_EOS.exe", "anticheat", "Easy Anti-Cheat · EOS"),
      rule("BEService.exe", "anticheat", "BattlEye 服务"),
      rule("vgc.exe", "anticheat", "Riot Vanguard"),
      rule("PnkBstrA.exe", "anticheat", "PunkBuster"),
    ],
    peripheral: [
      rule("lghub_agent.exe", "peripheral", "Logitech G HUB"),
      rule("RazerCentralService.exe", "peripheral", "Razer Synapse"),
      rule("iCUE.exe", "peripheral", "Corsair iCUE"),
      rule("Discord.exe", "voice", "Discord 语音"),
      rule("KOOK.exe", "voice", "KOOK 开黑语音"),
      rule("obs64.exe", "capture", "OBS Studio 录屏推流"),
      rule("NVIDIA Share.exe", "capture", "NVIDIA ShadowPlay"),
      rule("steam.exe", "platform", "Steam 客户端"),
      rule("EpicGamesLauncher.exe", "platform", "Epic Games 启动器"),
      rule("wegame.exe", "platform", "WeGame 客户端"),
      rule("uu.exe", "accelerator", "网易 UU 加速器"),
      rule("leigod.exe", "accelerator", "雷神加速器"),
    ],
    whitelist: ["Spotify.exe"],
    lastEvent: `${demoStamp(now - 18 * 60_000)} 守护待命 · 上一局「Counter-Strike 2」退场后已自动还原全部调度`,
    pidSeed: 21000,
  };
}

let demoGameState: DemoGameState | null = null;

function gameState(): DemoGameState {
  if (!demoGameState) demoGameState = createDemoGameState();
  return demoGameState;
}

function gameResult(
  ok: boolean,
  message: string,
  ledgerEntryId: string | null = null,
  checkpointId: string | null = null
): GameActionResult {
  return { ok, message, ledger_entry_id: ledgerEntryId, checkpoint_id: checkpointId };
}

function stampNow(): string {
  return demoStamp(Date.now());
}

const SMART_SUPPRESS = ["OneDrive.exe", "ms-teams.exe", "Code.exe", "rust-analyzer.exe"];

function isShielded(g: DemoGameState, name: string): boolean {
  const lower = name.toLowerCase();
  return (
    g.whitelist.some((w) => w.toLowerCase() === lower) ||
    g.anticheat.some((r) => r.pattern.toLowerCase() === lower) ||
    g.peripheral.some((r) => r.pattern.toLowerCase() === lower)
  );
}

function startDemoSession(g: DemoGameState, game: GameProfile): GameActionResult {
  const e = engine();
  const checkpointId = nextId(e, "cp");
  const entryIds: string[] = [];
  g.pidSeed += 137 + Math.round(Math.random() * 400);
  const pid = g.pidSeed;
  const fullMask = computePolicyMask(g.topology, "all_cores");
  const mask = computePolicyMask(g.topology, game.cpu_policy, game.custom_core_mask);
  const hex = formatMaskHex(mask, g.topology.logical_count);

  const sessionEntry = recordEntry(
    e,
    {
      category: "game_session",
      title: `游戏会话 · ${game.name} 进场调度`,
      target: `PID ${pid} · ${game.exe_name}`,
      previous: `亲和 ${formatMaskHex(fullMask, g.topology.logical_count)} · 优先级 Normal`,
      applied: `亲和 ${hex}（${CPU_POLICY_META[game.cpu_policy].short}） · 优先级 ${
        game.priority_boost ? "High" : "Normal"
      }`,
      reversible: true,
      autoRestore: true,
      checkpointId,
    },
    () => {
      if (g.session?.pid === pid) g.session = null;
    }
  );
  entryIds.push(sessionEntry.id);

  let powerBoosted = false;
  if (game.power_plan_boost) {
    const planEntry = changePlan(e, PLAN_ULTIMATE, "游戏会话 · 电源方案切至卓越性能", checkpointId);
    if (planEntry) {
      entryIds.push(planEntry.id);
      powerBoosted = true;
    }
  }

  const suppressedPids: number[] = [];
  if (game.suppress_background) {
    for (const proc of e.processes) {
      if (proc.protected || proc.suppressed || isShielded(g, proc.name)) continue;
      if (g.mode === "smart" && !SMART_SUPPRESS.includes(proc.name)) continue;
      entryIds.push(changeSuppression(e, proc, true, checkpointId).id);
      suppressedPids.push(proc.pid);
    }
  }

  e.checkpoints.push({
    id: checkpointId,
    name: `游戏会话 · ${game.name}`,
    created_at_ms: Date.now(),
    entry_ids: entryIds,
    rolled_back: false,
  });

  g.session = {
    game_id: game.id,
    game_name: game.name,
    exe_name: game.exe_name,
    pid,
    started_at_ms: Date.now(),
    applied_mask: mask,
    applied_cpu_policy: game.cpu_policy,
    suppressed_count: suppressedPids.length,
    suppressed_pids: suppressedPids,
    checkpoint_id: checkpointId,
    power_boosted: powerBoosted,
  };
  g.lastEvent = `${stampNow()} 进场 · 检测到「${game.name}」(PID ${pid})，已施加 ${
    CPU_POLICY_META[game.cpu_policy].short
  } 亲和 ${hex}`;

  return gameResult(
    true,
    `演示态：检测到「${game.name}」启动，已施加 ${CPU_POLICY_META[game.cpu_policy].short} 亲和（${hex}）${
      suppressedPids.length > 0 ? `并抑制 ${suppressedPids.length} 个后台进程` : ""
    }，全部改动已写入检查点。`,
    sessionEntry.id,
    checkpointId
  );
}

function endDemoSession(g: DemoGameState, reason: string): GameActionResult {
  const session = g.session;
  if (!session) return gameResult(false, "当前没有活跃的游戏会话，无需恢复。");
  const e = engine();
  const out: RollbackOutcome = { rolled_back_ids: [], skipped_ids: [], errors: [] };
  const cp = session.checkpoint_id
    ? e.checkpoints.find((c) => c.id === session.checkpoint_id)
    : undefined;
  if (cp) {
    for (const id of [...cp.entry_ids].reverse()) rollbackOne(e, id, out);
    cp.rolled_back = true;
  }
  g.session = null;
  g.lastEvent = `${stampNow()} 退场 · 「${session.game_name}」${reason}，已还原 ${out.rolled_back_ids.length} 项调度改动`;
  return gameResult(
    out.errors.length === 0,
    `已恢复「${session.game_name}」会话：还原 ${out.rolled_back_ids.length} 项改动（亲和 / 优先级 / 电源 / 后台抑制）${
      out.errors.length > 0 ? `，${out.errors.length} 项失败` : ""
    }。`,
    null,
    session.checkpoint_id
  );
}

export function createMockGameState(): GameGuardSnapshot {
  const g = gameState();
  return structuredClone({
    guard_enabled: g.guardEnabled,
    mode: g.mode,
    exit_grace_secs: g.exitGrace,
    topology: g.topology,
    gpu: g.gpu,
    library: g.library,
    active_session: g.session,
    anticheat_rules: g.anticheat,
    peripheral_rules: g.peripheral,
    user_whitelist: g.whitelist,
    last_event: g.lastEvent,
  });
}

export function mockSetGameGuard(
  enabled: boolean,
  mode: GameGuardMode,
  exitGraceSecs: number
): GameActionResult {
  const g = gameState();
  let restoreNote = "";
  let restoredCheckpoint: string | null = null;
  if (!enabled && g.session) {
    const restored = endDemoSession(g, "守护关闭");
    restoreNote = restored.message;
    restoredCheckpoint = restored.checkpoint_id;
  }
  const wasEnabled = g.guardEnabled;
  g.guardEnabled = enabled;
  g.mode = mode;
  g.exitGrace = Math.max(0, Math.min(60, Math.round(exitGraceSecs)));
  const modeLabel = mode === "competitive" ? "Competitive 竞技模式" : "Smart 智能模式";
  if (enabled !== wasEnabled || !restoreNote) {
    g.lastEvent = `${stampNow()} ${enabled ? "守护开启" : "守护待命"} · ${modeLabel} · 退出宽限 ${g.exitGrace}s`;
  }
  return gameResult(
    true,
    `${enabled ? "游戏守护已开启" : "游戏守护已切换为待命关闭"}（${modeLabel}，退出宽限 ${g.exitGrace}s）。${restoreNote}`,
    null,
    restoredCheckpoint
  );
}

export function mockScanGameLibrary(): GameScanReport {
  const g = gameState();
  let added = 0;
  for (const game of DEMO_SCAN_CATALOG) {
    const exists = g.library.some(
      (p) => p.id === game.id || p.exe_path.toLowerCase() === game.exe_path.toLowerCase()
    );
    if (!exists) {
      g.library.push({ ...game });
      added += 1;
    }
  }
  g.lastEvent = `${stampNow()} 游戏库扫描 · 发现 ${DEMO_SCAN_CATALOG.length} 款，新增入库 ${added} 款`;
  return {
    scanned_sources: [
      "Steam · C:\\Program Files (x86)\\Steam",
      "Steam · D:\\SteamLibrary",
      "Epic Games · C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests",
      "WeGame · D:\\WeGameApps",
    ],
    discovered_count: DEMO_SCAN_CATALOG.length,
    added_count: added,
    total_library_count: g.library.length,
  };
}

export function mockUpsertGameProfile(profile: GameProfile): GameActionResult {
  const g = gameState();
  const name = profile.name.trim();
  const exeName = profile.exe_name.trim();
  if (!name || !exeName) return gameResult(false, "游戏名与 EXE 文件名不能为空。");
  if (!/\.exe$/i.test(exeName)) return gameResult(false, "EXE 文件名必须以 .exe 结尾。");
  const next: GameProfile = { ...profile, name, exe_name: exeName, exe_path: profile.exe_path.trim() };
  const idx = g.library.findIndex((p) => p.id === next.id);
  if (idx >= 0) {
    g.library[idx] = next;
  } else {
    const dup = g.library.find((p) => p.exe_name.toLowerCase() === exeName.toLowerCase());
    if (dup) return gameResult(false, `「${dup.name}」已使用 ${exeName}，请勿重复入库。`);
    g.library.push(next);
  }
  const liveNote =
    g.session?.game_id === next.id ? "当前会话保持原策略，新策略将在下次进场时生效。" : "";
  return gameResult(true, `已${idx >= 0 ? "保存" : "添加"}「${name}」的逐游戏策略。${liveNote}`);
}

export function mockRemoveGameProfile(id: string): GameActionResult {
  const g = gameState();
  const game = g.library.find((p) => p.id === id);
  if (!game) return gameResult(false, "未找到该游戏配置。");
  if (g.session?.game_id === id) {
    return gameResult(false, `「${game.name}」正在运行并受守护调度，请先恢复会话再移除。`);
  }
  g.library = g.library.filter((p) => p.id !== id);
  return gameResult(true, `已从游戏库移除「${game.name}」。`);
}

export function mockApplyGameGpuPolicy(gameId: string): GameActionResult {
  const g = gameState();
  const game = g.library.find((p) => p.id === gameId);
  if (!game) return gameResult(false, "未找到该游戏配置。");
  if (!game.gpu_high_perf && !game.disable_fso) {
    return gameResult(false, `「${game.name}」未勾选高性能独显或禁用 FSO，无需下发。`);
  }
  if (!game.exe_path) return gameResult(false, `「${game.name}」缺少完整 EXE 路径，无法写入每应用策略。`);
  const e = engine();
  const checkpointId = nextId(e, "cp");
  const entryIds: string[] = [];
  if (game.gpu_high_perf) {
    entryIds.push(
      recordEntry(e, {
        category: "gpu_preference",
        title: `高性能独显 · ${game.name}`,
        target: `HKCU\\Software\\Microsoft\\DirectX\\UserGpuPreferences\\${game.exe_path}`,
        previous: "未设置（系统决定）",
        applied: "GpuPreference=2;",
        reversible: true,
        autoRestore: false,
        checkpointId,
      }).id
    );
  }
  if (game.disable_fso) {
    entryIds.push(
      recordEntry(e, {
        category: "registry",
        title: `禁用全屏优化 FSO · ${game.name}`,
        target: `HKCU\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers\\${game.exe_path}`,
        previous: "未设置",
        applied: "~ DISABLEDXMAXIMIZEDWINDOWEDMODE",
        reversible: true,
        autoRestore: false,
        checkpointId,
      }).id
    );
  }
  e.checkpoints.push({
    id: checkpointId,
    name: `GPU 呈现策略 · ${game.name}`,
    created_at_ms: Date.now(),
    entry_ids: entryIds,
    rolled_back: false,
  });
  const parts = [game.gpu_high_perf ? "高性能独显" : "", game.disable_fso ? "禁用 FSO" : ""].filter(Boolean);
  return gameResult(
    true,
    `已为「${game.name}」下发${parts.join(" + ")}，原值已记入安全账本。`,
    entryIds[0] ?? null,
    checkpointId
  );
}

function normalizeProcessName(raw: string): string | null {
  const name = raw.trim();
  if (!name || /[\\/:*?"<>|]/.test(name)) return null;
  return /\.[a-z0-9]+$/i.test(name) ? name : `${name}.exe`;
}

export function mockAddGameWhitelist(processName: string): GameActionResult {
  const g = gameState();
  const name = normalizeProcessName(processName);
  if (!name) return gameResult(false, "请输入有效的进程名（如 spotify.exe），不要包含路径。");
  const lower = name.toLowerCase();
  if (g.whitelist.some((w) => w.toLowerCase() === lower)) {
    return gameResult(false, `${name} 已在自定义白名单中。`);
  }
  const builtin = [...g.anticheat, ...g.peripheral].find((r) => r.pattern.toLowerCase() === lower);
  if (builtin) return gameResult(false, `${name} 已受内置保护（${builtin.label}），无需重复添加。`);
  g.whitelist.push(name);
  return gameResult(true, `已将 ${name} 加入白名单，游戏进场时不会被抑制或改动。`);
}

export function mockRemoveGameWhitelist(processName: string): GameActionResult {
  const g = gameState();
  const lower = processName.trim().toLowerCase();
  const before = g.whitelist.length;
  g.whitelist = g.whitelist.filter((w) => w.toLowerCase() !== lower);
  if (g.whitelist.length === before) return gameResult(false, `${processName} 不在自定义白名单中。`);
  return gameResult(true, `已将 ${processName} 移出白名单。`);
}

export function mockPollGameGuardNow(): GameActionResult {
  const g = gameState();
  if (!g.guardEnabled) {
    return gameResult(false, "游戏守护处于待命关闭状态，开启守护后才会巡检游戏进程。");
  }
  if (g.session) {
    g.lastEvent = `${stampNow()} 巡检 · 「${g.session.game_name}」(PID ${g.session.pid}) 仍在运行，调度策略保持生效`;
    return gameResult(true, `巡检完成：「${g.session.game_name}」仍在运行，策略保持生效。`, null, g.session.checkpoint_id);
  }
  const target = g.library.find((p) => p.enabled);
  if (!target) {
    g.lastEvent = `${stampNow()} 巡检 · 未发现已启用的入库游戏在运行`;
    return gameResult(true, "巡检完成：未发现已启用的入库游戏在运行。");
  }
  return startDemoSession(g, target);
}

export function mockRestoreGameSession(): GameActionResult {
  return endDemoSession(gameState(), "手动恢复");
}
