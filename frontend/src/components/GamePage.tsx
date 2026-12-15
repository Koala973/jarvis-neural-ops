import { Switch } from "./Switch";
import { PageHeader } from "./PageHeader";
import { MODULE_BY_ID } from "../lib/navigation";
import React, { useMemo, useState } from "react";
import {
  Activity,
  Brain,
  ChevronRight,
  Cpu,
  Crosshair,
  Gamepad2,
  HardDrive,
  Layers,
  Lock,
  Monitor,
  Plus,
  Radar,
  RefreshCw,
  ScanSearch,
  Search,
  Settings2,
  ShieldCheck,
  ShieldOff,
  Swords,
  Timer,
  Trash2,
  Undo2,
  X,
  Zap,
} from "lucide-react";
import {
  computePolicyMaskExact as computePolicyMask,
  CPU_POLICY_META,
  formatMaskHex,
  maskCount,
  maskHas,
  parseMaskHex,
  policyApplicable,
  PREVIEW_POLICIES,
} from "../lib/gameTopology";
import { BridgeMode } from "../lib/ipc";
import { Phase4Ops } from "../lib/usePhase4Ops";
import {
  ActiveGameSession,
  CpuAffinityPolicy,
  CpuTopologyInfo,
  GameActionResult,
  GameGuardMode,
  GameGuardSnapshot,
  GameProfile,
  GpuPolicySummary,
  LogicalCpuInfo,
  ProtectedRuleEntry,
} from "../types/protocol";
import { CockpitPage } from "./DynamicIsland";

export interface GamePageProps {
  ops: Phase4Ops;
  bridgeMode: BridgeMode;
  onOpenLedger: (entryId: string | null) => void;
  onNavigate: (page: CockpitPage) => void;
  isElevated?: boolean;
  onRelaunchElevated?: () => void;
}

type GameTab = "library" | "protect" | "gpu";

const GRACE_OPTIONS = [0, 3, 5, 10, 15];

function validExe(path: string, name: string) {
  const value = path.trim().replaceAll("/", "\\");
  return /^[a-z]:[\\/][^:*?"<>|\0]+\.exe$/i.test(value)
    && !value.includes("..")
    && !/^c:\\windows\\/i.test(value)
    && !/[\u0000-\u001f\u007f-\u009f]/.test(value)
    && value.slice(3).split("\\").every(part => part && !/[. ]$/.test(part))
    && name.trim().length > 4
    && value.split(/[\\/]/).pop()?.toLowerCase() === name.trim().toLowerCase();
}

const ALL_POLICIES: CpuAffinityPolicy[] = [...PREVIEW_POLICIES, "custom_mask"];

const MODE_META: Record<GameGuardMode, { label: string; en: string; desc: string }> = {
  smart: {
    label: "智能",
    en: "SMART",
    desc: "游戏在前台时抑制高占用后台进程，启用高精度计时器。切出游戏时解除后台抑制。",
  },
  competitive: {
    label: "竞技",
    en: "COMPETITIVE",
    desc: "切出游戏后仍抑制后台进程，持续启用高精度计时器并防止屏幕熄灭。",
  },
};

function sourceMeta(source: string): { label: string; cls: string } {
  const s = source.toLowerCase();
  if (s.includes("steam")) return { label: "Steam", cls: "steam" };
  if (s.includes("epic")) return { label: "Epic", cls: "epic" };
  if (s.includes("wegame") || s.includes("tencent")) return { label: "WeGame", cls: "wegame" };
  if (s.includes("riot")) return { label: "Riot", cls: "riot" };
  if (s.includes("battle") || s.includes("blizzard")) return { label: "Battle.net", cls: "battlenet" };
  if (s.includes("ea")) return { label: "EA", cls: "ea" };
  if (s.includes("ubisoft")) return { label: "Ubisoft", cls: "ubisoft" };
  return { label: "手动", cls: "manual" };
}

function formatElapsed(fromMs: number): string {
  const secs = Math.max(0, Math.floor((Date.now() - fromMs) / 1000));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

const ccdClass = (idx: number) => `ccd-${Math.abs(idx) % 4}`;

// ── Guard console ────────────────────────────────────────────────────────────
const GuardConsole: React.FC<{
  snap: GameGuardSnapshot;
  busyKey: string | null;
  onSetGuard: (enabled: boolean, mode: GameGuardMode, grace: number) => void;
  onPoll: () => void;
}> = ({ snap, busyKey, onSetGuard, onPoll }) => {
  const busy = busyKey !== null;
  const on = snap.guard_enabled;
  const graceOptions = GRACE_OPTIONS.includes(snap.exit_grace_secs)
    ? GRACE_OPTIONS
    : [...GRACE_OPTIONS, snap.exit_grace_secs].sort((a, b) => a - b);
  const enabledGames = snap.library.filter((g) => g.enabled).length;
  const shieldCount =
    snap.anticheat_rules.length + snap.peripheral_rules.length + snap.user_whitelist.length;

  return (
    <section className="jv-card jv-guard-console" aria-label="游戏守护总控台">
      <button
        type="button"
        role="switch"
        aria-checked={on}
        className={`jv-guard-switch ${on ? "on" : ""}`}
        disabled={busy}
        onClick={() => onSetGuard(!on, snap.mode, snap.exit_grace_secs)}
      >
        <span className="jv-guard-switch-icon" aria-hidden="true">
          {on ? <ShieldCheck size={22} /> : <ShieldOff size={22} />}
        </span>
        <span className="jv-guard-switch-text">
          <span className="jv-guard-switch-code">
            GAME GUARD // {on ? "ARMED" : "STANDBY"}
          </span>
          <span className="jv-guard-switch-label">{on ? "守护已开启" : "开启守护"}</span>
          <span className="jv-guard-switch-hint">
            {busyKey === "guard" ? "正在切换…" : !on ? "当前关闭，不会自动调度"
              : snap.active_session ? "正在调度，点击关闭守护" : "监控中，等待游戏启动"}
          </span>
        </span>
      </button>

      <div className="jv-guard-controls">
        <div className="jv-guard-row">
          <span className="jv-stat-label">守护模式</span>
          <div className="jv-mode-group" role="radiogroup" aria-label="守护模式">
            {(Object.keys(MODE_META) as GameGuardMode[]).map((m) => (
              <button
                key={m}
                type="button"
                role="radio"
                aria-checked={snap.mode === m}
                className={`jv-mode-btn ${snap.mode === m ? "active" : ""} ${
                  m === "competitive" && snap.mode === m ? "danger" : ""
                }`}
                disabled={busy}
                title={MODE_META[m].desc}
                onClick={() => snap.mode !== m && onSetGuard(on, m, snap.exit_grace_secs)}
              >
                {m === "smart" ? <Brain size={12} /> : <Swords size={12} />} {MODE_META[m].en}{" "}
                {MODE_META[m].label}
              </button>
            ))}
          </div>
          <span className="jv-guard-desc">{MODE_META[snap.mode].desc}</span>
        </div>

        <div className="jv-guard-row">
          <span className="jv-stat-label">退出宽限</span>
          <div className="jv-chip-group" role="radiogroup" aria-label="退出宽限期">
            {graceOptions.map((s) => (
              <button
                key={s}
                type="button"
                role="radio"
                aria-checked={snap.exit_grace_secs === s}
                className={`jv-filter-chip jv-grace-chip ${snap.exit_grace_secs === s ? "active" : ""}`}
                disabled={busy}
                onClick={() => snap.exit_grace_secs !== s && onSetGuard(on, snap.mode, s)}
              >
                {s}s
              </button>
            ))}
          </div>
          <span className="jv-guard-desc">游戏退出后等待该时长再还原，防止重连闪退误判</span>
        </div>

        <div className="jv-guard-foot">
          <div className="jv-guard-stats">
            <span>
              <b>{snap.library.length}</b> 入库
            </span>
            <span>
              <b>{enabledGames}</b> 启用调度
            </span>
            <span>
              <b>{shieldCount}</b> 保护规则
            </span>
          </div>
          {!snap.active_session && snap.last_event && (
            <span className="jv-game-standby-event" title={snap.last_event}>最近事件 · {snap.last_event}</span>
          )}
          <button
            type="button"
            className="jv-btn jv-btn-outline jv-btn-sm"
            disabled={busy}
            onClick={onPoll}
          >
            <Radar size={12} /> {busyKey === "poll" ? "巡检中..." : "立即巡检"}
          </button>
        </div>
      </div>
    </section>
  );
};

// ── Active session banner ────────────────────────────────────────────────────
const SessionBanner: React.FC<{
  snap: GameGuardSnapshot;
  busyKey: string | null;
  onRestore: () => void;
  onOpenLedger: (entryId: string | null) => void;
}> = ({ snap, busyKey, onRestore, onOpenLedger }) => {
  const s: ActiveGameSession | null = snap.active_session;
  if (!s) return null;

  const logical = snap.topology.logical_count;
  const threads = Number.isSafeInteger(s.applied_mask) ? maskCount(s.applied_mask, snap.topology) : "—";
  return (
    <section className="jv-game-session" aria-label="活跃游戏会话">
      <span className="jv-game-session-pulse" aria-hidden="true" />
      <div className="jv-game-session-main">
        <div className="jv-game-session-head">
          <span className="jv-badge caution">
            <Activity size={10} /> LIVE SESSION
          </span>
          <span className="jv-mono jv-game-session-time">
            <Timer size={11} /> {formatElapsed(s.started_at_ms)}
          </span>
        </div>
        <div className="jv-game-session-name">
          {s.game_name}
          <span className="jv-mono">
            {s.exe_name} · PID {s.pid}
          </span>
        </div>
        {snap.last_event && <div className="jv-game-standby-event" title={snap.last_event}>{snap.last_event}</div>}
      </div>

      <div className="jv-game-session-metrics">
        <div>
          <span className="jv-stat-label">CPU 策略</span>
          <strong>{CPU_POLICY_META[s.applied_cpu_policy].short}</strong>
        </div>
        <div>
          <span className="jv-stat-label">核心掩码</span>
          <strong className="jv-mono">{formatMaskHex(s.applied_mask, logical)}</strong>
          <small>
            {threads}/{logical} 线程
          </small>
        </div>
        <div>
          <span className="jv-stat-label">已抑制后台</span>
          <strong>{s.suppressed_count}</strong>
          <small>{s.power_boosted ? "电源已加速" : "电源未变"}</small>
        </div>
        <div>
          <span className="jv-stat-label">检查点</span>
          {s.checkpoint_id ? (
            <button
              type="button"
              className="jv-link-btn jv-mono"
              title="前往安全账本查看本局全部改动"
              onClick={() => onOpenLedger(null)}
            >
              {s.checkpoint_id} <ChevronRight size={11} />
            </button>
          ) : (
            <strong>--</strong>
          )}
        </div>
      </div>

      <button
        type="button"
        className="jv-btn jv-btn-danger"
        disabled={busyKey !== null}
        onClick={onRestore}
      >
        <Undo2 size={13} /> {busyKey === "restore" ? "恢复中..." : "立即恢复会话"}
      </button>
    </section>
  );
};

// ── CPU topology matrix ──────────────────────────────────────────────────────
type PreviewChoice = CpuAffinityPolicy | "session";

const TopologyCard: React.FC<{
  topology: CpuTopologyInfo;
  session: ActiveGameSession | null;
}> = ({ topology, session }) => {
  const [choice, setChoice] = useState<PreviewChoice | null>(null);
  const effective: PreviewChoice =
    choice === "session" && !session ? "all_cores" : choice ?? (session ? "session" : "all_cores");

  const previewMask =
    effective === "session" && session
      ? session.applied_mask
      : computePolicyMask(topology, effective === "session" ? "all_cores" : effective);
  const previewCount = typeof previewMask === "number" && !Number.isSafeInteger(previewMask) ? "—" : maskCount(previewMask, topology);
  const previewDesc =
    effective === "session" && session
      ? `当前会话「${session.game_name}」实际施加的亲和掩码`
      : CPU_POLICY_META[effective as CpuAffinityPolicy].desc;

  const groups = useMemo(() => {
    const byCcd = new Map<number, Map<number, LogicalCpuInfo[]>>();
    for (const core of [...topology.cores].sort((a, b) => a.logical_id - b.logical_id)) {
      const ccd = byCcd.get(core.ccd_index) ?? new Map<number, LogicalCpuInfo[]>();
      const phys = ccd.get(core.physical_core_id) ?? [];
      phys.push(core);
      ccd.set(core.physical_core_id, phys);
      byCcd.set(core.ccd_index, ccd);
    }
    return [...byCcd.entries()]
      .sort((a, b) => a[0] - b[0])
      .map(([ccd, phys]) => ({
        ccd,
        physical: [...phys.entries()].sort((a, b) => a[0] - b[0]),
        threads: [...phys.values()].reduce((n, list) => n + list.length, 0),
      }));
  }, [topology]);

  const smt = topology.cores.some((c) => c.is_smt_sibling);
  const arch = topology.has_hybrid_cores ? "异构 P + E" : smt ? "同构 · SMT" : "同构";

  return (
    <section className="jv-card jv-topo-card" aria-label="CPU 拓扑核心矩阵">
      <div className="jv-card-head">
        <span className="jv-card-title">
          <Cpu size={13} /> CPU 拓扑核心矩阵
        </span>
        <span className="jv-card-sub">
          LOGICAL ×{topology.logical_count} · L3 DOMAIN ×{topology.ccd_count}
        </span>
      </div>

      <div className="jv-topo-meta">
        <div className="jv-topo-brand">
          <span className="jv-stat-label">处理器</span>
          <strong title={topology.brand}>{topology.brand || "未知处理器"}</strong>
        </div>
        <div className="jv-topo-stat">
          <span className="jv-stat-label">物理核</span>
          <strong>{topology.physical_count}</strong>
        </div>
        <div className="jv-topo-stat">
          <span className="jv-stat-label">逻辑线程</span>
          <strong>{topology.logical_count}</strong>
        </div>
        <div className="jv-topo-stat">
          <span className="jv-stat-label">L3 CCD 域</span>
          <strong>{topology.ccd_count}</strong>
        </div>
        <div className="jv-topo-stat">
          <span className="jv-stat-label">架构</span>
          <strong className="jv-topo-arch">{arch}</strong>
        </div>
      </div>

      <div className="jv-topo-toolbar">
        <div className="jv-chip-group" role="radiogroup" aria-label="策略预览">
          {session && (
            <button
              type="button"
              role="radio"
              aria-checked={effective === "session"}
              className={`jv-filter-chip jv-topo-chip live ${effective === "session" ? "active" : ""}`}
              onClick={() => setChoice("session")}
            >
              <Crosshair size={11} /> 当前会话
              <span className="jv-filter-count">{Number.isSafeInteger(session.applied_mask) ? maskCount(session.applied_mask, topology) : "—"}</span>
            </button>
          )}
          {PREVIEW_POLICIES.map((p) => {
            const applicable = policyApplicable(topology, p);
            return (
              <button
                key={p}
                type="button"
                role="radio"
                aria-checked={effective === p}
                className={`jv-filter-chip jv-topo-chip ${effective === p ? "active" : ""} ${
                  applicable ? "" : "na"
                }`}
                title={applicable ? CPU_POLICY_META[p].desc : `${CPU_POLICY_META[p].desc}（本机不适用，等同全核）`}
                onClick={() => setChoice(p)}
              >
                {CPU_POLICY_META[p].label}
                <span className="jv-filter-count">
                  {maskCount(computePolicyMask(topology, p), topology)}
                </span>
              </button>
            );
          })}
        </div>
        <div className="jv-topo-readout">
          <span className="jv-mono">MASK {formatMaskHex(previewMask, topology.logical_count)}</span>
          <span className="jv-mono">
            {previewCount}/{topology.logical_count} 线程
          </span>
        </div>
      </div>
      <div className="jv-topo-desc">{effective === "session" ? "会话" : "预览"} · {previewDesc} · 虚线策略等同全核</div>

      <div className="jv-topo-matrix">
        {groups.map((g) => (
          <div key={g.ccd} className={`jv-topo-ccd ${ccdClass(g.ccd)}`}>
            <div className="jv-topo-ccd-head">
              <span className="jv-topo-ccd-bar" aria-hidden="true" />
              <span className="jv-topo-ccd-name">CCD{g.ccd}</span>
              <span className="jv-topo-ccd-sub">
                L3 域 · {g.physical.length} 核 / {g.threads} 线程
              </span>
            </div>
            <div className="jv-topo-cores">
              {g.physical.map(([physId, threads]) => (
                <div key={physId} className="jv-topo-phys">
                  {threads.map((c) => {
                    const on = maskHas(previewMask, c.logical_id);
                    const unknown = previewCount === "—" || c.logical_id >= 64;
                    const usage = unknown ? "掩码未知" : on ? "游戏调度核" : "后台保留核";
                    const kindTag =
                      c.kind === "performance" ? "P" : c.kind === "efficiency" ? "E" : null;
                    return (
                      <div
                        key={c.logical_id}
                        className={`jv-topo-cell ${unknown ? "unknown" : on ? "on" : "off"} ${c.kind}`}
                        title={`${usage} · 逻辑 L${String(c.logical_id).padStart(2, "0")} · 物理核 C${
                          c.physical_core_id
                        } · CCD${c.ccd_index}${c.is_smt_sibling ? " · SMT 兄弟线程" : ""}${
                          kindTag ? ` · ${kindTag} 核` : ""
                        }`}
                      >
                        <span className="jv-topo-cell-id">
                          L{String(c.logical_id).padStart(2, "0")}
                        </span>
                        <span className="jv-topo-cell-meta">
                          <span>C{c.physical_core_id}</span>
                          {kindTag && <span className={`jv-topo-kind ${c.kind}`}>{kindTag}</span>}
                        </span>
                        {c.is_smt_sibling && <span className="jv-topo-smt">SMT</span>}
                        <span className="jv-topo-usage">{usage}</span>
                      </div>
                    );
                  })}
                </div>
              ))}
            </div>
          </div>
        ))}
        {groups.length === 0 && <div className="jv-muted-line">未探测到 CPU 拓扑</div>}
      </div>
    </section>
  );
};

// ── Game library ─────────────────────────────────────────────────────────────
type FlagKey =
  | "priority_boost"
  | "suppress_background"
  | "gpu_high_perf"
  | "disable_fso"
  | "power_plan_boost";

const FLAG_DEFS: { key: FlagKey; label: string; short: string }[] = [
  { key: "priority_boost", label: "高优先级（High）", short: "高优先级" },
  { key: "suppress_background", label: "后台抑制（EcoQoS）", short: "后台抑制" },
  { key: "gpu_high_perf", label: "高性能独显（GpuPreference=2）", short: "高性能独显" },
  { key: "disable_fso", label: "禁用全屏优化 FSO", short: "禁用 FSO" },
  { key: "power_plan_boost", label: "电源加速（卓越性能）", short: "电源加速" },
];

const GameCard: React.FC<{
  game: GameProfile;
  topology: CpuTopologyInfo;
  busyKey: string | null;
  session: ActiveGameSession | null;
  gpuResult: GameActionResult | undefined;
  onSave: (profile: GameProfile, mask?: bigint) => Promise<boolean>;
  onApplyGpu: (id: string) => void;
  onRemove: (id: string) => void;
  onOpenLedger: (entryId: string | null) => void;
}> = ({ game, topology, busyKey, session, gpuResult, onSave, onApplyGpu, onRemove, onOpenLedger }) => {
  const busy = busyKey !== null;
  const [editing, setEditing] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [draft, setDraft] = useState<GameProfile>(game);
  const [maskText, setMaskText] = useState("");

  const src = sourceMeta(game.source);
  const live = !!session;
  const policy = session?.applied_cpu_policy ?? game.cpu_policy;
  const mask = session?.applied_mask ?? computePolicyMask(topology, policy, game.custom_core_mask);

  const draftMaskValue = draft.cpu_policy === "custom_mask" ? parseMaskHex(maskText) : null;
  const draftMask = computePolicyMask(topology, draft.cpu_policy, draftMaskValue);
  const maskInvalid = draft.cpu_policy === "custom_mask" && draftMask === 0n;
  const hasPath = validExe(game.exe_path, game.exe_name);
  const draftPathOk = validExe(draft.exe_path, draft.exe_name);
  const pathInvalid = !draftPathOk;

  const openEditor = () => {
    setDraft(game);
    setMaskText(
      game.custom_core_mask !== null
        ? formatMaskHex(game.custom_core_mask, topology.logical_count)
        : formatMaskHex(computePolicyMask(topology, "all_cores"), topology.logical_count)
    );
    setEditing(true);
    setConfirmRemove(false);
  };

  const save = async () => {
    if (maskInvalid || pathInvalid) return;
    const next: GameProfile = {
      ...draft,
      exe_path: draft.exe_path.trim(),
      gpu_high_perf: draftPathOk && draft.gpu_high_perf,
      disable_fso: draftPathOk && draft.disable_fso,
      custom_core_mask: draftMaskValue && draftMaskValue <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(draftMaskValue) : null,
    };
    const ok = await onSave(next, draftMaskValue ?? undefined);
    if (ok) setEditing(false);
  };

  return (
    <article className={`jv-card jv-game-card ${live ? "live" : ""} ${game.enabled ? "" : "is-off"}`}>
      <div className="jv-game-card-top">
        <div className="jv-game-card-title">
          <span className="jv-game-card-name" title={game.name}>
            {game.name}
          </span>
          <span className={`jv-game-src ${src.cls}`}>{src.label}</span>
          {live && (
            <span className="jv-badge caution">
              <Activity size={10} /> LIVE
            </span>
          )}
        </div>
        <Switch
          checked={game.enabled && hasPath}
          disabled={busy || !hasPath}
          ariaLabel={`${game.enabled ? "停用" : "启用"} ${game.name} 的守护调度`}
          onChange={(next) => void onSave({ ...game, enabled: next })}
        />
      </div>

      <div className="jv-game-card-path jv-mono" title={game.exe_path || game.exe_name}>
        <strong>{game.exe_name || game.exe_path.split(/[\\/]/).pop()}</strong>
        {game.exe_path && <span className="jv-cell-clip">{game.exe_path}</span>}
      </div>

      {!hasPath && <span className="jv-warning-ink">守护调度未生效，请在配置策略中补全 EXE 绝对路径。</span>}

      <div className="jv-game-flags" aria-label="游戏策略">
        <span className="jv-game-flag cpu on" title={CPU_POLICY_META[policy].desc}>
          <Cpu size={10} /> {live ? "会话 CPU" : "CPU"} · {CPU_POLICY_META[policy].short}
          <i className="jv-mono">{policy === "custom_mask" && mask === 0n ? "请重新核对掩码" : formatMaskHex(mask, topology.logical_count)}</i>
        </span>
        {FLAG_DEFS.map((f) => (
          <span
            key={f.key}
            className={`jv-game-flag ${game[f.key] ? "on" : ""}`}
            title={`${f.label}：${game[f.key] ? "已启用" : "未启用"}`}
          >
            {f.key === "priority_boost" ? `优先级 · ${game.priority_boost ? "高" : "默认"}`
              : f.key === "gpu_high_perf" ? `GPU 首选 · ${game.gpu_high_perf ? "高性能" : "系统默认"}`
              : `${f.short} · ${game[f.key] ? "开" : "关"}`}
          </span>
        ))}
      </div>

      {gpuResult && (
        <div className="jv-game-card-note">
          <span>{gpuResult.message}</span>
          {gpuResult.ledger_entry_id && (
            <button
              type="button"
              className="jv-link-btn"
              onClick={() => onOpenLedger(gpuResult.ledger_entry_id)}
            >
              账本 <ChevronRight size={11} />
            </button>
          )}
        </div>
      )}

      <div className="jv-game-card-actions">
        <button
          type="button"
          className={`jv-btn jv-btn-outline jv-btn-sm ${editing ? "is-open" : ""}`}
          disabled={busy && !editing}
          aria-expanded={editing}
          onClick={() => (editing ? setEditing(false) : openEditor())}
        >
          <Settings2 size={12} /> {editing ? "收起策略" : "配置策略"}
        </button>
        <button
          type="button"
          className="jv-btn jv-btn-outline jv-btn-sm"
          disabled={busy || !hasPath}
          title={
            !hasPath
              ? "请先在配置策略中补填 EXE 完整路径"
              : "写入 Windows 每应用显卡偏好与兼容性标记，原值记入账本"
          }
          onClick={() => onApplyGpu(game.id)}
        >
          <Monitor size={12} /> {busyKey === `gpu:${game.id}` ? "下发中..." : game.gpu_high_perf || game.disable_fso ? "应用 GPU/FSO" : "清除 GPU/FSO"}
        </button>
        <span className="jv-game-card-spacer" />
        {confirmRemove ? (
          <>
            <button
              type="button"
              className="jv-btn jv-btn-danger jv-btn-sm"
              disabled={busy}
              onClick={() => {
                setConfirmRemove(false);
                onRemove(game.id);
              }}
            >
              {busyKey === `remove:${game.id}` ? "移除中..." : "确认移除"}
            </button>
            <button
              type="button"
              className="jv-icon-btn"
              aria-label="取消移除"
              onClick={() => setConfirmRemove(false)}
            >
              <X size={13} />
            </button>
          </>
        ) : (
          <button
            type="button"
            className="jv-btn jv-btn-outline jv-btn-sm jv-game-remove"
            disabled={busy || live}
            title={live ? "游戏运行中，请先恢复会话" : "仅从游戏库移除，不影响游戏本体"}
            onClick={() => setConfirmRemove(true)}
          >
            <Trash2 size={12} /> 移除
          </button>
        )}
      </div>

      {editing && (
        <div className="jv-game-editor">
          <label className="jv-game-editor-row">
            <span className="jv-stat-label">EXE 完整路径（必填）</span>
            <input className="jv-input" value={draft.exe_path} required aria-invalid={pathInvalid} spellCheck={false}
              onChange={e => setDraft({ ...draft, exe_path: e.target.value })} />
            {!draftPathOk && <span className="jv-warning-ink">
              请填写 Windows 系统目录外、与进程名匹配的本地 .exe 绝对路径
            </span>}
          </label>
          <div className="jv-game-editor-row">
            <span className="jv-stat-label">CPU 策略</span>
            <div className="jv-chip-group">
              {ALL_POLICIES.map((p) => (
                <button
                  key={p}
                  type="button"
                  className={`jv-filter-chip ${draft.cpu_policy === p ? "active" : ""} ${
                    policyApplicable(topology, p) ? "" : "na"
                  }`}
                  title={CPU_POLICY_META[p].desc}
                  onClick={() => setDraft((d) => ({ ...d, cpu_policy: p }))}
                >
                  {CPU_POLICY_META[p].label}
                </button>
              ))}
            </div>
          </div>

          {draft.cpu_policy === "custom_mask" && (
            <div className="jv-game-editor-row">
              <span className="jv-stat-label">十六进制掩码</span>
              <input
                className={`jv-input jv-game-mask-input ${maskInvalid ? "invalid" : ""}`}
                aria-label="十六进制掩码"
                aria-invalid={maskInvalid}
                value={maskText}
                spellCheck={false}
                placeholder="如 0x00FF"
                onChange={(e) => setMaskText(e.target.value)}
              />
              {maskInvalid && <span className="jv-game-invalid">{draftMaskValue === null ? "请输入 1–16 位非零十六进制掩码" : "掩码越界，请仅选择本机可用的逻辑线程"}</span>}
            </div>
          )}

          <div className="jv-game-editor-flags">
            {FLAG_DEFS.map((f) => {
              const checked = Boolean(draft[f.key]);
              const needsPath = f.key === "gpu_high_perf" || f.key === "disable_fso";
              const disabled = needsPath && !draftPathOk;
              return (
                <label key={f.key} className="jv-inline-toggle">
                  <Switch size="sm" ariaLabel={f.label}
                    disabled={disabled}
                    checked={checked && !disabled}
                    onChange={value => setDraft(d => ({ ...d, [f.key]: value }))} />
                  {f.label}
                </label>
              );
            })}
          </div>

          <div className="jv-game-editor-foot">
            {!maskInvalid && <span className="jv-mono jv-game-editor-preview">
              将分配 {maskCount(draftMask, topology)}/{topology.logical_count} 线程 ·{" "}
              {formatMaskHex(draftMask, topology.logical_count)}
              {live ? " · 当前会话保持原策略，下次进场生效" : ""}
            </span>}
            <button type="button" className="jv-btn jv-btn-outline jv-btn-sm" onClick={() => setEditing(false)}>
              取消
            </button>
            <button
              type="button"
              className="jv-btn jv-btn-primary jv-btn-sm"
              disabled={busy || maskInvalid || pathInvalid}
              onClick={() => void save()}
            >
              {busyKey === `profile:${game.id}` ? "保存中..." : "保存策略"}
            </button>
          </div>
        </div>
      )}
    </article>
  );
};

const LibraryTab: React.FC<{
  snap: GameGuardSnapshot;
  ops: Phase4Ops;
  onOpenLedger: (entryId: string | null) => void;
}> = ({ snap, ops, onOpenLedger }) => {
  const busy = ops.gameBusyKey !== null;
  const [query, setQuery] = useState("");
  const [formOpen, setFormOpen] = useState(false);
  const [form, setForm] = useState({ name: "", exe: "", path: "" });

  const games = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return snap.library;
    return snap.library.filter(
      (g) =>
        g.name.toLowerCase().includes(q) ||
        g.exe_name.toLowerCase().includes(q) ||
        g.exe_path.toLowerCase().includes(q) ||
        sourceMeta(g.source).label.toLowerCase().includes(q)
    );
  }, [query, snap.library]);

  const derivedExe = form.exe.trim() || form.path.trim().split(/[\\/]/).pop() || "";
  const invalidPath = !validExe(form.path, derivedExe);
  const canAdd = !invalidPath && form.name.trim().length > 0 && /\.exe$/i.test(derivedExe);

  const submitManual = async () => {
    if (!canAdd) return;
    const ok = await ops.upsertProfile({
      id: `manual-${Date.now().toString(36)}`,
      name: form.name.trim(),
      exe_name: derivedExe,
      exe_path: form.path.trim(),
      source: "manual",
      enabled: true,
      cpu_policy: "all_cores",
      custom_core_mask: null,
      priority_boost: true,
      suppress_background: true,
      gpu_high_perf: true,
      disable_fso: false,
      power_plan_boost: false,
    });
    if (ok) {
      setForm({ name: "", exe: "", path: "" });
      setFormOpen(false);
    }
  };

  return (
    <div className="jv-game-tab">
      <div className="jv-game-toolbar">
        <button
          type="button"
          className="jv-btn jv-btn-outline jv-btn-sm"
          title="扫描 Steam / Epic / WeGame / Riot / 战网"
          disabled={busy}
          onClick={() => void ops.scanLibrary()}
        >
          <ScanSearch size={12} />
          {ops.gameBusyKey === "scan" ? "扫描中..." : "扫描本机游戏库"}
        </button>
        <button
          type="button"
          className={`jv-btn jv-btn-outline jv-btn-sm ${formOpen ? "is-open" : ""}`}
          aria-expanded={formOpen}
          onClick={() => setFormOpen((v) => !v)}
        >
          <Plus size={12} /> 手动添加游戏
        </button>
        <div className="jv-search jv-game-search">
          <Search size={13} />
          <input
            className="jv-search-input"
            placeholder="搜索游戏名、EXE 或来源"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <span className="jv-card-sub">
          {games.length}/{snap.library.length} 款
        </span>
      </div>

      {ops.lastScan && (
        <div className="jv-hint-strip">
          <span>
            扫描完成：发现 {ops.lastScan.discovered_count} 款，新增 {ops.lastScan.added_count} 款，游戏库共{" "}
            {ops.lastScan.total_library_count} 款
          </span>
          <span className="jv-game-scan-sources jv-mono" title={ops.lastScan.scanned_sources.join("\n")}>
            {ops.lastScan.scanned_sources.length} 个来源 · {ops.lastScan.scanned_sources.join(" / ")}
          </span>
        </div>
      )}

      {formOpen && (
        <form
          className="jv-card jv-game-form"
          onSubmit={(e) => {
            e.preventDefault();
            void submitManual();
          }}
        >
          <div className="jv-field">
            <label htmlFor="game-name">游戏名</label>
            <input
              id="game-name"
              className="jv-input"
              placeholder="如 艾尔登法环"
              value={form.name}
              onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))}
            />
          </div>
          <div className="jv-field">
            <label htmlFor="game-exe">EXE 文件名</label>
            <input
              id="game-exe"
              className="jv-input"
              placeholder={derivedExe || "如 eldenring.exe"}
              value={form.exe}
              onChange={(e) => setForm((f) => ({ ...f, exe: e.target.value }))}
            />
          </div>
          <div className="jv-field jv-game-form-path">
            <label htmlFor="game-path">本地 .exe 绝对路径（必填）</label>
            <input
              id="game-path" required
              className="jv-input"
              placeholder={"D:\\Games\\ELDEN RING\\Game\\eldenring.exe"}
              aria-invalid={invalidPath}
              value={form.path}
              onChange={(e) => setForm((f) => ({ ...f, path: e.target.value }))}
            />
            {invalidPath && <span className="jv-warning-ink">请填写 Windows 系统目录外、与文件名匹配的本地 .exe 绝对路径</span>}
          </div>
          <div className="jv-game-form-actions">
            <button type="submit" className="jv-btn jv-btn-primary jv-btn-sm" disabled={busy || !canAdd}>
              <Plus size={12} /> 添加入库
            </button>
          </div>
        </form>
      )}

      <div className="jv-game-grid">
        {games.map((g) => (
          <GameCard
            key={g.id}
            game={g}
            topology={snap.topology}
            busyKey={ops.gameBusyKey}
            session={snap.active_session?.game_id === g.id ? snap.active_session : null}
            gpuResult={ops.gpuApplied[g.id]}
            onSave={ops.upsertProfile}
            onApplyGpu={(id) => void ops.applyGpuPolicy(id)}
            onRemove={(id) => void ops.removeProfile(id)}
            onOpenLedger={onOpenLedger}
          />
        ))}
      </div>
      {games.length === 0 && (
        <div className="jv-card jv-empty">
          <Gamepad2 size={16} />
          <span>
            {snap.library.length === 0
              ? "游戏库为空，点击「扫描本机游戏库」自动发现 Steam / Epic / WeGame / Riot / Battle.net 游戏，或手动添加。"
              : "没有匹配的游戏"}
          </span>
        </div>
      )}
    </div>
  );
};

// ── Anti-cheat & peripheral protection ──────────────────────────────────────
const PLATFORM_GROUP = /platform|launcher|accelerat|booster|平台|加速/i;

const ProtectWall: React.FC<{
  title: string;
  code: string;
  note: string;
  rules: ProtectedRuleEntry[];
  tone: "anticheat" | "peripheral" | "platform";
}> = ({ title, code, note, rules, tone }) => (
  <section className={`jv-card jv-protect-wall ${tone}`} aria-label={title}>
    <div className="jv-card-head">
      <span className="jv-card-title">
        <Lock size={12} /> {title}
      </span>
      <span className="jv-card-sub">
        {code} · {rules.length}
      </span>
    </div>
    <div className="jv-protect-note">{note}</div>
    <ul className="jv-protect-list">
      {rules.map((r) => (
        <li key={`${r.group}:${r.pattern}`} title={`${r.label} · ${r.pattern}`}>
          <span className="jv-mono jv-protect-pattern">{r.pattern}</span>
          <span className="jv-protect-label">{r.label}</span>
        </li>
      ))}
      {rules.length === 0 && <li className="jv-muted-line">暂无规则</li>}
    </ul>
  </section>
);

const ProtectTab: React.FC<{ snap: GameGuardSnapshot; ops: Phase4Ops }> = ({ snap, ops }) => {
  const busy = ops.gameBusyKey !== null;
  const [name, setName] = useState("");
  const platform = snap.peripheral_rules.filter((r) => PLATFORM_GROUP.test(r.group));
  const peripheral = snap.peripheral_rules.filter((r) => !PLATFORM_GROUP.test(r.group));
  const valid = name.trim().length > 0 && !/[\\/:*?"<>|]/.test(name.trim());

  const add = async () => {
    if (!valid) return;
    const ok = await ops.addWhitelist(name.trim());
    if (ok) setName("");
  };

  return (
    <div className="jv-game-tab">
      <div className="jv-protect-grid">
        <ProtectWall
          title="反作弊引擎"
          code="ANTI-CHEAT"
          tone="anticheat"
          note="零注入 · 仅保护不改亲和与优先级，绝不抑制"
          rules={snap.anticheat_rules}
        />
        <ProtectWall
          title="外设 / 语音 / 推流 / 安全防护"
          code="PERIPHERAL"
          tone="peripheral"
          note="外设驱动、开黑语音、录屏推流、覆盖层与安全软件始终保持正常调度"
          rules={peripheral}
        />
        <ProtectWall
          title="游戏平台与加速器"
          code="PLATFORM"
          tone="platform"
          note="启动器与网络加速器不受后台抑制影响"
          rules={platform}
        />
      </div>

      <section className="jv-card jv-whitelist" aria-label="自定义白名单">
        <div className="jv-card-head">
          <span className="jv-card-title">
            <ShieldCheck size={12} /> 自定义进程白名单
          </span>
          <span className="jv-card-sub">USER · {snap.user_whitelist.length}</span>
        </div>
        <form
          className="jv-whitelist-form"
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <input
            className="jv-input"
            placeholder="输入进程名，如 spotify.exe"
            value={name}
            spellCheck={false}
            onChange={(e) => setName(e.target.value)}
          />
          <button type="submit" className="jv-btn jv-btn-primary jv-btn-sm" disabled={busy || !valid}>
            <Plus size={12} /> {ops.gameBusyKey === "whitelist:add" ? "添加中..." : "加入白名单"}
          </button>
          <span className="jv-card-sub">白名单进程在游戏进场时不会被抑制或改动</span>
        </form>
        <div className="jv-whitelist-list">
          {snap.user_whitelist.map((w) => (
            <span key={w} className="jv-whitelist-item">
              <span className="jv-mono">{w}</span>
              <button
                type="button"
                className="jv-icon-btn"
                aria-label={`移出白名单 ${w}`}
                title="移出白名单"
                disabled={busy}
                onClick={() => void ops.removeWhitelist(w)}
              >
                <X size={12} />
              </button>
            </span>
          ))}
          {snap.user_whitelist.length === 0 && (
            <span className="jv-muted-line">暂无自定义白名单</span>
          )}
        </div>
      </section>
    </div>
  );
};

// ── GPU & presentation ──────────────────────────────────────────────────────
function triState(
  value: boolean | null,
  yes: string,
  no: string,
  goodWhen: boolean
): { label: string; badge: string } {
  if (value === null) return { label: "未知", badge: "neutral" };
  return { label: value ? yes : no, badge: value === goodWhen ? "safe" : "moderate" };
}

const GpuTab: React.FC<{
  snap: GameGuardSnapshot;
  ops: Phase4Ops;
  onOpenLedger: (entryId: string | null) => void;
  onNavigate: (page: CockpitPage) => void;
}> = ({ snap, ops, onOpenLedger, onNavigate }) => {
  const gpu: GpuPolicySummary = snap.gpu;
  const busy = ops.gameBusyKey !== null;
  const hags = triState(gpu.hags_enabled, "已开启", "未开启", true);
  const mpo = gpu.mpo_disabled === null
    ? { label: "未知", badge: "neutral" }
    : { label: gpu.mpo_disabled ? "已禁用" : "启用中", badge: "neutral" };
  const dvr = triState(gpu.game_dvr_disabled, "已关闭", "后台录制开启", true);

  return (
    <div className="jv-game-tab">
      <div className="jv-gpu-cols">
        <section className="jv-card jv-gpu-summary" aria-label="显卡概览">
          <div className="jv-card-head">
            <span className="jv-card-title">
              <Monitor size={12} /> 显卡与呈现链路
            </span>
            <span className="jv-card-sub">{gpu.vendor || "UNKNOWN"}</span>
          </div>
          <div className="jv-gpu-name">{gpu.adapter_name || "未识别显卡"}</div>
          <div className="jv-gpu-driver jv-mono">驱动版本 {gpu.driver_version || "--"}</div>
          <div className="jv-gpu-tiles">
            <div className="jv-gpu-tile">
              <span className="jv-stat-label">HAGS 硬件加速 GPU 计划</span>
              <span className={`jv-badge ${hags.badge}`}>{hags.label}</span>
            </div>
            <div className="jv-gpu-tile">
              <span className="jv-stat-label">MPO 多平面叠加</span>
              <span className={`jv-badge ${mpo.badge}`}>{mpo.label}</span>
            </div>
            <div className="jv-gpu-tile">
              <span className="jv-stat-label">Game DVR 后台录制</span>
              <span className={`jv-badge ${dvr.badge}`}>{dvr.label}</span>
            </div>
          </div>
        </section>

        <section className="jv-card jv-gpu-cache" aria-label="着色器缓存">
          <div className="jv-card-head">
            <span className="jv-card-title">
              <HardDrive size={12} /> 着色器缓存目录
            </span>
            <span className="jv-card-sub">{gpu.shader_cache_dirs.length} DIRS</span>
          </div>
          <ul className="jv-gpu-cache-list">
            {gpu.shader_cache_dirs.map((d) => (
              <li key={d} className="jv-mono" title={d}>
                {d}
              </li>
            ))}
            {gpu.shader_cache_dirs.length === 0 && <li className="jv-muted-line">未检测到着色器缓存目录</li>}
          </ul>
          <div className="jv-gpu-cache-foot">
            <span className="jv-card-sub">驱动更新后清理可消除卡顿与花屏，首次进游戏会重新编译</span>
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              onClick={() => onNavigate("cleaner")}
            >
              前往深度清理 <ChevronRight size={12} />
            </button>
          </div>
        </section>
      </div>

      <section className="jv-card" aria-label="每游戏 GPU 与 FSO 策略">
        <div className="jv-table-toolbar">
          <span className="jv-card-title">
            <Layers size={12} /> 每游戏显卡偏好与全屏优化
          </span>
          <span className="jv-card-sub">
            下发写入 HKCU UserGpuPreferences / AppCompatFlags，原值记入安全账本可回滚
          </span>
        </div>
        <div className="jv-table-wrap">
          <table className="jv-table jv-table-fixed">
            <colgroup>
              <col style={{ width: "24%" }} />
              <col />
              <col style={{ width: "112px" }} />
              <col style={{ width: "88px" }} />
              <col style={{ width: "96px" }} />
              <col style={{ width: "104px" }} />
            </colgroup>
            <thead>
              <tr>
                <th>游戏</th>
                <th>EXE 路径</th>
                <th>高性能独显</th>
                <th>禁用 FSO</th>
                <th>本次下发</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              {snap.library.map((g) => {
                const applied = ops.gpuApplied[g.id];
                const nothing = !g.gpu_high_perf && !g.disable_fso;
                const hasPath = validExe(g.exe_path, g.exe_name);
                return (
                  <tr key={g.id} className={g.enabled ? "" : "is-off"}>
                    <td>
                      <div className="jv-cell-main" title={g.name}>
                        <Gamepad2 size={11} /> {g.name}
                      </div>
                      <span className={`jv-game-src ${sourceMeta(g.source).cls}`}>
                        {sourceMeta(g.source).label}
                      </span>
                    </td>
                    <td title={g.exe_path || g.exe_name}>
                      <span className="jv-cell-clip jv-mono">{g.exe_path || g.exe_name}</span>
                    </td>
                    <td>
                      <Switch
                        size="sm"
                        checked={g.gpu_high_perf}
                        disabled={busy || !hasPath}
                        ariaLabel={`${g.name} 高性能独显 GpuPreference=2`}
                        onChange={(next) => void ops.upsertProfile({ ...g, gpu_high_perf: next })}
                      />
                    </td>
                    <td>
                      <Switch
                        size="sm"
                        checked={g.disable_fso}
                        disabled={busy || !hasPath}
                        ariaLabel={`${g.name} 禁用全屏优化`}
                        onChange={(next) => void ops.upsertProfile({ ...g, disable_fso: next })}
                      />
                    </td>
                    <td>
                      {applied ? (
                        <button
                          type="button"
                          className="jv-link-btn"
                          title={applied.message}
                          onClick={() => onOpenLedger(applied.ledger_entry_id)}
                        >
                          已下发 <ChevronRight size={11} />
                        </button>
                      ) : (
                        <span className="jv-badge neutral">未下发</span>
                      )}
                    </td>
                    <td>
                      <button
                        type="button"
                        className="jv-btn jv-btn-outline jv-btn-sm"
                        disabled={busy || !hasPath}
                        title={!hasPath ? "请在游戏库中补填 EXE 完整路径" : "一键下发并记入安全账本"}
                        onClick={() => void ops.applyGpuPolicy(g.id)}
                      >
                        <Zap size={11} /> {ops.gameBusyKey === `gpu:${g.id}` ? "下发中" : nothing ? "清除 GPU 策略" : "同步 GPU 策略"}
                      </button>
                    </td>
                  </tr>
                );
              })}
              {snap.library.length === 0 && (
                <tr>
                  <td colSpan={6} className="jv-muted-line">
                    游戏库为空，先在「游戏库与逐游戏策略」中扫描或添加游戏
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
};

// ── Page ─────────────────────────────────────────────────────────────────────
export const GamePage: React.FC<GamePageProps> = ({ ops, bridgeMode, onOpenLedger, onNavigate, isElevated, onRelaunchElevated }) => {
  const [tab, setTab] = useState<GameTab>("library");
  const snap = ops.gameState;
  const last = ops.lastGameAction;
  const armed = snap?.guard_enabled || !!snap?.active_session;
  const status = !snap ? (ops.gameLoading ? "读取中" : "状态未知")
    : snap.active_session ? "调度中" : snap.guard_enabled ? "守护待命" : "待命关闭";

  return (
    <div className="jv-page jv-game-page">
      <PageHeader
        code={MODULE_BY_ID.game.headerCode}
        title="游戏调度"
        description="CPU 拓扑核心分配 · 逐游戏策略 · 反作弊零注入保护 · 每应用 GPU/FSO —— 进场自动调度，退场自动还原，全部改动先记账"
        actions={
          <div className="jv-header-actions">
            <span className={`jv-mono-chip jv-guard-status ${armed && bridgeMode === "online" ? "active" : ""}`}>
              <span className="jv-chip-dot" />
              {bridgeMode !== "online" && "演示 · "}{status}
            </span>
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              disabled={ops.gameLoading}
              onClick={() => void ops.refreshGame()}
            >
              <RefreshCw size={12} /> {ops.gameLoading ? "读取中..." : "刷新状态"}
            </button>
          </div>
        }
      />

      {isElevated === false && (
        <div className="jv-card jv-permission">
          普通权限可能无法调度以管理员身份启动的游戏。
          {onRelaunchElevated && <button className="jv-btn jv-btn-outline jv-btn-sm"
            onClick={onRelaunchElevated}>以管理员提权重启</button>}
        </div>
      )}
      {!snap ? (
        <div className="jv-card jv-empty">
          <Gamepad2 size={16} />
          <span>
            {ops.gameLoading || !ops.gameLoaded
              ? "正在读取 CPU 拓扑与游戏守护状态…"
              : "尚未读取游戏调度状态，点击右上角「刷新状态」重试。"}
          </span>
        </div>
      ) : (
        <>
          <GuardConsole
            snap={snap}
            busyKey={ops.gameBusyKey}
            onSetGuard={(en, mode, grace) => void ops.setGuard(en, mode, grace)}
            onPoll={() => void ops.pollNow()}
          />

          <SessionBanner
            snap={snap}
            busyKey={ops.gameBusyKey}
            onRestore={() => void ops.restoreSession()}
            onOpenLedger={onOpenLedger}
          />

          {last && (last.ledger_entry_id || last.checkpoint_id) && (
            <div className={`jv-hint-strip ${last.ok ? "" : "danger"}`}>
              <span>
                {last.message}
                {last.checkpoint_id && <span className="jv-mono"> · 检查点 {last.checkpoint_id}</span>}
              </span>
              <button
                type="button"
                className="jv-link-btn"
                onClick={() => onOpenLedger(last.ledger_entry_id)}
              >
                前往安全账本 <ChevronRight size={12} />
              </button>
            </div>
          )}

          <TopologyCard topology={snap.topology} session={snap.active_session} />

          <div className="jv-tabs" role="tablist">
            {(
              [
                ["library", `游戏库与逐游戏策略 (${snap.library.length})`],
                [
                  "protect",
                  `反作弊与外设白名单 (${
                    snap.anticheat_rules.length + snap.peripheral_rules.length + snap.user_whitelist.length
                  })`,
                ],
                ["gpu", "GPU 与显示呈现策略"],
              ] as [GameTab, string][]
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={tab === id}
                className={`jv-tab ${tab === id ? "active" : ""}`}
                onClick={() => setTab(id)}
              >
                {label}
              </button>
            ))}
          </div>

          {tab === "library" ? (
            <LibraryTab snap={snap} ops={ops} onOpenLedger={onOpenLedger} />
          ) : tab === "protect" ? (
            <ProtectTab snap={snap} ops={ops} />
          ) : (
            <GpuTab snap={snap} ops={ops} onOpenLedger={onOpenLedger} onNavigate={onNavigate} />
          )}
        </>
      )}
    </div>
  );
};
