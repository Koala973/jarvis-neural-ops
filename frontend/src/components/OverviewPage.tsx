import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Cpu,
  HardDrive,
  Network,
  ShieldCheck,
} from "lucide-react";
import { formatBytes, formatRate, formatUptime } from "../lib/format";
import { BridgeMode } from "../lib/ipc";
import { CockpitPage } from "../lib/navigation";
import { AmbientWeatherData } from "../lib/useAmbientWeather";
import { CoreMicroAction, CorePresenceEffect, useCorePresence } from "../lib/useCorePresence";
import { Phase3Ops } from "../lib/usePhase3Ops";
import {
  AuditReport,
  CoreActivityState,
  DaemonStatus,
  GameGuardSnapshot,
  ScenePresetId,
  TelemetrySnapshot,
  ThemeGrade,
  TunerSnapshot,
} from "../types/protocol";
import { loadStatus, STATE_LABEL } from "./DynamicIsland";
import { CoreEffectSignal, GlassCoreStage } from "./GlassCoreStage";
import { JarvisCoreDialog } from "./JarvisCoreDialog";

export interface OverviewPageProps {
  isMac?: boolean;
  telemetry: TelemetrySnapshot;
  cpuHistory: number[];
  status: DaemonStatus;
  bridgeMode: BridgeMode;
  latencyMs: number | null;
  theme: ThemeGrade;
  glassCoreEnabled: boolean;
  dynamicIslandEnabled: boolean;
  voiceAnnouncer: boolean;
  reducedMotion: boolean;
  activityState: CoreActivityState;
  impulseTick: number;
  scanTick: number;
  dialogFocusSignal: number;
  ai: Phase3Ops;
  auditReport: AuditReport | null;
  tunerState: TunerSnapshot | null;
  gameState: GameGuardSnapshot | null;
  weather: AmbientWeatherData | null;
  onEnableGlassCore: () => void;
  onQuickAudit: () => void;
  onQuickDeepScan: () => void;
  onQuickPurge: () => void;
  onQuickScene: (preset: ScenePresetId) => void;
  onQuickToggleGuard: () => void;
  onNavigate: (page: CockpitPage) => void;
  onOpenLedger: (entryId: string | null) => void;
  notify: (msg: string) => void;
}

const GB = 1024 ** 3;

function formatRemaining(bytes: number) {
  if (bytes < GB) return formatBytes(bytes);
  return bytes >= 1024 * GB
    ? `${(bytes / (1024 * GB)).toFixed(1)} TB`
    : `${(bytes / GB).toFixed(1)} GB`;
}

function diskTone(usedPct: number, freeBytes: number) {
  if (usedPct >= 95 || freeBytes < 20 * GB) return "accent";
  if (usedPct >= 92 || (usedPct >= 88 && freeBytes < 80 * GB)) return "warn";
  return "";
}

// Standalone captions and scan labels live on separate layers of the same-origin
// frame. Keep its interactive WebGL stage and render telemetry in React.
function hideCoreCaptions({ target }: React.SyntheticEvent) {
  if (!(target instanceof HTMLIFrameElement)) return;
  target.contentDocument?.querySelectorAll<HTMLElement>("#micro, #hud, #fx").forEach((layer) => {
    layer.style.display = "none";
  });
}

function buildSparklinePoints(values: number[], width: number, height: number): string {
  if (values.length === 0) return "";
  const step = values.length > 1 ? width / (values.length - 1) : width;
  return values
    .map((v, i) => {
      const x = i * step;
      const y = height - (Math.max(0, Math.min(100, v)) / 100) * (height - 4) - 2;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
}

function reading(value?: number | null) {
  return value != null && Number.isFinite(value) ? value : null;
}

function GpuReadings({ telemetry }: { telemetry: TelemetrySnapshot }) {
  const temp = reading(telemetry.gpu_temp_c);
  const power = reading(telemetry.gpu_power_w);
  const limit = reading(telemetry.gpu_power_limit_w);
  const fan = reading(telemetry.gpu_fan_pct);
  const util = reading(telemetry.gpu_util_pct);
  const total = reading(telemetry.gpu_vram_total_bytes);
  const used = reading(telemetry.gpu_vram_used_bytes);
  if ([temp, power, total, fan, util].every((value) => value == null)) return null;

  const gb = (bytes: number) => (bytes / 1024 ** 3).toFixed(1);
  const activity = [
    util != null && `${util.toFixed(0)}%`,
    fan != null && `风扇 ${fan.toFixed(0)}%`,
  ].filter(Boolean).join(" · ");

  return (
    <dl className="jv-gpu-readings">
      <div>
        <dt>温度</dt>
        <dd className={temp != null && temp >= 85 ? "hot" : temp != null && temp >= 75 ? "warm" : ""}>
          {temp == null ? "—" : `${temp.toFixed(0)}°C`}
        </dd>
      </div>
      <div>
        <dt>功耗</dt>
        <dd>
          {power == null ? "—" : `${power.toFixed(0)}W`}
          {power != null && limit != null && ` / ${limit.toFixed(0)}W`}
        </dd>
      </div>
      <div>
        <dt>显存</dt>
        <dd>
          {used == null ? "—" : gb(used)}
          {total != null && ` / ${gb(total)}`}
          {(used != null || total != null) && " GB"}
          {used != null && total != null && total > 0 && (
            <span className="jv-vram-track">
              <span style={{ width: `${Math.min(100, Math.max(0, used / total * 100))}%` }} />
            </span>
          )}
        </dd>
      </div>
      <div>
        <dt>占用 / 风扇</dt>
        <dd>{activity || "—"}</dd>
      </div>
    </dl>
  );
}

export const OverviewPage: React.FC<OverviewPageProps> = ({
  isMac = false,
  telemetry,
  cpuHistory,
  status,
  bridgeMode,
  latencyMs,
  theme,
  glassCoreEnabled,
  dynamicIslandEnabled,
  voiceAnnouncer,
  reducedMotion,
  activityState,
  impulseTick,
  scanTick,
  dialogFocusSignal,
  ai,
  auditReport,
  tunerState,
  gameState,
  weather,
  onEnableGlassCore,
  onQuickAudit,
  onQuickDeepScan,
  onQuickPurge,
  onQuickScene,
  onQuickToggleGuard,
  onNavigate,
  onOpenLedger,
  notify,
}) => {
  const [processSort, setProcessSort] = useState<"cpu_usage_pct" | "memory_bytes">("cpu_usage_pct");
  const processes = useMemo(
    () => [...telemetry.top_processes]
      .sort((a, b) => b[processSort] - a[processSort] || a.pid - b.pid)
      .slice(0, 6),
    [telemetry.top_processes, processSort]
  );
  const [replyOpen, setReplyOpen] = useState(false);
  const [recentReplyActive, setRecentReplyActive] = useState(false);
  const [localFocusSignal, setLocalFocusSignal] = useState(0);
  const [compactDeckCollapsed, setCompactDeckCollapsed] = useState(false);
  const [effectSignal, setEffectSignal] = useState<CoreEffectSignal | null>(null);
  const [safeCorridor, setSafeCorridor] = useState<[number, number, number, number] | null>(null);

  const overviewRef = useRef<HTMLDivElement | null>(null);
  const leftFlankRef = useRef<HTMLElement | null>(null);
  const rightFlankRef = useRef<HTMLElement | null>(null);
  const readoutRef = useRef<HTMLDivElement | null>(null);
  const dialogAnchorRef = useRef<HTMLDivElement | null>(null);
  const effectSeqRef = useRef(0);
  const lastAssistantIdRef = useRef<string | null>(null);
  const assistantPrimedRef = useRef(false);
  const recentReplyTimerRef = useRef<number | null>(null);
  const safeThrottleRef = useRef<number | null>(null);

  const emitCoreEffect = useCallback((payload: Record<string, unknown>) => {
    const seq = ++effectSeqRef.current;
    setEffectSignal({ seq, payload });
  }, []);

  const handlePresenceEffect = useCallback(
    (eff: CorePresenceEffect) => {
      emitCoreEffect(eff as Record<string, unknown>);
    },
    [emitCoreEffect]
  );

  const bumpFocusInput = useCallback(() => {
    setLocalFocusSignal((prev) => Math.max(Date.now(), prev + 1));
  }, []);

  const presence = useCorePresence({
    telemetry,
    status,
    bridgeMode,
    latencyMs,
    activityState,
    messages: ai.messages,
    auditReport,
    tunerState,
    gameState,
    weather,
    onCoreEffect: handlePresenceEffect,
    onFocusInput: bumpFocusInput,
    onNavigate,
  });

  // Watch for newly arrived AI assistant replies -> 2.4s INFINITY/speaking window + exhale wave
  const latestAssistantId = useMemo(() => {
    for (let i = ai.messages.length - 1; i >= 0; i -= 1) {
      if (ai.messages[i].role === "assistant") return ai.messages[i].id;
    }
    return null;
  }, [ai.messages]);

  useEffect(() => {
    if (!assistantPrimedRef.current) {
      assistantPrimedRef.current = true;
      lastAssistantIdRef.current = latestAssistantId;
      return;
    }
    if (latestAssistantId && latestAssistantId !== lastAssistantIdRef.current) {
      lastAssistantIdRef.current = latestAssistantId;
      emitCoreEffect({ exhale: true });
      setRecentReplyActive(true);
      if (recentReplyTimerRef.current !== null) {
        window.clearTimeout(recentReplyTimerRef.current);
      }
      recentReplyTimerRef.current = window.setTimeout(() => {
        setRecentReplyActive(false);
      }, 2400);
    }
  }, [emitCoreEffect, latestAssistantId]);

  useEffect(() => {
    return () => {
      if (recentReplyTimerRef.current !== null) {
        window.clearTimeout(recentReplyTimerRef.current);
      }
    };
  }, []);

  // Reset primed assistant id when bridgeMode switches so loaded history doesn't fake a fresh exhale
  useEffect(() => {
    assistantPrimedRef.current = false;
    lastAssistantIdRef.current = null;
  }, [bridgeMode]);

  // Compute real center SAFE corridor [L, T, R, B] via ResizeObserver across all viewport sizes.
  // GlassCoreStage uses autoFit + SAFE so the 3D Mobius ring always floats dead-center inside
  // the unobstructed sky above the dialog & telemetry cards — even at minimum window sizes.
  const measureSafeCorridor = useCallback(() => {
    const stage = overviewRef.current;
    if (!stage) return;
    const stageRect = stage.getBoundingClientRect();
    if (stageRect.width < 120 || stageRect.height < 120) return;

    const leftRect = leftFlankRef.current?.getBoundingClientRect();
    const rightRect = rightFlankRef.current?.getBoundingClientRect();
    const dialogRect = dialogAnchorRef.current?.getBoundingClientRect();

    const narrow = window.innerWidth <= 1120;
    const L =
      !narrow && leftRect && leftRect.width > 0
        ? Math.max(12, Math.round(leftRect.right - stageRect.left + 12))
        : 12;
    const R =
      !narrow && rightRect && rightRect.width > 0
        ? Math.min(Math.round(stageRect.width - 12), Math.round(rightRect.left - stageRect.left - 12))
        : Math.round(stageRect.width - 12);
    const readoutRect = readoutRef.current?.getBoundingClientRect();
    const T = readoutRect ? Math.ceil(readoutRect.bottom - stageRect.top) + 6 : 12;
    const B =
      dialogRect && dialogRect.height > 0 && dialogRect.top > stageRect.top + T + 48
        ? Math.round(dialogRect.top - stageRect.top - 8)
        : Math.round(stageRect.height - 14);

    if (R - L >= 80 && B - T >= 64) {
      setSafeCorridor((prev) => {
        if (prev && prev[0] === L && prev[1] === T && prev[2] === R && prev[3] === B) {
          return prev;
        }
        return [L, T, R, B];
      });
    }
  }, []);

  useEffect(() => {
    const scheduleMeasure = () => {
      if (safeThrottleRef.current !== null) return;
      safeThrottleRef.current = window.setTimeout(() => {
        safeThrottleRef.current = null;
        measureSafeCorridor();
      }, 60);
    };

    measureSafeCorridor();
    const rafId = window.requestAnimationFrame(() => measureSafeCorridor());
    const ro = new ResizeObserver(scheduleMeasure);
    if (overviewRef.current) ro.observe(overviewRef.current);
    if (leftFlankRef.current) ro.observe(leftFlankRef.current);
    if (rightFlankRef.current) ro.observe(rightFlankRef.current);
    if (readoutRef.current) ro.observe(readoutRef.current);
    if (dialogAnchorRef.current) ro.observe(dialogAnchorRef.current);
    window.addEventListener("resize", scheduleMeasure);

    return () => {
      window.cancelAnimationFrame(rafId);
      ro.disconnect();
      window.removeEventListener("resize", scheduleMeasure);
      if (safeThrottleRef.current !== null) {
        window.clearTimeout(safeThrottleRef.current);
        safeThrottleRef.current = null;
      }
    };
  }, [measureSafeCorridor, replyOpen, presence.visible, compactDeckCollapsed]);

  const handleMicroAction = useCallback(
    (action: CoreMicroAction) => {
      switch (action.kind) {
        case "open_approvals":
          presence.dismissBubble();
          setReplyOpen(true);
          break;
        case "open_game":
          onNavigate("game");
          break;
        case "purge_memory":
          onQuickPurge();
          break;
        case "open_cleaner":
          onNavigate("cleaner");
          break;
        case "run_audit":
          onQuickAudit();
          break;
        case "open_audit":
          onNavigate("audit");
          break;
        case "open_tuner":
          onNavigate("tuner");
          break;
        case "focus_dialog":
          bumpFocusInput();
          break;
      }
    },
    [bumpFocusInput, onNavigate, onQuickAudit, onQuickPurge, presence]
  );

  const memRatio =
    telemetry.memory_total_bytes > 0
      ? telemetry.memory_used_bytes / telemetry.memory_total_bytes
      : 0;
  const memPct = memRatio * 100;
  const combinedLoad = Math.max(
    0,
    Math.min(1, (telemetry.cpu_usage_pct / 100) * 0.55 + memRatio * 0.45)
  );
  const { alert: highLoadAlert, cpuHigh, memoryHigh } = loadStatus(activityState, telemetry.cpu_usage_pct, memPct);

  const sparkline = buildSparklinePoints(cpuHistory, 244, 34);
  const perCoreVisible = telemetry.cpu_per_core_pct.slice(0, 16);
  const cpuTemp = reading(telemetry.cpu_temp_c);
  const gpuTemp = reading(telemetry.gpu_temp_c);
  const gpuPower = reading(telemetry.gpu_power_w);

  const readoutState: CoreActivityState =
    activityState !== "idle"
      ? activityState
      : recentReplyActive
        ? "voice_speaking"
        : highLoadAlert
          ? "alert"
          : "idle";
  const sourceLabel = bridgeMode === "online" ? "守护在线" : bridgeMode === "bridge_only" ? "守护离线 · 演示" : "演示数据";

  const combinedFocusSignal = Math.max(dialogFocusSignal, localFocusSignal);

  return (
    <div ref={overviewRef} className="jv-overview">
      {/* Full-stage 3D WebGL2 Mobius Glass Core (or 0-GPU static optical reticle) */}
      <div
        className="jv-overview-core-bg"
        onLoadCapture={hideCoreCaptions}
        style={!glassCoreEnabled && safeCorridor ? {
          left: safeCorridor[0],
          top: safeCorridor[1],
          width: safeCorridor[2] - safeCorridor[0],
          height: safeCorridor[3] - safeCorridor[1],
        } : undefined}
      >
        <GlassCoreStage
          enabled={glassCoreEnabled}
          grade={theme}
          activityState={activityState}
          alertActive={highLoadAlert}
          recentReplyActive={recentReplyActive}
          alive={activityState !== "idle" || recentReplyActive || bridgeMode === "online"}
          loadRatio={combinedLoad}
          loadSource={bridgeMode === "online" ? "live" : "demo"}
          impulseTick={impulseTick}
          scanTick={scanTick}
          reducedMotion={reducedMotion}
          safeCorridor={safeCorridor}
          cameraLift={replyOpen}
          effectSignal={effectSignal}
          onEnableCore={onEnableGlassCore}
          onCoreTap={presence.handleCoreTap}
        />
      </div>

      {/* Dual Telemetry Flanks + Center Living Core & Unified Dialog */}
      <div
        className={`jv-overview-grid ${dynamicIslandEnabled ? "" : "no-island"} ${
          compactDeckCollapsed ? "deck-collapsed" : ""
        }`}
      >
        {/* CENTER COLUMN: Restrained Read-only Micro-Status (top) + Living Core Dialog (bottom) */}
        <div className="jv-center-col">
          <div ref={readoutRef} className="jv-core-readout" aria-label="系统运行摘要">
            <div className="jv-core-readout-tag" aria-live="polite">
              <span className={`jv-conn-dot ${highLoadAlert ? "alert" : bridgeMode}`} />
              {sourceLabel}
              {(!dynamicIslandEnabled || (readoutState !== "idle" && readoutState !== "alert")) && (
                <span className={readoutState === "alert" ? "hot" : ""}>{STATE_LABEL[readoutState]}</span>
              )}
            </div>
            <div className="jv-core-readings">
              <span>CPU <b>{telemetry.cpu_usage_pct.toFixed(1)}%</b></span>
              <span>可用内存 <b>{formatRemaining(telemetry.memory_available_bytes)}</b></span>
            </div>
            <div className="jv-core-readings">
              <span>进程 <b>{telemetry.process_count}</b></span>
              <span>运行 <b>{formatUptime(telemetry.uptime_secs)}</b></span>
              {gpuTemp != null && (
                <span>GPU <b>{gpuTemp.toFixed(0)}°C{gpuPower != null && ` · ${gpuPower.toFixed(0)}W`}</b></span>
              )}
            </div>
          </div>

          <div ref={dialogAnchorRef} className="jv-core-dialog-anchor">
            <JarvisCoreDialog
              isMac={isMac}
              ai={ai}
              bridgeMode={bridgeMode}
              voiceAnnouncer={voiceAnnouncer}
              memPct={memPct}
              tunerState={tunerState}
              gameState={gameState}
              bubble={presence.bubble}
              bubbleVisible={presence.visible}
              replyOpen={replyOpen}
              focusSignal={combinedFocusSignal}
              onReplyOpenChange={setReplyOpen}
              onDismissBubble={presence.dismissBubble}
              onBubbleHoverChange={presence.setBubbleHovered}
              onRunMicroAction={handleMicroAction}
              onKeyPulse={() => emitCoreEffect({ keyPulse: true })}
              onIntentCatch={() => emitCoreEffect({ intentCatch: true })}
              onQuickAudit={onQuickAudit}
              onQuickDeepScan={onQuickDeepScan}
              onQuickPurge={onQuickPurge}
              onQuickScene={onQuickScene}
              onQuickToggleGuard={onQuickToggleGuard}
              onNavigate={onNavigate}
              onOpenLedger={onOpenLedger}
              notify={notify}
            />
          </div>
        </div>

        {/* Compact-viewport-only telemetry drawer header (hidden on >1120px desktop) */}
        <div className="jv-compact-deck-bar">
          <div className="jv-compact-deck-meta">
            <span className="jv-chip-dot" />
            <span className="jv-mono">
              TELEMETRY · CPU {telemetry.cpu_usage_pct.toFixed(0)}% · MEM {memPct.toFixed(0)}%
            </span>
          </div>
          <button
            type="button"
            className="jv-compact-deck-toggle"
            onClick={() => setCompactDeckCollapsed((v) => !v)}
            aria-expanded={!compactDeckCollapsed}
          >
            {compactDeckCollapsed ? (
              <>
                <ChevronUp size={13} /> 展开遥测
              </>
            ) : (
              <>
                <ChevronDown size={13} /> 收起遥测
              </>
            )}
          </button>
        </div>

        {/* Unified Telemetry Container: display:contents on >1120px, single scroll tray on <=1120px */}
        <div className="jv-compact-deck">
        {/* LEFT FLANK: CPU / Memory / GPU + Compact Guardian Kernel */}
        <aside
          ref={leftFlankRef}
          className="jv-flank jv-flank-left"
          aria-label="左侧核心硬件与守护概况"
        >
          <section
            className={`jv-card${
              typeof window !== "undefined" &&
              new URLSearchParams(window.location.search).get("focus_card") === "cpu"
                ? " jv-focus-preview"
                : ""
            }`}
          >
            <div className="jv-card-head">
              <span className="jv-card-title">
                <Cpu size={13} /> 处理器遥测
              </span>
              {cpuTemp != null && (
                <span className={`jv-badge ${cpuTemp >= 78 ? "caution" : "neutral"}`}>{cpuTemp.toFixed(0)}°C</span>
              )}
              <span className="jv-card-sub">
                {telemetry.cpu_per_core_pct.length} THREADS
              </span>
            </div>

            <div className="jv-hero-metric">
              <div>
                <span className="jv-big-num">
                  {telemetry.cpu_usage_pct.toFixed(1)}
                </span>
                <span className="jv-big-unit">%</span>
              </div>
              <span
                className={`jv-badge ${
                  cpuHigh
                    ? "caution"
                    : telemetry.cpu_usage_pct >= 55
                      ? "moderate"
                      : "neutral"
                }`}
              >
                {cpuHigh
                  ? "高负载"
                  : telemetry.cpu_usage_pct >= 55
                    ? "中等负载"
                    : "运行平稳"}
              </span>
            </div>

            <div className="jv-cpu-brand" title={telemetry.cpu_brand}>
              {telemetry.cpu_brand || "CPU 信息采集中"}
            </div>

            {sparkline && (
              <svg
                width="100%"
                height="34"
                viewBox="0 0 244 34"
                preserveAspectRatio="none"
                style={{
                  display: "block",
                  background: "var(--jv-surface-muted)",
                  boxShadow: "inset 0 0 0 1px var(--jv-line-2)",
                }}
              >
                <polyline
                  fill="none"
                  stroke={cpuHigh ? "var(--jv-red)" : "var(--jv-switch-active)"}
                  strokeWidth="1.5"
                  points={sparkline}
                />
              </svg>
            )}

            <div className="jv-core-bars">
              {perCoreVisible.map((pct, idx) => (
                <div key={idx} className="jv-core-cell">
                  <div className="jv-core-track" title={`Core ${idx}: ${pct.toFixed(0)}%`}>
                    <div
                      className={`jv-core-fill ${pct >= 78 ? "hot" : ""}`}
                      style={{ height: `${Math.max(6, Math.min(100, pct))}%` }}
                    />
                  </div>
                  <span className="jv-core-idx">
                    {String(idx).padStart(2, "0")}
                  </span>
                </div>
              ))}
            </div>
          </section>

          <section className="jv-card">
            <div className="jv-card-head">
              <span className="jv-card-title">
                <Activity size={13} /> 物理内存
              </span>
              <span className="jv-card-sub">{memPct.toFixed(1)}%</span>
            </div>

            <div className="jv-bar-track" style={{ marginBottom: "9px" }}>
              <div
                className={`jv-bar-fill ${memoryHigh ? "accent" : memPct >= 80 ? "warn" : ""}`}
                style={{ width: `${Math.min(100, memPct)}%` }}
              />
            </div>

            <div className="jv-kv-grid">
              <span className="jv-kv-k">已用内存</span>
              <span className="jv-kv-v">
                {formatBytes(telemetry.memory_used_bytes)}
              </span>
              <span className="jv-kv-k">可用余量</span>
              <span className="jv-kv-v">
                {formatBytes(telemetry.memory_available_bytes)}
              </span>
              <span className="jv-kv-k">总容量</span>
              <span className="jv-kv-v">
                {formatBytes(telemetry.memory_total_bytes)}
              </span>
            </div>
          </section>

          <section className="jv-card">
            <div className="jv-card-head">
              <span className="jv-card-title">
                <ShieldCheck size={13} /> 图形与守护内核
              </span>
              <span className="jv-card-sub">
                {bridgeMode === "online"
                  ? `IPC 往返 ${latencyMs === null ? "—" : `${latencyMs} ms`}`
                  : bridgeMode === "bridge_only" ? "守护离线" : "演示数据"}
              </span>
            </div>

            <div className="jv-gpu-line" title={telemetry.gpu_name || "已集成图形适配器"}>
              <span className="jv-gpu-tag" title={telemetry.sensor_source ?? undefined}>
                GPU{telemetry.sensor_source && ` · ${telemetry.sensor_source}`}
              </span>
              <span className="jv-gpu-name">
                {telemetry.gpu_name || "已集成图形适配器"}
              </span>
            </div>
            <GpuReadings telemetry={telemetry} />

            <div className="jv-kv-grid">
              <span className="jv-kv-k">运行时长 · 进程</span>
              <span className="jv-kv-v">
                {formatUptime(telemetry.uptime_secs)} · {telemetry.process_count}
              </span>
              <span className="jv-kv-k">守护权限</span>
              <span className="jv-kv-v">
                {status.is_elevated ? "管理员高权" : "标准用户"}
              </span>
              <span className="jv-kv-k">{isMac ? "登录自启" : "免 UAC 自启"}</span>
              <span className="jv-kv-v">
                {status.autostart_task_installed ? "已安装" : (
                  <button
                    type="button"
                    className="jv-autostart-link"
                    title={
                      isMac
                        ? "前往「特效与设置」管理 macOS LaunchAgent 登录自启"
                        : "前往「特效与设置」的「守护权限与自启」，点击「安装计划任务自启」"
                    }
                    onClick={() => {
                      onNavigate("settings");
                      requestAnimationFrame(() => document.getElementById("autostart-settings")?.focus());
                    }}
                  >
                    未安装 · 去设置 →
                  </button>
                )}
              </span>
              <span className="jv-kv-k">内核版本 · PID</span>
              <span className="jv-kv-v">
                v{status.version} · #{status.pid}
              </span>
            </div>
          </section>
        </aside>

        {/* RIGHT FLANK: Disks / Network / Top Processes with #PID & CPU Threshold Colors */}
        <aside
          ref={rightFlankRef}
          className="jv-flank jv-flank-right"
          aria-label="右侧存储与进程遥测"
        >
          <section className="jv-card">
            <div className="jv-card-head">
              <span className="jv-card-title">
                <HardDrive size={13} /> 存储卷状态
              </span>
              <span className="jv-card-sub">{telemetry.disks.length} VOLS</span>
            </div>

            {telemetry.disks.length === 0 ? (
              <div style={{ color: "var(--jv-ink-3)", fontSize: "12px" }}>
                未检测到已挂载磁盘卷
              </div>
            ) : (
              telemetry.disks.map((disk) => {
                const known = disk.total_bytes > 0;
                const ratio = known ? (disk.used_bytes / disk.total_bytes) * 100 : 0;
                const tone = known ? diskTone(ratio, disk.available_bytes) : "";
                return (
                  <div key={disk.mount_point} className={`jv-disk-item ${tone}`}>
                    <div className="jv-disk-head">
                      <span className="jv-disk-label" title={disk.name || disk.file_system}>
                        <span className="jv-disk-mount">{disk.mount_point}</span>{" "}
                        {disk.name || disk.file_system}
                      </span>
                      <span className="jv-disk-free">
                        {known ? `剩余 ${formatRemaining(disk.available_bytes)}` : "容量未知"}
                      </span>
                    </div>
                    <div className="jv-bar-track">
                      <div
                        className={`jv-bar-fill ${tone}`}
                        style={{ width: `${Math.min(100, ratio)}%` }}
                      />
                    </div>
                    {known && (
                      <div className="jv-disk-head jv-mono">
                        <span>已用 {formatBytes(disk.used_bytes)} / {formatBytes(disk.total_bytes)}</span>
                        <span>{ratio.toFixed(1)}%</span>
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </section>

          <section className="jv-card">
            <div className="jv-card-head">
              <span className="jv-card-title">
                <Network size={13} /> 网络实时速率
              </span>
              <span className="jv-card-sub">I/O</span>
            </div>
            <div className="jv-net-pair">
              <div className="jv-net-box">
                <div className="jv-net-label">下行 RX ↓</div>
                <div className="jv-net-val">
                  {formatRate(telemetry.net_rx_bytes_per_sec)}
                </div>
              </div>
              <div className="jv-net-box">
                <div className="jv-net-label">上行 TX ↑</div>
                <div className="jv-net-val">
                  {formatRate(telemetry.net_tx_bytes_per_sec)}
                </div>
              </div>
            </div>
          </section>

          <section className="jv-card">
            <div className="jv-card-head">
              <span className="jv-card-title">高占用进程 TOP</span>
              <div className="jv-proc-sort" role="group" aria-label="高占用进程排序">
                <button type="button" aria-pressed={processSort === "cpu_usage_pct"} onClick={() => setProcessSort("cpu_usage_pct")}>
                  按 CPU
                </button>
                <button type="button" aria-pressed={processSort === "memory_bytes"} onClick={() => setProcessSort("memory_bytes")}>
                  按内存
                </button>
              </div>
            </div>
            <table className="jv-proc-list" aria-label="高占用进程">
              <thead>
                <tr>
                  <th scope="col">进程 / PID</th>
                  <th scope="col" aria-sort={processSort === "cpu_usage_pct" ? "descending" : undefined}>CPU</th>
                  <th scope="col" aria-sort={processSort === "memory_bytes" ? "descending" : undefined}>内存</th>
                </tr>
              </thead>
              <tbody>
                {processes.length === 0 && <tr><td colSpan={3}>暂无进程数据</td></tr>}
                {processes.map((p) => (
                  <tr key={p.pid}>
                    <td title={`${p.name} (PID ${p.pid})`}>
                      <span className="jv-proc-ident">
                        <span className="jv-proc-name">{p.name}</span>
                        <span className="jv-proc-pid">#{p.pid}</span>
                      </span>
                    </td>
                    <td className={p.cpu_usage_pct >= 30 ? "hot" : p.cpu_usage_pct >= 12 ? "warn" : ""}>
                      {p.cpu_usage_pct.toFixed(1)}%
                    </td>
                    <td>{formatBytes(p.memory_bytes)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        </aside>
        </div>
      </div>
    </div>
  );
};
