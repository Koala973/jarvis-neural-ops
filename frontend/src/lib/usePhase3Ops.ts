import { Dispatch, SetStateAction, useCallback, useEffect, useRef, useState } from "react";
import {
  BridgeMode,
  clearAiHistory as rpcClearAiHistory,
  getAiConfig as rpcGetAiConfig,
  getAiHistory as rpcGetAiHistory,
  IpcError,
  resolveAiApproval as rpcResolveAiApproval,
  sendAiMessage as rpcSendAiMessage,
  testAiConnection as rpcTestAiConnection,
  TypedRpcResult,
  updateAiConfig as rpcUpdateAiConfig,
  voiceCancelCapture,
  voiceSpeak as rpcVoiceSpeak,
  voiceStartCapture as rpcVoiceStartCapture,
  voiceStopAndTranscribe as rpcVoiceStopAndTranscribe,
  voiceTranscribeAudio as rpcVoiceTranscribeAudio,
} from "./ipc";
import {
  createMockAiConfig,
  createMockAiHistory,
  mockClearAiHistory,
  mockResolveAiApproval,
  mockSendAiMessage,
  mockTestAiConnection,
  mockUpdateAiConfig,
  mockVoiceSpeak,
  mockVoiceStartCapture,
  mockVoiceStopAndTranscribe,
  mockVoiceTranscribeAudio,
} from "./mockData";
import { soundEngine } from "./sound";
import { voicePlayer } from "./voicePlayer";
import {
  AiChatMessage,
  AiConfig,
  AiPendingApproval,
  AiTestResult,
  CoreActivityState,
  VoiceCaptureState,
  VoiceTranscribeResult,
} from "../types/protocol";

export interface Phase3Deps {
  bridgeMode: BridgeMode;
  voiceAnnouncer: boolean;
  setActivityState: Dispatch<SetStateAction<CoreActivityState>>;
  bumpImpulse: () => void;
  notify: (msg: string) => void;
  onLatency: (ms: number) => void;
  onDaemonUnreachable: () => void;
  /** Called after an approved AI action changed the system (refresh ledger/tuner). */
  onSystemChanged: () => void;
}

export interface AiReplyNote {
  usedFallback: boolean;
  note: string;
}

export type SpeakPhase = "preparing" | "playing";

export interface Phase3Ops {
  aiConfig: AiConfig | null;
  aiLoaded: boolean;
  aiLoading: boolean;
  messages: AiChatMessage[];
  replyNotes: Record<string, AiReplyNote>;
  sending: boolean;
  savingConfig: boolean;
  testing: boolean;
  testResult: AiTestResult | null;
  resolvingId: string | null;
  speakingId: string | null;
  speakPhase: SpeakPhase | null;
  loadAi: () => Promise<void>;
  saveAiConfig: (cfg: AiConfig) => Promise<boolean>;
  testAiConnection: (draft?: AiConfig) => Promise<void>;
  clearAiHistory: () => Promise<void>;
  sendAiMessage: (prompt: string, includeSystemContext: boolean) => Promise<boolean>;
  resolveAiApproval: (approvalId: string, approve: boolean) => Promise<void>;
  speak: (text: string, messageId: string, manual?: boolean) => Promise<void>;
  stopSpeaking: () => void;
  voiceStartNative: () => Promise<VoiceCaptureState>;
  voiceStopNative: () => Promise<VoiceTranscribeResult>;
  voiceCancelNative: () => Promise<void>;
  voiceTranscribeWav: (wavBase64: string) => Promise<VoiceTranscribeResult>;
  setListening: (listening: boolean) => void;
}

class StaleBridgeModeError extends Error {
  constructor() {
    super("stale bridge mode");
  }
}

/** True when a call was dropped because the bridge mode changed mid-flight. */
export function isStaleModeError(err: unknown): boolean {
  return err instanceof StaleBridgeModeError;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

const sameConfig = (a: AiConfig, b: AiConfig) => JSON.stringify(a) === JSON.stringify(b);

export function usePhase3Ops(deps: Phase3Deps): Phase3Ops {
  const {
    bridgeMode,
    voiceAnnouncer,
    setActivityState,
    bumpImpulse,
    notify,
    onLatency,
    onDaemonUnreachable,
    onSystemChanged,
  } = deps;

  const [aiConfig, setAiConfig] = useState<AiConfig | null>(null);
  const [aiLoaded, setAiLoaded] = useState(false);
  const [aiLoading, setAiLoading] = useState(false);
  const [messages, setMessages] = useState<AiChatMessage[]>([]);
  const [replyNotes, setReplyNotes] = useState<Record<string, AiReplyNote>>({});
  const [sending, setSending] = useState(false);
  const [savingConfig, setSavingConfig] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<AiTestResult | null>(null);
  const [resolvingId, setResolvingId] = useState<string | null>(null);
  const [speakingId, setSpeakingId] = useState<string | null>(null);
  const [speakPhase, setSpeakPhase] = useState<SpeakPhase | null>(null);

  const online = bridgeMode === "online";
  const modeGenRef = useRef(0);
  const loadingGenRef = useRef<number | null>(null);
  const sendingRef = useRef(false);
  const resolvingRef = useRef<string | null>(null);
  const speakTokenRef = useRef(0);
  const voiceAnnouncerRef = useRef(voiceAnnouncer);
  const aiConfigRef = useRef<AiConfig | null>(null);
  aiConfigRef.current = aiConfig;

  const releaseActivity = useCallback(
    (state: CoreActivityState) => {
      setActivityState((prev) => (prev === state ? "idle" : prev));
    },
    [setActivityState]
  );

  const stopSpeaking = useCallback(() => {
    speakTokenRef.current += 1;
    voicePlayer.setEnabled(voiceAnnouncerRef.current);
    voicePlayer.stop();
    setSpeakingId(null);
    setSpeakPhase(null);
    releaseActivity("voice_speaking");
  }, [releaseActivity]);

  // Switching between demo and live data must never mix the two sources.
  useEffect(() => {
    modeGenRef.current += 1;
    loadingGenRef.current = null;
    sendingRef.current = false;
    resolvingRef.current = null;
    setAiConfig(null);
    setAiLoaded(false);
    setAiLoading(false);
    setMessages([]);
    setReplyNotes({});
    setSending(false);
    setTesting(false);
    setTestResult(null);
    setResolvingId(null);
    speakTokenRef.current += 1;
    voicePlayer.setEnabled(voiceAnnouncerRef.current);
    voicePlayer.stop();
    setSpeakingId(null);
    setSpeakPhase(null);
  }, [bridgeMode]);

  // The announcer switch gates playback instantly: turning it off stops speech.
  useEffect(() => {
    voiceAnnouncerRef.current = voiceAnnouncer;
    voicePlayer.setEnabled(voiceAnnouncer);
    if (!voiceAnnouncer) stopSpeaking();
  }, [stopSpeaking, voiceAnnouncer]);

  useEffect(() => () => voicePlayer.stop(), []);

  /** Route a call to the daemon when online, or to the offline demo engine. */
  const invoke = useCallback(
    async <T,>(
      live: () => Promise<TypedRpcResult<T>>,
      demo: () => T,
      demoDelayMs: number
    ): Promise<T> => {
      const gen = modeGenRef.current;
      if (online) {
        try {
          const { payload, latencyMs } = await live();
          if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
          onLatency(latencyMs);
          return payload;
        } catch (err) {
          if (err instanceof StaleBridgeModeError) throw err;
          if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
          if (err instanceof IpcError && (err.status === 503 || err.status === 0)) {
            onDaemonUnreachable();
          }
          throw err;
        }
      }
      await sleep(demoDelayMs);
      if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
      return demo();
    },
    [online, onDaemonUnreachable, onLatency]
  );

  const fail = useCallback(
    (err: unknown, fallback: string) => {
      if (err instanceof StaleBridgeModeError) return;
      soundEngine.playAlert();
      notify(err instanceof Error && err.message ? err.message : fallback);
    },
    [notify]
  );

  // ── Config & history ──────────────────────────────────────────────────────
  const loadAi = useCallback(async () => {
    const gen = modeGenRef.current;
    if (loadingGenRef.current === gen) return;
    loadingGenRef.current = gen;
    setAiLoading(true);
    try {
      const fetchBoth = () =>
        Promise.all([
          invoke(rpcGetAiConfig, createMockAiConfig, 160),
          invoke(rpcGetAiHistory, createMockAiHistory, 160),
        ]);
      let cfg: AiConfig;
      let history: AiChatMessage[];
      try {
        [cfg, history] = await fetchBoth();
      } catch (firstErr) {
        if (firstErr instanceof StaleBridgeModeError || !online) throw firstErr;
        // Brief single retry handles burst startup contention across local IPC pipes.
        await sleep(220);
        if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
        [cfg, history] = await fetchBoth();
      }
      setAiConfig(cfg);
      setMessages(history);
      setAiLoaded(true);
    } catch (err) {
      if (err instanceof StaleBridgeModeError) return;
      fail(err, "读取 AI 神经中枢配置失败");
      // Mark loaded so the lazy loader does not spin; the page offers a retry.
      setAiLoaded(true);
    } finally {
      if (loadingGenRef.current === gen) {
        loadingGenRef.current = null;
        setAiLoading(false);
      }
    }
  }, [fail, invoke]);

  const persistConfig = useCallback(
    (cfg: AiConfig) => invoke(() => rpcUpdateAiConfig(cfg), () => mockUpdateAiConfig(cfg), 260),
    [invoke]
  );

  const saveAiConfig = useCallback(
    async (cfg: AiConfig) => {
      setSavingConfig(true);
      try {
        const saved = await persistConfig(cfg);
        setAiConfig(saved);
        setTestResult(null);
        soundEngine.playComplete();
        notify("AI 与语音配置已保存");
        return true;
      } catch (err) {
        fail(err, "保存 AI 配置失败");
        return false;
      } finally {
        setSavingConfig(false);
      }
    },
    [fail, notify, persistConfig]
  );

  const testAiConnection = useCallback(
    async (draft?: AiConfig) => {
      setTesting(true);
      setTestResult(null);
      soundEngine.playScan();
      let model = draft?.model ?? aiConfigRef.current?.model ?? "";
      try {
        // The daemon tests the saved config, so persist unsaved edits first.
        if (draft && (!aiConfigRef.current || !sameConfig(draft, aiConfigRef.current))) {
          const saved = await persistConfig(draft);
          setAiConfig(saved);
          model = saved.model;
        }
        const result = await invoke(
          rpcTestAiConnection,
          mockTestAiConnection,
          480 + Math.round(Math.random() * 240)
        );
        setTestResult(result);
        if (result.ok) soundEngine.playComplete();
        else soundEngine.playAlert();
      } catch (err) {
        if (err instanceof StaleBridgeModeError) return;
        soundEngine.playAlert();
        setTestResult({
          ok: false,
          latency_ms: 0,
          model,
          message: err instanceof Error && err.message ? err.message : "连通性测试失败",
        });
      } finally {
        setTesting(false);
      }
    },
    [invoke, persistConfig]
  );

  const clearAiHistory = useCallback(async () => {
    stopSpeaking();
    try {
      await invoke(rpcClearAiHistory, mockClearAiHistory, 160);
      setMessages([]);
      setReplyNotes({});
      soundEngine.playToggle(false);
      notify("会话已清空");
    } catch (err) {
      fail(err, "清空会话失败");
    }
  }, [fail, invoke, notify, stopSpeaking]);

  // ── Voice playback ────────────────────────────────────────────────────────
  const speak = useCallback(
    async (text: string, messageId: string, manual = false) => {
      if (!manual && !voiceAnnouncerRef.current) return;
      voicePlayer.stop();
      const token = ++speakTokenRef.current;
      setSpeakingId(messageId);
      setSpeakPhase("preparing");
      setActivityState("voice_speaking");
      try {
        const result = await invoke(() => rpcVoiceSpeak(text), () => mockVoiceSpeak(text), 220);
        if (token !== speakTokenRef.current || (!manual && !voiceAnnouncerRef.current)) return;
        if (manual) voicePlayer.setEnabled(true);
        setSpeakPhase("playing");
        const route = await voicePlayer.play(result);
        if (route === "none" && token === speakTokenRef.current) {
          notify(`当前环境无法播放语音（${result.note || "未找到可用的播放通道"}）`);
        }
      } catch (err) {
        if (token === speakTokenRef.current) fail(err, "语音播报失败");
      } finally {
        if (token === speakTokenRef.current) {
          voicePlayer.setEnabled(voiceAnnouncerRef.current);
          setSpeakingId(null);
          setSpeakPhase(null);
          releaseActivity("voice_speaking");
        }
      }
    },
    [fail, invoke, notify, releaseActivity, setActivityState]
  );

  // ── Conversation ──────────────────────────────────────────────────────────
  const sendAiMessage = useCallback(
    async (prompt: string, includeSystemContext: boolean) => {
      const text = prompt.trim();
      if (!text || sendingRef.current) return false;
      sendingRef.current = true;
      const gen = modeGenRef.current;
      const now = Date.now();
      const local: AiChatMessage = {
        id: `local-${now.toString(36)}`,
        role: "user",
        content: text,
        timestamp_ms: now,
        tool_traces: [],
        approvals: [],
      };
      setMessages((prev) => [...prev, local]);
      setSending(true);
      setActivityState("ai_thinking");
      bumpImpulse();
      soundEngine.playScan();
      try {
        const res = await invoke(
          () => rpcSendAiMessage(text, includeSystemContext),
          () => mockSendAiMessage(text, includeSystemContext),
          900 + Math.round(Math.random() * 600)
        );
        setMessages((prev) => [...prev, res.message]);
        setReplyNotes((prev) => ({
          ...prev,
          [res.message.id]: { usedFallback: res.used_fallback, note: res.provider_note },
        }));
        soundEngine.playComplete();
        const pending = res.message.approvals.filter((a) => a.status === "pending").length;
        if (pending > 0) notify(`AI 生成了 ${pending} 张审批卡，确认后才会执行`);
        if (voiceAnnouncerRef.current) void speak(res.message.content, res.message.id);
        return true;
      } catch (err) {
        if (err instanceof StaleBridgeModeError) return false;
        const msg = err instanceof Error && err.message ? err.message : "AI 请求失败";
        setMessages((prev) => [
          ...prev,
          {
            id: `err-${Date.now().toString(36)}`,
            role: "system",
            content: `发送失败：${msg}`,
            timestamp_ms: Date.now(),
            tool_traces: [],
            approvals: [],
          },
        ]);
        fail(err, "AI 请求失败");
        return false;
      } finally {
        if (gen === modeGenRef.current) {
          sendingRef.current = false;
          setSending(false);
        }
        releaseActivity("ai_thinking");
      }
    },
    [bumpImpulse, fail, invoke, notify, releaseActivity, setActivityState, speak]
  );

  const resolveAiApproval = useCallback(
    async (approvalId: string, approve: boolean) => {
      if (resolvingRef.current) return;
      resolvingRef.current = approvalId;
      setResolvingId(approvalId);
      if (approve) {
        setActivityState("tuning");
        bumpImpulse();
      }
      soundEngine.playClick();
      try {
        const updated: AiPendingApproval = await invoke(
          () => rpcResolveAiApproval(approvalId, approve),
          () => mockResolveAiApproval(approvalId, approve),
          approve ? 640 : 200
        );
        setMessages((prev) =>
          prev.map((m) =>
            m.approvals.some((a) => a.id === approvalId)
              ? { ...m, approvals: m.approvals.map((a) => (a.id === approvalId ? updated : a)) }
              : m
          )
        );
        if (updated.status === "executed") {
          soundEngine.playComplete();
          notify(updated.result_message ?? "已执行并写入安全账本");
          onSystemChanged();
        } else if (updated.status === "uncertain") {
          soundEngine.playAlert();
          notify(updated.result_message ?? "操作结果未知，请先探测核实后再决定是否重试");
          onSystemChanged();
        } else if (updated.status === "expired") {
          soundEngine.playAlert();
          notify(updated.result_message ?? "该审批已失效，请重新探测并发起");
        } else if (updated.status === "failed") {
          soundEngine.playAlert();
          notify(updated.result_message ?? "执行失败");
        } else if (updated.status === "rejected") {
          notify("已拒绝该操作，未对系统做任何修改");
        }
      } catch (err) {
        fail(err, "审批处理失败");
      } finally {
        resolvingRef.current = null;
        setResolvingId(null);
        releaseActivity("tuning");
      }
    },
    [bumpImpulse, fail, invoke, notify, onSystemChanged, releaseActivity, setActivityState]
  );

  // ── Voice capture (daemon side) ───────────────────────────────────────────
  const voiceStartNative = useCallback(
    () => invoke(rpcVoiceStartCapture, mockVoiceStartCapture, 120),
    [invoke]
  );

  // Keep the originating route for cleanup even after the bridge changes.
  const voiceCancelNative = useCallback(async () => {
    if (online) await voiceCancelCapture();
  }, [online]);

  const voiceStopNative = useCallback(
    () => invoke(rpcVoiceStopAndTranscribe, mockVoiceStopAndTranscribe, 720),
    [invoke]
  );

  const voiceTranscribeWav = useCallback(
    (wavBase64: string) =>
      invoke(
        () => rpcVoiceTranscribeAudio(wavBase64),
        () => mockVoiceTranscribeAudio(wavBase64),
        680
      ),
    [invoke]
  );

  const setListening = useCallback(
    (listening: boolean) => {
      if (listening) {
        stopSpeaking();
        setActivityState("voice_listening");
      } else {
        releaseActivity("voice_listening");
      }
    },
    [releaseActivity, setActivityState, stopSpeaking]
  );

  return {
    aiConfig,
    aiLoaded,
    aiLoading,
    messages,
    replyNotes,
    sending,
    savingConfig,
    testing,
    testResult,
    resolvingId,
    speakingId,
    speakPhase,
    loadAi,
    saveAiConfig,
    testAiConnection,
    clearAiHistory,
    sendAiMessage,
    resolveAiApproval,
    speak,
    stopSpeaking,
    voiceStartNative,
    voiceStopNative,
    voiceCancelNative,
    voiceTranscribeWav,
    setListening,
  };
}
