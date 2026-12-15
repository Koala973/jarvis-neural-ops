import { useCallback, useEffect, useRef, useState } from "react";
import { formatBytes, formatUptime } from "./format";
import { BridgeMode } from "./ipc";
import { CockpitPage } from "./navigation";
import { AmbientWeatherData } from "./useAmbientWeather";
import {
  AiChatMessage,
  AuditReport,
  CoreActivityState,
  DaemonStatus,
  GameGuardSnapshot,
  TelemetrySnapshot,
  TunerSnapshot,
} from "../types/protocol";

const LAST_SEEN_KEY = "jarvis.cockpit.last_seen.v1";
const RETURN_THRESHOLD_MS = 30 * 60 * 1000;
const BUBBLE_AUTO_FADE_MS = 9000;
const SINGLE_TAP_WINDOW_MS = 2400;
const RAPID_POKE_WINDOW_MS = 3000;
const EXPLODE_COOLDOWN_MS = 4000;
const DEDUPE_RING_SIZE = 6;

export type CorePresenceMode =
  | "RETURN_GREETING"
  | "SINGLE_TAP"
  | "PLAYFUL_BURST"
  | "RAPID_POKE"
  | "BUSY_TAP";

export type CoreMicroActionKind =
  | "open_approvals"
  | "open_game"
  | "purge_memory"
  | "open_cleaner"
  | "run_audit"
  | "open_audit"
  | "open_tuner"
  | "focus_dialog";

export interface CoreMicroAction {
  label: string;
  kind: CoreMicroActionKind;
}

export interface CorePresenceBubble {
  id: number;
  mode: CorePresenceMode;
  tag: string;
  text: string;
  action?: CoreMicroAction;
}

export interface CorePresenceEffect {
  invert?: boolean;
  explode?: boolean;
  impulse?: boolean;
}

export interface UseCorePresenceParams {
  telemetry: TelemetrySnapshot;
  status: DaemonStatus;
  bridgeMode: BridgeMode;
  latencyMs: number | null;
  activityState: CoreActivityState;
  messages: AiChatMessage[];
  auditReport: AuditReport | null;
  tunerState: TunerSnapshot | null;
  gameState: GameGuardSnapshot | null;
  weather: AmbientWeatherData | null;
  onCoreEffect: (effect: CorePresenceEffect) => void;
  onFocusInput?: () => void;
  onNavigate?: (page: CockpitPage) => void;
}

export interface CorePresenceState {
  bubble: CorePresenceBubble | null;
  visible: boolean;
  handleCoreTap: (tap?: { x: number; y: number; ts: number }) => void;
  dismissBubble: () => void;
  setBubbleHovered: (hovered: boolean) => void;
}

function getTimeGreeting(date: Date): string {
  const h = date.getHours();
  if (h < 5) return "夜深了";
  if (h < 9) return "早安";
  if (h < 12) return "上午好";
  if (h < 14) return "午安";
  if (h < 18) return "下午好";
  if (h < 22) return "晚上好";
  return "夜里好";
}

function isBusyActivity(state: CoreActivityState): boolean {
  return (
    state === "scanning" ||
    state === "cleaning" ||
    state === "auditing" ||
    state === "tuning" ||
    state === "ai_thinking" ||
    state === "voice_listening" ||
    state === "voice_speaking"
  );
}

const BUSY_TEXT: Partial<Record<CoreActivityState, { tag: string; lines: string[] }>> = {
  scanning: {
    tag: "SCANNING",
    lines: [
      "深度扫描正在并行推进中，先别急，扫完马上汇总可回收空间。",
      "规则引擎还在盘点目录与大文件，稍等几秒出结果。",
    ],
  },
  cleaning: {
    tag: "CLEANING",
    lines: [
      "正在安全执行清理批次，完成后会立即生成回收战报。",
      "清理管线运行中，当前操作不会中断。",
    ],
  },
  auditing: {
    tag: "AUDITING",
    lines: [
      "六维全机体检正在并行采集硬件、存储与启动项指标，马上就好。",
      "诊断探针还在扫描各子系统，完成后我会把隐患挑出来。",
    ],
  },
  tuning: {
    tag: "TUNING",
    lines: [
      "系统调优变更正在原子写入安全账本，稍候片刻。",
      "正在落盘调优指令并记录检查点，不用打断它。",
    ],
  },
  ai_thinking: {
    tag: "REASONING",
    lines: [
      "正在推演你的问题并核对实机上下文，马上把回复送回来。",
      "神经中枢演算中，结果马上就到。",
    ],
  },
  voice_listening: {
    tag: "LISTENING",
    lines: [
      "声纹通道正开着呢，直接说就行，说完再点一次麦克风结束。",
      "正在收音中，说完整句话我会直接转写进输入框。",
    ],
  },
  voice_speaking: {
    tag: "SPEAKING",
    lines: [
      "语音播报正在进行中，随时可以在回复栏点静音停止。",
      "正在朗读最新回复，说完自动回归待机。",
    ],
  },
};

export function useCorePresence(params: UseCorePresenceParams): CorePresenceState {
  const [bubble, setBubble] = useState<CorePresenceBubble | null>(null);
  const [visible, setVisible] = useState(false);

  const paramsRef = useRef(params);
  paramsRef.current = params;

  const bubbleIdRef = useRef(0);
  const tapHistoryRef = useRef<number[]>([]);
  const lastExplodeRef = useRef(0);
  const ringRef = useRef<string[]>([]);
  const hoveredRef = useRef(false);
  const fadeTimerRef = useRef<number | null>(null);
  const greetingCheckedRef = useRef(false);
  const greetingUpdatedWithWeatherRef = useRef(false);
  const greetingUpdatedOnlineRef = useRef(false);
  const initialMockTelemetryTsRef = useRef(params.telemetry.timestamp_ms);

  const clearFadeTimer = useCallback(() => {
    if (fadeTimerRef.current !== null) {
      window.clearTimeout(fadeTimerRef.current);
      fadeTimerRef.current = null;
    }
  }, []);

  const scheduleAutoFade = useCallback(() => {
    clearFadeTimer();
    if (hoveredRef.current) return;
    fadeTimerRef.current = window.setTimeout(() => {
      setVisible(false);
    }, BUBBLE_AUTO_FADE_MS);
  }, [clearFadeTimer]);

  const dismissBubble = useCallback(() => {
    clearFadeTimer();
    setVisible(false);
  }, [clearFadeTimer]);

  const setBubbleHovered = useCallback(
    (hovered: boolean) => {
      hoveredRef.current = hovered;
      if (hovered) {
        clearFadeTimer();
      } else if (visible) {
        scheduleAutoFade();
      }
    },
    [clearFadeTimer, scheduleAutoFade, visible]
  );

  const pickNonRepeating = useCallback(
    (candidates: Array<{ key: string; text: string; action?: CoreMicroAction }>) => {
      if (candidates.length === 0) return null;
      const recent = ringRef.current;
      const fresh = candidates.find((c) => !recent.includes(c.key));
      const chosen = fresh ?? candidates[0];
      ringRef.current = [...recent.slice(-(DEDUPE_RING_SIZE - 1)), chosen.key];
      return chosen;
    },
    []
  );

  const emitBubble = useCallback(
    (mode: CorePresenceMode, tag: string, text: string, action?: CoreMicroAction) => {
      const id = ++bubbleIdRef.current;
      setBubble({ id, mode, tag, text, action });
      setVisible(true);
      scheduleAutoFade();
    },
    [scheduleAutoFade]
  );

  const buildGreetingBubble = useCallback((): {
    text: string;
    action?: CoreMicroAction;
  } => {
    const { telemetry, bridgeMode, messages, gameState, weather } = paramsRef.current;
    const memPct =
      telemetry.memory_total_bytes > 0
        ? Math.round((telemetry.memory_used_bytes / telemetry.memory_total_bytes) * 100)
        : 0;
    const cpuPct = Math.round(telemetry.cpu_usage_pct);
    const greeting = getTimeGreeting(new Date());

    const parts: string[] = [`${greeting}，主机已就位。`];
    if (weather) {
      parts.push(`${weather.city} ${Math.round(weather.tempC)}°C ${weather.condition}，`);
    }

    const pendingApprovals = messages.flatMap((m) =>
      m.approvals.filter((a) => a.status === "pending")
    );

    if (pendingApprovals.length > 0) {
      parts.push(
        `当前有 ${pendingApprovals.length} 张 AI 审批卡待你确认，CPU ${cpuPct}% / 内存 ${memPct}%。`
      );
      return {
        text: parts.join(""),
        action: { label: "查看审批卡", kind: "open_approvals" },
      };
    }

    if (gameState?.active_session) {
      parts.push(
        `游戏守护正在护航「${gameState.active_session.game_name}」，CPU ${cpuPct}% / 内存 ${memPct}%。`
      );
      return {
        text: parts.join(""),
        action: { label: "游戏调度", kind: "open_game" },
      };
    }

    const lastAssistant = [...messages]
      .reverse()
      .find((m) => m.role === "assistant" && m.content.trim().length > 0);
    if (lastAssistant && bridgeMode === "online") {
      parts.push(`CPU ${cpuPct}% · 内存 ${memPct}%，上次神经中枢记录已同步就绪。`);
    } else if (bridgeMode !== "online") {
      parts.push(`当前为离线演示态，CPU ${cpuPct}% · 内存 ${memPct}%，可以直接对话或试跑体检。`);
    } else {
      parts.push(
        `CPU ${cpuPct}% · 内存 ${memPct}%，系统已连续运行 ${formatUptime(telemetry.uptime_secs)}。`
      );
    }

    if (memPct >= 80) {
      return {
        text: parts.join(""),
        action: { label: "释放内存", kind: "purge_memory" },
      };
    }
    return {
      text: parts.join(""),
      action: { label: "六维体检", kind: "run_audit" },
    };
  }, []);

  // Return / first-visit greeting check (>= 30 min away or first visit)
  useEffect(() => {
    if (greetingCheckedRef.current) return;
    greetingCheckedRef.current = true;
    const now = Date.now();
    let shouldGreet = true;
    try {
      const raw = window.localStorage.getItem(LAST_SEEN_KEY);
      if (raw) {
        const lastSeen = Number(raw);
        if (Number.isFinite(lastSeen) && now - lastSeen < RETURN_THRESHOLD_MS) {
          shouldGreet = false;
        }
      }
      window.localStorage.setItem(LAST_SEEN_KEY, String(now));
    } catch {
      // Ignore storage errors
    }

    if (shouldGreet) {
      const { text, action } = buildGreetingBubble();
      ringRef.current = [...ringRef.current.slice(-(DEDUPE_RING_SIZE - 1)), "return-greeting"];
      emitBubble("RETURN_GREETING", "ONLINE // BRIEF", text, action);
    }
  }, [buildGreetingBubble, emitBubble]);

  // Periodically touch last_seen while user is active in cockpit
  useEffect(() => {
    const touch = () => {
      try {
        window.localStorage.setItem(LAST_SEEN_KEY, String(Date.now()));
      } catch {
        // Ignore
      }
    };
    const id = window.setInterval(touch, 60_000);
    window.addEventListener("beforeunload", touch);
    return () => {
      window.clearInterval(id);
      window.removeEventListener("beforeunload", touch);
      clearFadeTimer();
    };
  }, [clearFadeTimer]);

  // If weather finishes loading while the initial RETURN_GREETING is still visible, refresh it once with real weather
  useEffect(() => {
    if (
      !params.weather ||
      greetingUpdatedWithWeatherRef.current ||
      !visible ||
      bubble?.mode !== "RETURN_GREETING"
    ) {
      return;
    }
    greetingUpdatedWithWeatherRef.current = true;
    const { text, action } = buildGreetingBubble();
    setBubble((prev) => (prev ? { ...prev, text, action } : prev));
  }, [bubble?.mode, buildGreetingBubble, params.weather, visible]);

  // If the bridge transitions from initial "demo" to live "online" and real host telemetry has arrived
  // (timestamp_ms advanced past initial mock snapshot) while RETURN_GREETING is visible, replace pre-probe text.
  useEffect(() => {
    if (
      params.bridgeMode !== "online" ||
      params.telemetry.timestamp_ms === initialMockTelemetryTsRef.current ||
      greetingUpdatedOnlineRef.current ||
      !visible ||
      bubble?.mode !== "RETURN_GREETING"
    ) {
      return;
    }
    greetingUpdatedOnlineRef.current = true;
    const { text, action } = buildGreetingBubble();
    setBubble((prev) => (prev ? { ...prev, text, action } : prev));
  }, [
    bubble?.mode,
    buildGreetingBubble,
    params.bridgeMode,
    params.telemetry.timestamp_ms,
    visible,
  ]);

  const handleCoreTap = useCallback(
    (tap?: { x: number; y: number; ts: number }) => {
      const now = tap?.ts && Number.isFinite(tap.ts) ? tap.ts : Date.now();
      const {
        telemetry,
        status,
        bridgeMode,
        latencyMs,
        activityState,
        messages,
        auditReport,
        tunerState,
        gameState,
        weather,
        onCoreEffect,
        onFocusInput,
      } = paramsRef.current;

      // Branch 5: BUSY_TAP — report real in-flight progress without disrupting
      if (isBusyActivity(activityState)) {
        const meta = BUSY_TEXT[activityState];
        if (meta) {
          const picked = pickNonRepeating(
            meta.lines.map((line, i) => ({
              key: `busy:${activityState}:${i}`,
              text: line,
            }))
          );
          if (picked) emitBubble("BUSY_TAP", meta.tag, picked.text);
        }
        return;
      }

      // Track sliding tap window
      const recent3s = tapHistoryRef.current.filter((t) => now - t <= RAPID_POKE_WINDOW_MS);
      recent3s.push(now);
      tapHistoryRef.current = recent3s;

      const countIn3s = recent3s.length;
      const countIn2_4s = recent3s.filter((t) => now - t <= SINGLE_TAP_WINDOW_MS).length;

      const memPct =
        telemetry.memory_total_bytes > 0
          ? Math.round((telemetry.memory_used_bytes / telemetry.memory_total_bytes) * 100)
          : 0;
      const cpuPct = telemetry.cpu_usage_pct.toFixed(1);
      const topProc = telemetry.top_processes[0];

      // Branch 4: RAPID_POKE (>= 5 taps in 3.0s -> explode 3.4s with 4s cooldown)
      if (countIn3s >= 5) {
        const canExplode = now - lastExplodeRef.current >= EXPLODE_COOLDOWN_MS;
        if (canExplode) {
          lastExplodeRef.current = now;
          onCoreEffect({ explode: true });
        }
        const picked = pickNonRepeating([
          {
            key: "rapid:1",
            text: canExplode
              ? `好吧，三层玻璃晶格给你拆开看 3.4 秒——里面正盯着 ${telemetry.process_count} 个本机进程呢。`
              : `拆解结构还在归位冷却中，当前 CPU ${cpuPct}% · 内存 ${memPct}%，一切都在掌控里。`,
          },
          {
            key: "rapid:2",
            text: canExplode
              ? `连续戳满 ${countIn3s} 下，触发爆炸拆解视图！放心，守护核心本身稳得很（CPU ${cpuPct}%）。`
              : `别把莫比乌斯环戳散架啦，等这轮冷却结束再玩，有事也可以直接在下面发指令。`,
          },
          {
            key: "rapid:3",
            text: canExplode
              ? `全层结构已展开 3.4 秒，目前内存占用 ${memPct}%，需要我帮你体检或清内存吗？`
              : `手速挺快，冷却一过就给你再展开一次；现在要跑一轮体检吗？`,
            action: { label: "六维体检", kind: "run_audit" },
          },
        ]);
        if (picked) emitBubble("RAPID_POKE", "EXPLODED VIEW", picked.text, picked.action);
        return;
      }

      // Branch 3: PLAYFUL_BURST (3–4 taps in 2.4s -> invert Möbius strip)
      if (countIn2_4s >= 3) {
        onCoreEffect({ invert: true });
        const picked = pickNonRepeating([
          {
            key: "burst:1",
            text: `翻个莫比乌斯环给你看——目前 CPU ${cpuPct}%，内存 ${memPct}%，随时待命。`,
          },
          {
            key: "burst:2",
            text: `收到三连击，拓扑反转已完成。主机已经平稳运行 ${formatUptime(telemetry.uptime_secs)} 了。`,
          },
          {
            key: "burst:3",
            text: topProc
              ? `在呢在呢，刚帮你翻了个面。眼下最活跃的是 ${topProc.name}（CPU ${topProc.cpu_usage_pct.toFixed(1)}%）。`
              : `在呢在呢，刚帮你翻了个面。有什么优化任务直接交代就行。`,
          },
          {
            key: "burst:4",
            text:
              bridgeMode === "online" && latencyMs !== null
                ? `莫比乌斯带反转一次！本地守护链路延迟 ${latencyMs} ms，响应跟手。`
                : `莫比乌斯带反转一次！当前处于演示模式，全套交互都能先试手。`,
          },
        ]);
        if (picked) emitBubble("PLAYFUL_BURST", "INVERT // PULSE", picked.text);
        return;
      }

      // Branch 2: SINGLE_TAP (1–2 taps in 2.4s -> prioritized real-data insight + 1 micro-action + gentle input focus)
      onFocusInput?.();

      const pendingApprovals = messages.flatMap((m) =>
        m.approvals.filter((a) => a.status === "pending")
      );
      const hotDisk = telemetry.disks.find(
        (d) => d.total_bytes > 0 && (d.used_bytes / d.total_bytes) * 100 >= 88
      );
      const auditIssues = auditReport
        ? auditReport.critical_count + auditReport.warn_count
        : 0;
      const enabledStartups = tunerState
        ? tunerState.startup_items.filter((s) => s.enabled).length
        : 0;

      const candidates: Array<{
        key: string;
        tag: string;
        text: string;
        action?: CoreMicroAction;
      }> = [];

      // Priority 1: Pending AI approvals
      if (pendingApprovals.length > 0) {
        const first = pendingApprovals[0];
        candidates.push({
          key: `tap:approval:${first.id}`,
          tag: "PENDING APPROVAL",
          text: `有 ${pendingApprovals.length} 张 AI 审批卡正在等你确认，第一项是「${first.title}」。`,
          action: { label: "查看审批卡", kind: "open_approvals" },
        });
      }

      // Priority 2: Active game session
      if (gameState?.active_session) {
        const s = gameState.active_session;
        candidates.push({
          key: `tap:game:${s.game_id}:${s.suppressed_count}`,
          tag: "GAME GUARD LIVE",
          text: `「${s.game_name}」实战护航中，已压制 ${s.suppressed_count} 个后台进程，当前 CPU ${cpuPct}%。`,
          action: { label: "查看游戏调度", kind: "open_game" },
        });
      }

      // Priority 3: Resource pressure (CPU / MEM / Disk)
      if (telemetry.cpu_usage_pct >= 75) {
        candidates.push({
          key: `tap:cpu-high:${topProc?.name ?? "cpu"}`,
          tag: "CPU LOAD",
          text: topProc
            ? `处理器负载偏高（${cpuPct}%），${topProc.name}（#${topProc.pid}）正占 ${topProc.cpu_usage_pct.toFixed(1)}%。`
            : `处理器负载偏高（${cpuPct}%），共有 ${telemetry.process_count} 个活跃进程。`,
          action: { label: "前往调优", kind: "open_tuner" },
        });
      }
      if (memPct >= 80) {
        candidates.push({
          key: "tap:mem-high",
          tag: "MEMORY PRESSURE",
          text: `物理内存已用 ${memPct}%（剩余 ${formatBytes(telemetry.memory_available_bytes)}），可以顺手释放一次 Standby 缓存。`,
          action: { label: "释放内存", kind: "purge_memory" },
        });
      }
      if (hotDisk) {
        const diskPct = Math.round((hotDisk.used_bytes / hotDisk.total_bytes) * 100);
        candidates.push({
          key: `tap:disk-high:${hotDisk.mount_point}`,
          tag: "STORAGE ALERT",
          text: `${hotDisk.mount_point} 卷已使用 ${diskPct}%（仅剩 ${formatBytes(hotDisk.available_bytes)}），建议做一次深度清理扫描。`,
          action: { label: "深度清理", kind: "open_cleaner" },
        });
      }

      // Priority 4: Audit findings or startup clutter
      if (auditReport && auditIssues > 0) {
        candidates.push({
          key: `tap:audit-issues:${auditReport.report_id}`,
          tag: "AUDIT INSIGHT",
          text: `最近一次六维体检评分 ${auditReport.health_score}，还有 ${auditIssues} 项警告/隐患待处理。`,
          action: { label: "查看体检报告", kind: "open_audit" },
        });
      }
      if (enabledStartups >= 8) {
        candidates.push({
          key: `tap:startup:${enabledStartups}`,
          tag: "STARTUP ITEMS",
          text: `检测到 ${enabledStartups} 个已启用的开机自启项，精简非必要项可加快冷启动。`,
          action: { label: "治理启动项", kind: "open_tuner" },
        });
      }

      // Priority 5: Comfortable / steady real telemetry insights (diverse pool so ring never repeats)
      candidates.push(
        {
          key: "tap:steady-load",
          tag: "TELEMETRY",
          text: `当前状态平稳：CPU ${cpuPct}%，内存 ${formatBytes(telemetry.memory_used_bytes)} / ${formatBytes(telemetry.memory_total_bytes)}（${memPct}%）。`,
          action: { label: "六维体检", kind: "run_audit" },
        },
        {
          key: "tap:steady-top",
          tag: "TOP PROCESS",
          text: topProc
            ? `本机共 ${telemetry.process_count} 个进程，当前排首位的是 ${topProc.name}（#${topProc.pid}，内存 ${formatBytes(topProc.memory_bytes)}）。`
            : `本机当前共有 ${telemetry.process_count} 个活跃进程，整体资源充裕。`,
          action: { label: "深度清理", kind: "open_cleaner" },
        },
        {
          key: "tap:steady-daemon",
          tag: "DAEMON LINK",
          text:
            bridgeMode === "online"
              ? `守护内核 v${status.version} 在线${latencyMs !== null ? `（延迟 ${latencyMs} ms）` : ""}，${status.is_elevated ? "管理员高权就绪" : "当前为标准用户权限"}。`
              : `当前处于离线演示模式，主机运行 ${formatUptime(telemetry.uptime_secs)}，可以直接跟我对话。`,
          action: { label: "开始对话", kind: "focus_dialog" },
        },
        {
          key: "tap:steady-uptime",
          tag: "SYSTEM UPTIME",
          text: weather
            ? `${weather.city} 现在 ${Math.round(weather.tempC)}°C ${weather.condition}；本机已运行 ${formatUptime(telemetry.uptime_secs)}，内存余量 ${formatBytes(telemetry.memory_available_bytes)}。`
            : `主机已连续运行 ${formatUptime(telemetry.uptime_secs)}，可用内存余量 ${formatBytes(telemetry.memory_available_bytes)}。`,
          action: { label: "释放内存", kind: "purge_memory" },
        }
      );

      const picked = pickNonRepeating(candidates);
      if (picked) {
        const matched = candidates.find((c) => c.key === picked.key);
        emitBubble("SINGLE_TAP", matched?.tag ?? "JARVIS", picked.text, picked.action);
      }
    },
    [emitBubble, pickNonRepeating]
  );

  return {
    bubble,
    visible,
    handleCoreTap,
    dismissBubble,
    setBubbleHovered,
  };
}
