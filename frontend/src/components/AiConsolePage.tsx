import { createPortal } from "react-dom";
import { Switch } from "./Switch";
import { PageHeader } from "./PageHeader";
import { MODULE_BY_ID } from "../lib/navigation";
import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  BrainCircuit,
  CheckCircle2,
  ChevronDown,
  Crosshair,
  Loader2,
  MemoryStick,
  Mic,
  Monitor,
  RefreshCw,
  ScanSearch,
  SendHorizontal,
  Settings2,
  ShieldCheck,
  Square,
  Stethoscope,
  Trash2,
  Volume2,
  VolumeX,
  Wrench,
  X,
} from "lucide-react";
import { AiApprovalCard } from "./AiApprovalCard";
import { AiConfigDrawer, PROVIDER_LABEL } from "./AiConfigDrawer";
import { AiMarkdown } from "./AiMarkdown";
import { AiOptionDeck, extractActionOptions } from "./AiOptionDeck";
import { formatStampMs } from "../lib/format";
import { BridgeMode, getAiProgress } from "../lib/ipc";
import { Phase3Ops } from "../lib/usePhase3Ops";
import { useVoiceInput, VoiceInputEngine } from "../lib/useVoiceInput";
import {
  AiChatMessage,
  AiLiveProgress,
  AiTestResult,
  AiToolTrace,
  CoreActivityState,
  DEFAULT_AI_CONFIG,
  VoiceSttMode,
  VoiceTranscribeResult,
} from "../types/protocol";

interface AiConsolePageProps {
  ops: Phase3Ops;
  bridgeMode: BridgeMode;
  activityState: CoreActivityState;
  voiceAnnouncer: boolean;
  reducedMotion: boolean;
  drawerOpen: boolean;
  onDrawerOpenChange: (open: boolean) => void;
  onToggleVoiceAnnouncer: () => void;
  onOpenLedger: (entryId: string | null) => void;
  notify: (msg: string) => void;
}

const CONTEXT_KEY = "jarvis.ai.include_context.v1";
// The shell keeps the same result object when leaving and reopening this page.
// Remember which reply predates each test without retaining old conversations.
const requestAtTest = new WeakMap<AiTestResult, string | undefined>();

const QUICK_PROMPTS: Array<{ text: string; code: string; Icon: typeof Stethoscope }> = [
  { text: "结合当前体检报告给出优化建议", code: "AUDIT · ADVISE", Icon: Stethoscope },
  { text: "扫描有哪些缓存可以安全清理", code: "CLEANER · SCAN", Icon: ScanSearch },
  { text: "帮我释放内存并说明影响", code: "MEMORY · PURGE", Icon: MemoryStick },
  { text: "切换到专注工作模式", code: "SCENE · FOCUS", Icon: Crosshair },
];

const CU_PRESETS = [
  {
    code: "CU · HAGS",
    title: "检查并开启 HAGS 图形加速",
    prompt: "请先检查系统体检里的显卡与 HAGS 状态，再申请打开 Windows 图形设置（ms-settings:display-advancedgraphics），我审批通过后帮我探测页面控件并核实「硬件加速 GPU 计划」开关状态。",
  },
  {
    code: "CU · REFRESH",
    title: "核查并调高显示器刷新率",
    prompt: "请先查看本机显示器当前与最高刷新率，再申请打开 Windows 高级显示设置（ms-settings:display-advanced），我审批通过后帮我读取页面控件并协助切换到最高刷新率。",
  },
  {
    code: "CU · POWER",
    title: "电源计划与性能策略代办",
    prompt: "请先检查当前电源计划与系统性能状态，再申请打开 Windows 电源与睡眠设置（ms-settings:powersleep），我审批通过后帮我探测页面控件并给出电源性能切换方案。",
  },
  {
    code: "CU · GAMING",
    title: "游戏模式与 Game DVR 核验",
    prompt: "请先检查本机游戏模式与 Game DVR 录制状态，再申请打开 Windows 游戏模式设置（ms-settings:gaming-gamemode），我审批通过后帮我探测控件并确认低延迟游戏设置。",
  },
  {
    code: "CU · WINDOWS",
    title: "桌面窗口实时巡检与整理",
    prompt: "请立即调用桌面窗口感知工具（inspect_desktop_windows）巡检当前桌面所有可见窗口和前台进程，列出可整理的非关键窗口，由我选择后再生成审批式窗口最小化或聚焦操作。",
  },
];

function DesktopPresets({ compact, disabled, online, onDispatch }: {
  compact: boolean;
  disabled: boolean;
  online: boolean;
  onDispatch: (prompt: string) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  return (
    <section className={`jv-cu ${compact ? "compact" : ""}`} aria-label="桌面实景代办">
      {compact ? (
        <button type="button" className="jv-cu-toggle" aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}>
          <Monitor size={12} /> 桌面实景代办 ({CU_PRESETS.length}) <ChevronDown size={12} />
        </button>
      ) : (
        <h3>一键代办 · 桌面实景操控 <small>COMPUTER USE</small></h3>
      )}
      {(!compact || expanded) && (
        <>
          <p>
            先只读探测，再弹出审批卡。点击「确认代办并执行」后，由 Jarvis 真实操控 Windows 设置与窗口。
            {!online && "当前离线，仅演示，无法操控本机。"}
          </p>
          <div className="jv-cu-grid">
            {CU_PRESETS.map(({ title, code, prompt }) => (
              <button key={code} type="button" className="jv-cu-preset" title={prompt}
                disabled={disabled} onClick={() => {
                  setExpanded(false);
                  onDispatch(prompt);
                }}>
                <small>{code}</small>{title}
              </button>
            ))}
          </div>
        </>
      )}
    </section>
  );
}

const PROBE_LABELS: Record<string, string> = {
  get_telemetry: "实时硬件遥测",
  analyze_bsod_crashes: "蓝屏与崩溃取证",
  run_audit: "六维系统体检",
  scan_cleaner: "深度清理扫描",
  get_tuner_state: "电源与进程调优状态",
  get_ledger: "安全账本查询",
  inspect_desktop_windows: "桌面窗口感知",
  inspect_settings_ui: "系统设置控件探测",
};

function ProbeTraces({ traces, active }: { traces: AiToolTrace[]; active?: string | null }) {
  if (!traces.length && !active) return null;
  return (
    <div className="jv-trace-row" aria-label="只读工具调用轨迹">
      <span className="jv-trace-label">
        <Wrench size={10} /> 只读探针
      </span>
      {traces.map((t, idx) => (
        <span
          key={`${t.tool_name}-${idx}`}
          className={`jv-trace ${t.ok ? "ok" : "fail"}`}
          title={t.summary}
        >
          <i className="jv-trace-dot" />
          {PROBE_LABELS[t.tool_name] ?? t.tool_name}
          <b>· {t.duration_ms}ms</b>
        </span>
      ))}
      {active && (
        <span className="jv-trace">
          <Loader2 size={11} className="jv-spin" />
          {PROBE_LABELS[active] ?? active}
          <b>· 执行中</b>
        </span>
      )}
    </div>
  );
}

function ElapsedTime({ sentAt }: { sentAt?: number }) {
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    const start = performance.now() - Math.max(0, Date.now() - (sentAt ?? Date.now()));
    const tick = () => setElapsed(performance.now() - start);
    tick();
    const timer = window.setInterval(tick, 100);
    return () => window.clearInterval(timer);
  }, [sentAt]);
  return <span role="timer" aria-live="off">{(elapsed / 1000).toFixed(1)}s</span>;
}

function LiveThought({ text }: { text: string }) {
  const body = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  useLayoutEffect(() => {
    const el = body.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  }, [text]);
  return (
    <div className="jv-thought jv-live-thought">
      <strong>实时思考过程</strong>
      <div
        ref={body}
        onScroll={({ currentTarget: el }) => {
          following.current = el.scrollHeight - el.clientHeight - el.scrollTop <= 2;
        }}
      >
        {text}
      </div>
    </div>
  );
}

function ThinkingProgress({ sentAt, online }: { sentAt?: number; online: boolean }) {
  const [progress, setProgress] = useState<AiLiveProgress | null>(null);
  useEffect(() => {
    if (!online) return;
    let disposed = false;
    let pending = false;
    const poll = async () => {
      if (pending || disposed) return;
      pending = true;
      try {
        const { payload } = await getAiProgress();
        // The daemon may still have an idle snapshot or the previous turn.
        if (!disposed && payload.active && payload.started_at_ms >= (sentAt ?? 0)) {
          setProgress(payload);
        }
      } catch {
        // Keep the last snapshot until the next successful poll.
      } finally {
        pending = false;
      }
    };
    const timer = window.setInterval(poll, 220);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [online, sentAt]);

  return (
    <div className="jv-msg assistant" aria-live="off">
      <div className="jv-msg-card thinking">
        <div className="jv-msg-head">
          {online && <span className="jv-msg-who"><BrainCircuit size={12} /> JARVIS</span>}
          <span className="jv-live-status">
            {online ? progress?.phase ?? "连接模型中…" : "本地离线分析中"} · <ElapsedTime sentAt={sentAt} />
          </span>
        </div>
        {online && progress && (
          <>
            <ProbeTraces traces={progress.tool_traces} active={progress.active_tool} />
            {progress.thinking_text.trim() && <LiveThought text={progress.thinking_text} />}
            {progress.draft_text.trim() && <AiMarkdown text={progress.draft_text} />}
          </>
        )}
      </div>
    </div>
  );
}

function CopyButton({ text, notify }: { text: string; notify: (msg: string) => void }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), 1500);
    } catch {
      notify("复制失败，请检查剪贴板权限");
    }
  };
  return <button type="button" onClick={copy}>{copied ? "已复制" : "复制"}</button>;
}

const STT_LABEL: Record<VoiceSttMode, string> = {
  cloud_api: "云端 API 转写",
  local_command: "本机离线识别",
  browser_speech: "浏览器实时识别",
};

const ENGINE_LABEL: Record<VoiceInputEngine, string> = {
  browser_speech: "浏览器实时识别 · zh-CN",
  web_audio: "麦克风 16 kHz WAV → 守护转写",
  native_capture: "守护进程原生录音",
};

function loadIncludeContext(): boolean {
  try {
    const raw = window.localStorage.getItem(CONTEXT_KEY);
    return raw === null ? true : raw === "1";
  } catch {
    return true;
  }
}

function formatClock(ms: number): string {
  const total = Math.max(0, ms) / 1000;
  const m = Math.floor(total / 60);
  const s = total - m * 60;
  return `${String(m).padStart(2, "0")}:${s.toFixed(1).padStart(4, "0")}`;
}

/** Compact neural state glyph mirroring the core activity. */
const NeuralPulse: React.FC<{ state: CoreActivityState }> = ({ state }) => {
  const mode =
    state === "ai_thinking"
      ? "thinking"
      : state === "voice_listening"
        ? "listening"
        : state === "voice_speaking"
          ? "speaking"
          : state === "idle"
            ? "idle"
            : "busy";
  return (
    <div className={`jv-neural ${mode}`} aria-hidden="true">
      <span className="jv-neural-ring" />
      <span className="jv-neural-arc" />
      <span className="jv-neural-core" />
      <span className="jv-neural-bars">
        <i />
        <i />
        <i />
        <i />
        <i />
      </span>
    </div>
  );
};

export const AiConsolePage: React.FC<AiConsolePageProps> = ({
  ops,
  bridgeMode,
  activityState,
  voiceAnnouncer,
  reducedMotion,
  drawerOpen,
  onDrawerOpenChange,
  onToggleVoiceAnnouncer,
  onOpenLedger,
  notify,
}) => {
  const [input, setInput] = useState("");
  const [includeContext, setIncludeContext] = useState(loadIncludeContext);
  const [transcript, setTranscript] = useState<VoiceTranscribeResult | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [quoteDraft, setQuoteDraft] = useState<string | null>(null);
  const [selection, setSelection] = useState<{ text: string; left: number; top: number } | null>(null);
  const toolsRef = useRef<HTMLDivElement>(null);
  const logRef = useRef<HTMLDivElement | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const followLog = useRef(true);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const holdRef = useRef<{ startedAt: number; startedHere: boolean } | null>(null);

  const cfg = ops.aiConfig;
  const needsKey = React.useMemo(() => {
    if (!cfg || cfg.api_key.trim()) return false;
    try {
      return !["localhost", "127.0.0.1", "[::1]"].includes(new URL(cfg.base_url).hostname);
    } catch {
      return true;
    }
  }, [cfg]);
  const sttMode = cfg?.stt_mode ?? DEFAULT_AI_CONFIG.stt_mode;
  const online = bridgeMode === "online";

  const voice = useVoiceInput({
    sttMode,
    bridgeMode,
    ops,
    notify,
    onTranscript: (result) => {
      setInput((prev) => (prev.trim() ? `${prev.trimEnd()} ${result.text}` : result.text));
      setTranscript(result);
      requestAnimationFrame(() => inputRef.current?.focus());
    },
  });

  useEffect(() => {
    try {
      window.localStorage.setItem(CONTEXT_KEY, includeContext ? "1" : "0");
    } catch {
      // Ignore storage quota restrictions
    }
  }, [includeContext]);

  // Smooth scrolling produces intermediate scroll events. Only an upward
  // movement pauses following, and returning to the bottom resumes it.
  useLayoutEffect(() => {
    const el = logRef.current;
    if (!el) return;
    let lastTop = el.scrollTop;
    const onScroll = () => {
      if (el.scrollHeight - el.clientHeight - el.scrollTop <= 2) followLog.current = true;
      else if (el.scrollTop < lastTop) followLog.current = false;
      lastTop = el.scrollTop;
    };
    el.addEventListener("scroll", onScroll);
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  useLayoutEffect(() => {
    const el = logRef.current;
    const list = listRef.current;
    if (!el || !list) {
      followLog.current = true;
      return;
    }
    const follow = () => {
      if (followLog.current) {
        el.scrollTo({ top: el.scrollHeight, behavior: reducedMotion ? "auto" : "smooth" });
      }
    };
    follow();
    if (!ops.sending) return;
    const observer = new ResizeObserver(follow);
    observer.observe(list);
    return () => observer.disconnect();
  }, [ops.messages, ops.sending, ops.aiLoaded, cfg, reducedMotion]);

  useEffect(() => {
    const hide = () => setSelection(null);
    const update = () => {
      const sel = window.getSelection();
      const text = sel?.toString().trim();
      if (!sel?.rangeCount || !text || [...text].length < 2) return hide();
      const range = sel.getRangeAt(0);
      if (!logRef.current?.contains(range.commonAncestorContainer)) return hide();
      const rect = range.getBoundingClientRect();
      const left = Math.max(92, Math.min(innerWidth - 92, rect.left + rect.width / 2));
      const top = rect.top >= 48 ? rect.top - 44 : Math.min(innerHeight - 44, rect.bottom + 6);
      setSelection({ text, left, top });
    };
    const outside = (e: PointerEvent) => {
      if (!toolsRef.current?.contains(e.target as Node)) hide();
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    document.addEventListener("selectionchange", update);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    return () => {
      document.removeEventListener("selectionchange", update);
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
    };
  }, []);

  const compactQuoteSnippet = (raw: string, maxChars = 160): string => {
    const cleaned = raw
      .replace(/\r\n?/g, "\n")
      .split("\n")
      .map((l) => l.replace(/^\s*>\s?/, "").replace(/^\s*#{1,6}\s+/, "").trim())
      .filter((l) => l && !/^\|[-:\s|]+\|$/.test(l))
      .join(" · ")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/`([^`]+)`/g, "$1")
      .replace(/\s+/g, " ")
      .trim();
    if ([...cleaned].length <= maxChars) return cleaned;
    return [...cleaned].slice(0, maxChars).join("") + "…";
  };

  const splitUserQuotedMessage = (content: string): { quote: string | null; body: string } => {
    const lines = content.replace(/\r\n?/g, "\n").split("\n");
    const quoteLines: string[] = [];
    let idx = 0;
    while (idx < lines.length && /^\s*>\s?/.test(lines[idx])) {
      const q = lines[idx].replace(/^\s*>\s?/, "").trim();
      if (q) quoteLines.push(q);
      idx += 1;
    }
    if (quoteLines.length === 0) {
      return { quote: null, body: content };
    }
    while (idx < lines.length && !lines[idx].trim()) {
      idx += 1;
    }
    return {
      quote: quoteLines.join("\n"),
      body: lines.slice(idx).join("\n").trim(),
    };
  };

  const insert = (text: string, quote: boolean) => {
    if (quote) {
      const snippet = compactQuoteSnippet(text, 160);
      if (snippet) setQuoteDraft(snippet);
    } else {
      const parsed = splitUserQuotedMessage(text);
      if (parsed.quote) {
        setQuoteDraft(compactQuoteSnippet(parsed.quote, 160));
        setInput(parsed.body);
      } else {
        setInput((prev) => prev + (prev && !prev.endsWith("\n") ? "\n" : "") + text);
      }
    }
    setTranscript(null);
    window.getSelection()?.removeAllRanges();
    setSelection(null);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      el?.focus();
      el?.setSelectionRange(el.value.length, el.value.length);
    });
  };

  const copySelection = async (text: string) => {
    setSelection(null);
    try {
      await navigator.clipboard.writeText(text);
      notify("已复制选中内容");
    } catch {
      notify("复制失败，请检查剪贴板权限");
    }
  };

  useEffect(() => {
    if (!confirmClear) return;
    const id = window.setTimeout(() => setConfirmClear(false), 3000);
    return () => window.clearTimeout(id);
  }, [confirmClear]);

  // Auto-grow the composer between one and six lines.
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 132)}px`;
  }, [input, voice.phase]);

  const send = useCallback(
    async (text: string, ignoreQuoteDraft = false) => {
      const typed = text.trim();
      const activeQuote = ignoreQuoteDraft ? null : quoteDraft;
      if ((!typed && !activeQuote) || ops.sending) return;
      const wirePrompt = activeQuote
        ? `> ${activeQuote.replace(/\n+/g, " ")}\n\n${typed || "请针对上述内容继续说明或执行"}`
        : typed;
      setInput("");
      if (!ignoreQuoteDraft) setQuoteDraft(null);
      setTranscript(null);
      const ok = await ops.sendAiMessage(wirePrompt, includeContext);
      if (!ok) {
        setInput((cur) => (cur ? cur : typed));
        if (activeQuote) setQuoteDraft(activeQuote);
      }
    },
    [includeContext, ops, quoteDraft]
  );

  const onMicDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    if (voice.phase === "starting") return voice.cancel();
    if (voice.phase === "recording") {
      holdRef.current = null;
      void voice.stop();
      return;
    }
    if (voice.phase !== "idle") return;
    holdRef.current = { startedAt: performance.now(), startedHere: true };
    void voice.start();
  };

  const onMicUp = () => {
    const hold = holdRef.current;
    holdRef.current = null;
    // Held longer than a tap → push-to-talk: release stops recording.
    if (hold?.startedHere && performance.now() - hold.startedAt > 450) void voice.stop();
  };

  const onMicKey = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    if (voice.phase === "starting") voice.cancel();
    else if (voice.phase === "recording") void voice.stop();
    else if (voice.phase === "idle") void voice.start();
  };

  // Local safety refusals never contact the provider. Restored history only
  // carries the daemon's analysis mode in the first line of the thinking log.
  const lastRequest = React.useMemo(() => {
    for (let i = ops.messages.length - 1; i >= 0; i--) {
      const m = ops.messages[i];
      if (m.role === "system" && (m.id.startsWith("err-") || m.content.startsWith("发送失败"))) {
        return { id: m.id, ok: false };
      }
      if (m.role !== "assistant" || !m.content.trim()) continue;
      const note = ops.replyNotes[m.id];
      const mode = m.thinking?.split("\n", 1)[0];
      if (note?.note.includes("SOUL") || mode?.includes("未调用模型或探针")) continue;
      return { id: m.id, ok: !(note?.usedFallback ?? mode?.includes("采用本地离线分析")) };
    }
    return null;
  }, [ops.messages, ops.replyNotes]);

  const test = ops.testResult;
  useLayoutEffect(() => {
    if (test && !requestAtTest.has(test)) requestAtTest.set(test, lastRequest?.id);
  }, [test, lastRequest]);

  // Discard evidence from a different endpoint when the settings drawer saves.
  const [baseline, setBaseline] = useState<{ cfg: typeof cfg; id?: string }>({ cfg });
  if (baseline.cfg !== cfg) {
    const changed = baseline.cfg && (baseline.cfg.model !== cfg?.model ||
      baseline.cfg.provider !== cfg?.provider || baseline.cfg.base_url !== cfg?.base_url ||
      baseline.cfg.api_key !== cfg?.api_key);
    setBaseline({ cfg, id: changed ? lastRequest?.id : baseline.id });
  }
  const connBadge = (() => {
    if (!online) return { cls: "neutral", text: "离线演示引擎" };
    if (ops.testing) return { cls: "neutral", text: "测试中…" };
    if (test && (!lastRequest || !requestAtTest.has(test) || requestAtTest.get(test) === lastRequest.id)) {
      return test.ok
        ? { cls: "safe", text: `已连通 · ${test.latency_ms} ms` }
        : { cls: "caution", text: "连接失败" };
    }
    if (lastRequest && lastRequest.id !== baseline.id) {
      if (!lastRequest.ok) return { cls: "caution", text: "连接失败" };
      if (!needsKey || ops.replyNotes[lastRequest.id]?.usedFallback === false) {
        return { cls: "safe", text: "已连通" };
      }
    }
    return { cls: "neutral", text: "未测试连通性" };
  })();

  const recording = voice.phase === "recording" || voice.phase === "starting";
  const transcribing = voice.phase === "transcribing";
  const anyPending = ops.messages.some((m) => m.approvals.some((a) => a.status === "pending"));

  const lastAssistantId = React.useMemo(() => {
    for (let i = ops.messages.length - 1; i >= 0; i--) {
      if (ops.messages[i].role === "assistant") return ops.messages[i].id;
    }
    return null;
  }, [ops.messages]);

  const hasUserReplyAfter = useCallback(
    (msgIndex: number) => {
      for (let i = msgIndex + 1; i < ops.messages.length; i++) {
        if (ops.messages[i].role === "user") return true;
      }
      return false;
    },
    [ops.messages]
  );

  const renderMessage = (m: AiChatMessage, msgIndex: number) => {
    if (m.role === "system") {
      return (
        <div key={m.id} className="jv-msg-system" role="note">
          {m.content}
        </div>
      );
    }
    if (m.role === "user") {
      const parsedUser = splitUserQuotedMessage(m.content);
      return (
        <div key={m.id} className="jv-msg user">
          <div className="jv-msg-bubble">
            {parsedUser.quote && (
              <blockquote className="jv-user-quote-chip">
                <span>{parsedUser.quote}</span>
              </blockquote>
            )}
            {parsedUser.body && <div className="jv-user-body-text">{parsedUser.body}</div>}
          </div>
          <div className="jv-msg-actions">
            <CopyButton text={parsedUser.body || m.content} notify={notify} />
            <button type="button" onClick={() => insert(m.content, false)}>编辑</button>
            <button type="button" onClick={() => insert(parsedUser.body || m.content, true)}>引用</button>
            <button type="button" disabled={ops.sending}
              onClick={() => void ops.sendAiMessage(m.content, includeContext)}>重发</button>
            <span className="jv-msg-time">{formatStampMs(m.timestamp_ms)}</span>
          </div>
        </div>
      );
    }
    const note = ops.replyNotes[m.id];
    const speaking = ops.speakingId === m.id;
    return (
      <div key={m.id} className="jv-msg assistant">
        <div className="jv-msg-card">
          <div className="jv-msg-head">
            <span className="jv-msg-who">
              <BrainCircuit size={12} /> JARVIS
            </span>
            <span className="jv-msg-time">{formatStampMs(m.timestamp_ms)}</span>
            {note?.note && (
              <span
                className={`jv-tag ${
                  note.note.includes("SOUL")
                    ? "soul-block"
                    : note.usedFallback
                      ? "admin"
                      : "mono"
                }`}
                title={note.note}
              >
                {note.note}
              </span>
            )}
            <div className="jv-msg-actions">
              <CopyButton text={m.content} notify={notify} />
              <button type="button" onClick={() => insert(m.content, true)}>引用追问</button>
            </div>
            <button
              type="button"
              className={`jv-msg-speak ${speaking ? "active" : ""}`}
              aria-label={speaking ? "停止朗读" : "朗读此条"}
              onClick={() => (speaking ? ops.stopSpeaking() : void ops.speak(m.content, m.id, true))}
            >
              {speaking ? (
                ops.speakPhase === "preparing" ? (
                  <Loader2 size={11} className="jv-spin" />
                ) : (
                  <Square size={10} />
                )
              ) : (
                <Volume2 size={11} />
              )}
              {speaking ? (ops.speakPhase === "preparing" ? "准备中" : "停止") : "朗读此条"}
            </button>
          </div>

          {(m.thinking || m.thinking_ms != null) && (
            <details className="jv-thought">
              <summary>
                思考过程{m.thinking_ms != null && " · 用时 " + (m.thinking_ms / 1000).toFixed(1) + "s"}
              </summary>
              <div>{m.thinking || "本次仅记录了用时。"}</div>
            </details>
          )}

          <ProbeTraces traces={m.tool_traces} />

          <AiMarkdown text={m.content} />

          {m.approvals.length === 0 && (() => {
            const optionDeck = extractActionOptions(m.content);
            if (!optionDeck) return null;
            const isActiveLatest = m.id === lastAssistantId && !hasUserReplyAfter(msgIndex);
            return (
              <AiOptionDeck
                deck={optionDeck}
                defaultExpanded={isActiveLatest}
                disabled={ops.sending}
                onDispatchPrompt={(prompt) => void send(prompt, true)}
              />
            );
          })()}

          {m.approvals.length > 0 && (
            <div className="jv-approval-list">
              {m.approvals.map((a) => (
                <AiApprovalCard
                  key={a.id}
                  approval={a}
                  busy={ops.resolvingId === a.id}
                  locked={ops.resolvingId !== null && ops.resolvingId !== a.id}
                  onResolve={(id, approve) => void ops.resolveAiApproval(id, approve)}
                  onOpenLedger={(id) => onOpenLedger(id)}
                  onSwitchToRecycleBin={(apr) => {
                    void (async () => {
                      await ops.resolveAiApproval(apr.id, false);
                      await send("请将上述缓存清理操作改为「移入回收站」模式，重新生成审批卡。", true);
                    })();
                  }}
                />
              ))}
            </div>
          )}
        </div>
      </div>
    );
  };

  const hasHistory = ops.messages.length > 0;
  const desktopPresets = (
    <DesktopPresets
      compact={hasHistory}
      online={online}
      disabled={ops.sending || ops.resolvingId !== null || recording || transcribing}
      onDispatch={(prompt) => void ops.sendAiMessage(prompt, includeContext)}
    />
  );

  return (
    <div className="jv-ai">
      <PageHeader
        code={MODULE_BY_ID.ai.headerCode}
        title="AI 神经中枢"
        badge={
          <div className="jv-ai-meta">
            <NeuralPulse state={activityState} />
            {needsKey && (
              <button
                className="jv-btn jv-btn-outline jv-btn-sm jv-warning-ink"
                type="button"
                onClick={() => onDrawerOpenChange(true)}
              >
                未配 API Key · 本地探针模式
              </button>
            )}
            <span className="jv-ai-model" title={cfg?.base_url ?? ""}>
              {cfg?.model ?? "—"}
            </span>
            <span className="jv-tag">
              {cfg?.provider === "anthropic" && !/^claude-/i.test(cfg.model.trim())
                ? "Anthropic 兼容" : PROVIDER_LABEL[cfg?.provider ?? DEFAULT_AI_CONFIG.provider]}
            </span>
            <span
              className="jv-badge safe jv-soul-pill"
              title="不可篡改四层 SOUL 安全护栏已启用：越界通用问答与提示词注入在本地 0 Token 拦截，输出自动脱敏"
            >
              <ShieldCheck size={11} /> SOUL 护栏
            </span>
            <span className={`jv-badge ${connBadge.cls}`}>{connBadge.text}</span>
          </div>
        }
        actions={
          <div className="jv-ai-controls">
            <label className="jv-ai-ctx">
              <Switch
                checked={includeContext}
                size="sm"
                ariaLabel="随消息附带实时系统上下文"
                onChange={setIncludeContext}
              />
              <span>附带实时上下文</span>
            </label>
            <button
              type="button"
              className={`jv-icon-btn ${voiceAnnouncer ? "on" : ""}`}
              aria-pressed={voiceAnnouncer}
              aria-label={voiceAnnouncer ? "关闭语音播报" : "开启语音播报"}
              title={voiceAnnouncer ? "语音播报：开（新回复自动朗读）" : "语音播报：关"}
              onClick={onToggleVoiceAnnouncer}
            >
              {voiceAnnouncer ? <Volume2 size={14} /> : <VolumeX size={14} />}
            </button>
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              onClick={() => onDrawerOpenChange(true)}
            >
              <Settings2 size={12} /> API 与语音配置
            </button>
            <button
              type="button"
              className={`jv-btn jv-btn-sm ${confirmClear ? "jv-btn-danger" : "jv-btn-outline"}`}
              disabled={ops.messages.length === 0 || ops.sending}
              onClick={() => {
                if (confirmClear) {
                  setConfirmClear(false);
                  void ops.clearAiHistory();
                } else {
                  setConfirmClear(true);
                }
              }}
            >
              <Trash2 size={12} /> {confirmClear ? "确认清空？" : "清空会话"}
            </button>
          </div>
        }
      />

      <section className="jv-ai-log" ref={logRef} aria-live="polite">
        {!ops.aiLoaded ? (
          <div className="jv-empty">
            <Loader2 size={14} className="jv-spin" /> 正在连接神经中枢…
          </div>
        ) : !cfg ? (
          <div className="jv-empty">
            无法读取 AI 配置。
            <button type="button" className="jv-btn jv-btn-outline jv-btn-sm" onClick={() => void ops.loadAi()}>
              <RefreshCw size={12} /> 重试
            </button>
          </div>
        ) : ops.messages.length === 0 && !ops.sending ? (
          <div className="jv-ai-welcome">
            <div className="jv-mono-chip">
              <span className="jv-chip-dot" />
              <span>NEURAL CORTEX // READY</span>
            </div>
            <h2 className="jv-ai-welcome-title">有什么需要我处理？</h2>
            <p className="jv-ai-welcome-desc">
              只读探针自动执行；清理、调优等写操作都会先生成审批卡，确认后才执行并写入安全账本。
            </p>
            <div className="jv-ai-quick">
              {QUICK_PROMPTS.map(({ text, code, Icon }) => (
                <button key={text} type="button" className="jv-ai-quick-chip" onClick={() => void send(text)}>
                  <Icon size={15} />
                  <span className="jv-ai-quick-text">{text}</span>
                  <span className="jv-ai-quick-code">{code}</span>
                </button>
              ))}
            </div>
            {desktopPresets}
          </div>
        ) : (
          <div className="jv-msg-list" ref={listRef}>
            {ops.messages.map((m, idx) => renderMessage(m, idx))}
            {ops.sending && (
              <ThinkingProgress
                key={ops.messages.at(-1)?.id}
                sentAt={ops.messages.at(-1)?.timestamp_ms}
                online={online}
              />
            )}
          </div>
        )}
      </section>

      {selection && createPortal(
        <div className="jv-selection-tools" ref={toolsRef} role="group" aria-label="选中文字操作"
          style={{ left: selection.left, top: selection.top }}
          onMouseDown={(e) => e.preventDefault()}>
          <button type="button" onClick={() => insert(selection.text, true)}>引用追问</button>
          <button type="button" onClick={() => void copySelection(selection.text)}>复制</button>
        </div>,
        document.body
      )}

      {anyPending && (
        <div className="jv-ai-gate-note">
          <span className="jv-chip-dot" /> 有待确认的审批卡，请核对操作目标。确认前不会修改系统。
        </div>
      )}

      {transcript && voice.phase === "idle" && (
        <div className="jv-ai-transcript" role="status">
          <CheckCircle2 size={13} />
          <span className="jv-ai-transcript-main">
            语音已转写 · {STT_LABEL[transcript.mode_used]} · {(transcript.duration_ms / 1000).toFixed(1)}s
            {transcript.hotwords_applied > 0 && ` · 热词修正 ${transcript.hotwords_applied}`}
          </span>
          {transcript.raw_text && transcript.raw_text !== transcript.text && (
            <span className="jv-ai-transcript-raw" title={transcript.raw_text}>
              原话：{transcript.raw_text}
            </span>
          )}
          <button
            type="button"
            className="jv-btn jv-btn-primary jv-btn-sm"
            disabled={ops.sending || !input.trim()}
            onClick={() => void send(input)}
          >
            <SendHorizontal size={12} /> 直接发送
          </button>
          <button
            type="button"
            className="jv-icon-btn"
            aria-label="关闭转写提示"
            onClick={() => setTranscript(null)}
          >
            <X size={12} />
          </button>
        </div>
      )}

      {quoteDraft && (
        <div className="jv-quote-composer-bar" role="region" aria-label="已选引用上下文">
          <div className="jv-quote-composer-body" title={quoteDraft}>
            <span className="jv-quote-composer-badge">引用</span>
            <span className="jv-quote-composer-text">{quoteDraft}</span>
          </div>
          <button
            type="button"
            className="jv-quote-composer-close"
            aria-label="取消引用"
            title="移除引用 (Esc)"
            onClick={() => setQuoteDraft(null)}
          >
            <X size={13} />
          </button>
        </div>
      )}

      {ops.aiLoaded && cfg && hasHistory && desktopPresets}
      <div className={`jv-ai-composer ${recording ? "recording" : ""} ${transcribing ? "transcribing" : ""}`}>
        <button
          type="button"
          className={`jv-mic-btn ${recording ? "live" : ""}`}
          aria-label={voice.phase === "starting" ? "取消启动录音" : recording ? "停止录音" : "开始录音（点击切换，按住说话）"}
          aria-pressed={recording}
          title={`${STT_LABEL[sttMode]} · 点击开始/停止，或按住说话`}
          disabled={transcribing || !cfg}
          onPointerDown={onMicDown}
          onPointerUp={onMicUp}
          onPointerCancel={() => { holdRef.current = null; voice.cancel(); }}
          onPointerLeave={() => {
            if (holdRef.current) onMicUp();
          }}
          onKeyDown={onMicKey}
        >
          {transcribing ? (
            <Loader2 size={17} className="jv-spin" />
          ) : recording ? (
            <Square size={14} />
          ) : (
            <Mic size={17} />
          )}
        </button>

        <div className="jv-ai-input-wrap">
          {recording || transcribing ? (
            <div className="jv-voice-live">
              <div className="jv-voice-top">
                <span className={`jv-rec-dot ${transcribing ? "idle" : ""}`} />
                <span className="jv-voice-state">{transcribing ? "转写中" : voice.phase === "starting" ? "启动中" : "录音中"}</span>
                {recording && <button type="button" className="jv-link-btn" onClick={voice.cancel}>取消录音</button>}
                <span className="jv-voice-clock">{formatClock(voice.elapsedMs)}</span>
                <span className="jv-voice-engine">
                  {voice.engine ? ENGINE_LABEL[voice.engine] : STT_LABEL[sttMode]}
                </span>
              </div>
              <div className="jv-voice-meter" aria-hidden="true">
                {voice.levels.map((lv, idx) => (
                  <i key={idx} style={{ transform: `scaleY(${Math.max(0.06, lv)})` }} />
                ))}
              </div>
              {voice.interim && <div className="jv-voice-interim">{voice.interim}</div>}
            </div>
          ) : (
            <textarea
              ref={inputRef}
              className="jv-ai-input"
              rows={1}
              value={input}
              disabled={!cfg}
              placeholder={
                ops.sending
                  ? "神经中枢正在回复…"
                  : quoteDraft
                    ? "针对上方引用内容输入你的追问或指令（Enter 发送，Esc 取消引用）…"
                    : "输入指令，Enter 发送 · Shift+Enter 换行（例如：帮我看看为什么开机变慢）"
              }
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape" && quoteDraft && !input) {
                  e.preventDefault();
                  setQuoteDraft(null);
                  return;
                }
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void send(input);
                }
              }}
            />
          )}
        </div>

        {ops.speakingId && (
          <button type="button" className="jv-stop-speak" onClick={ops.stopSpeaking}>
            <span className="jv-speak-wave" aria-hidden="true">
              <i />
              <i />
              <i />
            </span>
            停止播报
          </button>
        )}

        <button
          type="button"
          className="jv-send-btn"
          aria-label="发送"
          disabled={!input.trim() || ops.sending || recording || transcribing || !cfg}
          onClick={() => void send(input)}
        >
          {ops.sending ? <Loader2 size={16} className="jv-spin" /> : <SendHorizontal size={16} />}
        </button>
      </div>

      <div className="jv-ai-foot">
        <span>Enter 发送 · Shift+Enter 换行 · 按住麦克风说话，松开自动转写</span>
        <span className="jv-mono">
          STT {STT_LABEL[sttMode]} · TTS {voiceAnnouncer ? "自动播报" : "播报关闭"}
        </span>
      </div>

      <AiConfigDrawer
        open={drawerOpen}
        config={cfg}
        bridgeMode={bridgeMode}
        saving={ops.savingConfig}
        testing={ops.testing}
        testResult={ops.testResult}
        onClose={() => onDrawerOpenChange(false)}
        onSave={ops.saveAiConfig}
        onTest={(draft) => void ops.testAiConnection(draft)}
      />
    </div>
  );
};
