import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUpRight,
  ChevronDown,
  Gamepad2,
  Loader2,
  MemoryStick,
  Mic,
  Monitor,
  Radar,
  Send,
  Sparkles,
  Square,
  Stethoscope,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { AiApprovalCard } from "./AiApprovalCard";
import { AiMarkdown } from "./AiMarkdown";
import { BridgeMode } from "../lib/ipc";
import { CockpitPage } from "../lib/navigation";
import { soundEngine } from "../lib/sound";
import { CoreMicroAction, CorePresenceBubble } from "../lib/useCorePresence";
import { Phase3Ops } from "../lib/usePhase3Ops";
import { useVoiceInput } from "../lib/useVoiceInput";
import {
  GameGuardSnapshot,
  ScenePresetId,
  TunerSnapshot,
} from "../types/protocol";

export interface JarvisCoreDialogProps {
  isMac?: boolean;
  ai: Phase3Ops;
  bridgeMode: BridgeMode;
  voiceAnnouncer: boolean;
  memPct: number;
  tunerState: TunerSnapshot | null;
  gameState: GameGuardSnapshot | null;
  bubble: CorePresenceBubble | null;
  bubbleVisible: boolean;
  replyOpen: boolean;
  focusSignal: number;
  onReplyOpenChange: (open: boolean) => void;
  onDismissBubble: () => void;
  onBubbleHoverChange: (hovered: boolean) => void;
  onRunMicroAction: (action: CoreMicroAction) => void;
  onKeyPulse: () => void;
  onIntentCatch: () => void;
  onQuickAudit: () => void;
  onQuickDeepScan: () => void;
  onQuickPurge: () => void;
  onQuickScene: (preset: ScenePresetId) => void;
  onQuickToggleGuard: () => void;
  onNavigate: (page: CockpitPage) => void;
  onOpenLedger: (entryId: string | null) => void;
  notify: (msg: string) => void;
}

const KEY_PULSE_THROTTLE_MS = 120;
let lastHandledFocusSignal = 0;

export const JarvisCoreDialog: React.FC<JarvisCoreDialogProps> = ({
  isMac = false,
  ai,
  bridgeMode,
  voiceAnnouncer: _voiceAnnouncer,
  memPct,
  tunerState,
  gameState,
  bubble,
  bubbleVisible,
  replyOpen,
  focusSignal,
  onReplyOpenChange,
  onDismissBubble,
  onBubbleHoverChange,
  onRunMicroAction,
  onKeyPulse,
  onIntentCatch,
  onQuickAudit,
  onQuickDeepScan,
  onQuickPurge,
  onQuickScene,
  onQuickToggleGuard,
  onNavigate,
  onOpenLedger,
  notify,
}) => {
  const [draft, setDraft] = useState("");
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const replyScrollRef = useRef<HTMLDivElement | null>(null);
  const lastKeyPulseRef = useRef(0);

  // Latest assistant/system reply and any pending approvals across history
  const latestReply = useMemo(() => {
    for (let i = ai.messages.length - 1; i >= 0; i -= 1) {
      const m = ai.messages[i];
      if (m.role === "assistant" || m.role === "system") return m;
    }
    return null;
  }, [ai.messages]);

  const latestUserPrompt = useMemo(() => {
    for (let i = ai.messages.length - 1; i >= 0; i -= 1) {
      if (ai.messages[i].role === "user") return ai.messages[i];
    }
    return null;
  }, [ai.messages]);

  const pendingApprovals = useMemo(
    () =>
      ai.messages.flatMap((m) =>
        m.approvals.filter((a) => a.status === "pending")
      ),
    [ai.messages]
  );

  // Sync textarea auto-height cleanly up to ~88px
  const syncTextareaHeight = useCallback(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(88, Math.max(24, el.scrollHeight))}px`;
  }, []);

  useEffect(() => {
    syncTextareaHeight();
  }, [draft, syncTextareaHeight]);

  // Focus input when parent triggers Ctrl+J (even across page switches) or single core tap
  useEffect(() => {
    if (focusSignal > lastHandledFocusSignal) {
      lastHandledFocusSignal = focusSignal;
      requestAnimationFrame(() => {
        textareaRef.current?.focus();
      });
    }
  }, [focusSignal]);

  // Auto-scroll inline reply panel to top/bottom when new reply arrives
  useEffect(() => {
    if (!replyOpen || !replyScrollRef.current) return;
    replyScrollRef.current.scrollTop = 0;
  }, [latestReply?.id, replyOpen]);

  // Esc collapses inline reply when open (without breaking global palette/radial Esc)
  useEffect(() => {
    if (!replyOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onReplyOpenChange(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onReplyOpenChange, replyOpen]);

  const submitPrompt = useCallback(
    async (raw: string) => {
      const text = raw.trim();
      if (!text || ai.sending) return;
      setDraft("");
      if (textareaRef.current) {
        textareaRef.current.style.height = "24px";
      }
      onDismissBubble();
      onReplyOpenChange(true);
      onIntentCatch();
      await ai.sendAiMessage(text, true);
    },
    [ai, onDismissBubble, onIntentCatch, onReplyOpenChange]
  );

  const voice = useVoiceInput({
    sttMode: ai.aiConfig?.stt_mode ?? "browser_speech",
    bridgeMode,
    ops: ai,
    onTranscript: (res) => {
      const spoken = res.text.trim();
      if (!spoken) return;
      setDraft((prev) => {
        const next = prev.trim() ? `${prev.trim()} ${spoken}` : spoken;
        return next;
      });
      requestAnimationFrame(() => textareaRef.current?.focus());
    },
    notify,
  });

  const handleVoiceToggle = () => {
    if (voice.phase === "idle") {
      void voice.start();
    } else if (voice.phase === "recording") {
      void voice.stop();
    } else {
      voice.cancel();
    }
  };

  const handleInputChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    setDraft(e.target.value);
    const now = performance.now();
    if (now - lastKeyPulseRef.current >= KEY_PULSE_THROTTLE_MS) {
      lastKeyPulseRef.current = now;
      onKeyPulse();
    }
  };

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void submitPrompt(draft);
    } else if (e.key === "Escape" && replyOpen) {
      e.preventDefault();
      onReplyOpenChange(false);
    }
  };

  const isSpeakingLatest =
    latestReply !== null && ai.speakingId === latestReply.id;

  const replyNote = latestReply ? ai.replyNotes[latestReply.id] : undefined;
  const displayApprovals =
    latestReply && latestReply.approvals.length > 0
      ? latestReply.approvals
      : pendingApprovals;

  const gameLive = Boolean(gameState?.active_session);
  const guardEnabled = Boolean(gameState?.guard_enabled);
  const focusActive = tunerState?.active_scene === "focus";

  return (
    <div className="jv-core-dialog" aria-label="JARVIS 中央直连对话舱">
      {/* 1. Living Core Micro-Bubble (auto-fades after 9s, pauses on hover) */}
      {bubble && bubbleVisible && (
        <div
          key={bubble.id}
          className={`jv-live-bubble mode-${bubble.mode.toLowerCase()}`}
          role="status"
          aria-live="polite"
          onMouseEnter={() => onBubbleHoverChange(true)}
          onMouseLeave={() => onBubbleHoverChange(false)}
        >
          <div className="jv-live-bubble-head">
            <span className="jv-live-bubble-tag">
              <span className="jv-chip-dot" />
              {bubble.tag}
            </span>
            <button
              type="button"
              className="jv-live-bubble-close"
              aria-label="关闭提示气泡"
              onClick={onDismissBubble}
            >
              <X size={12} />
            </button>
          </div>
          <div className="jv-live-bubble-body">
            <p className="jv-live-bubble-text">{bubble.text}</p>
            {bubble.action && (
              <button
                type="button"
                className="jv-live-bubble-act"
                onClick={() => {
                  soundEngine.playClick();
                  onRunMicroAction(bubble.action!);
                }}
              >
                {bubble.action.label}
              </button>
            )}
          </div>
        </div>
      )}

      {/* 2. On-Demand Inline Reply & Compact Approval Panel */}
      {replyOpen && (
        <section
          className="jv-core-reply"
          aria-label="JARVIS 内联回复面板"
        >
          <div className="jv-core-reply-head">
            <div className="jv-core-reply-meta">
              <span className="jv-chip-dot" />
              <span className="jv-core-reply-kicker">
                {ai.sending
                  ? "NEURAL CORTEX // REASONING"
                  : pendingApprovals.length > 0
                    ? `PENDING APPROVAL · ${pendingApprovals.length}`
                    : "JARVIS // INLINE REPLY"}
              </span>
              {replyNote?.note && (
                <span className="jv-core-reply-note" title={replyNote.note}>
                  {replyNote.note}
                </span>
              )}
            </div>
            <div className="jv-core-reply-actions">
              {latestReply && latestReply.role === "assistant" && (
                <button
                  type="button"
                  className={`jv-core-mini-btn ${isSpeakingLatest ? "active" : ""}`}
                  title={isSpeakingLatest ? "停止朗读" : "朗读本条回复"}
                  onClick={() => {
                    if (isSpeakingLatest) {
                      ai.stopSpeaking();
                    } else {
                      void ai.speak(latestReply.content, latestReply.id, true);
                    }
                  }}
                >
                  {isSpeakingLatest ? <VolumeX size={12} /> : <Volume2 size={12} />}
                </button>
              )}
              <button
                type="button"
                className="jv-core-mini-btn"
                title="前往 02 AI 神经中枢查看完整会话"
                onClick={() => onNavigate("ai")}
              >
                <ArrowUpRight size={12} />
                <span>中枢</span>
              </button>
              <button
                type="button"
                className="jv-core-mini-btn"
                title="收起回复面板 (Esc)"
                aria-label="收起回复面板"
                onClick={() => onReplyOpenChange(false)}
              >
                <ChevronDown size={13} />
              </button>
            </div>
          </div>

          <div ref={replyScrollRef} className="jv-core-reply-body">
            {ai.sending ? (
              <div className="jv-core-reply-thinking">
                <Loader2 size={14} className="jv-spin" />
                <span>
                  {latestUserPrompt
                    ? `正在推演「${latestUserPrompt.content.slice(0, 26)}${
                        latestUserPrompt.content.length > 26 ? "…" : ""
                      }」并采集实机遥测上下文…`
                    : "正在推演并采集实机遥测上下文…"}
                </span>
              </div>
            ) : latestReply ? (
              <>
                <AiMarkdown text={latestReply.content} />
                {displayApprovals.length > 0 && (
                  <div className="jv-core-reply-approvals">
                    {displayApprovals.map((ap) => (
                      <AiApprovalCard
                        key={ap.id}
                        approval={ap}
                        busy={ai.resolvingId === ap.id}
                        locked={ai.sending || (ai.resolvingId !== null && ai.resolvingId !== ap.id)}
                        onResolve={(id, ok) => void ai.resolveAiApproval(id, ok)}
                        onOpenLedger={(entryId) => onOpenLedger(entryId)}
                      />
                    ))}
                  </div>
                )}
              </>
            ) : (
              <div className="jv-core-reply-empty">
                在下方直接向 Jarvis 提问，或点击快捷战术意图芯片发起实机诊断。
              </div>
            )}
          </div>
        </section>
      )}

      {/* 3. Darkroom Chamfered Composer */}
      <div
        className={`jv-core-composer ${
          voice.phase === "recording" ? "is-recording" : ""
        }`}
      >
        <button
          type="button"
          className={`jv-composer-voice ${
            voice.phase === "recording"
              ? "recording"
              : voice.phase === "transcribing" || voice.phase === "starting"
                ? "busy"
                : ""
          }`}
          title={
            voice.phase === "recording"
              ? "点击结束录音并转写"
              : voice.phase === "transcribing"
                ? "正在转写语音…"
                : "语音输入"
          }
          aria-label={voice.phase === "recording" ? "停止录音" : "语音输入"}
          disabled={ai.sending}
          onClick={handleVoiceToggle}
        >
          {voice.phase === "recording" ? (
            <Square size={12} fill="currentColor" />
          ) : voice.phase === "transcribing" || voice.phase === "starting" ? (
            <Loader2 size={14} className="jv-spin" />
          ) : (
            <Mic size={14} />
          )}
        </button>

        <div className="jv-composer-input-wrap">
          {voice.phase === "recording" ? (
            <div className="jv-composer-voice-live">
              <span className="jv-voice-pulse-dot" />
              <span className="jv-mono" style={{ fontSize: "11px" }}>
                {(voice.elapsedMs / 1000).toFixed(1)}s
              </span>
              <span className="jv-composer-interim">
                {voice.interim || "正在聆听，说完后点击左侧停止按钮…"}
              </span>
              <button
                type="button"
                className="jv-core-mini-btn"
                onClick={voice.cancel}
                title="取消本次录音"
              >
                取消
              </button>
            </div>
          ) : (
            <textarea
              ref={textareaRef}
              rows={1}
              className="jv-composer-textarea"
              value={draft}
              onChange={handleInputChange}
              onKeyDown={handleInputKeyDown}
              placeholder={`直接向 Jarvis 下达诊断、清理或调优指令…  (Enter 发送 · ${isMac ? "⌘J" : "Ctrl+J"} 聚焦)`}
              disabled={ai.sending}
              aria-label="向 Jarvis 发送指令"
            />
          )}
        </div>

        <div className="jv-composer-actions">
          {!replyOpen && (latestReply || pendingApprovals.length > 0) && (
            <button
              type="button"
              className={`jv-composer-icon-btn ${
                pendingApprovals.length > 0 ? "has-pending" : ""
              }`}
              title={
                pendingApprovals.length > 0
                  ? `展开 ${pendingApprovals.length} 张待确认审批卡`
                  : "展开最近一次回复"
              }
              onClick={() => {
                soundEngine.playClick();
                onReplyOpenChange(true);
              }}
            >
              <Sparkles size={13} />
              {pendingApprovals.length > 0 && (
                <span className="jv-composer-badge">{pendingApprovals.length}</span>
              )}
            </button>
          )}
          <button
            type="button"
            className="jv-composer-icon-btn"
            title="进入 02 AI 神经中枢（完整工作台）"
            aria-label="进入 02 AI 神经中枢"
            onClick={() => onNavigate("ai")}
          >
            <ArrowUpRight size={14} />
          </button>
          <button
            type="button"
            className="jv-composer-send"
            disabled={ai.sending || !draft.trim()}
            title="发送指令 (Enter)"
            aria-label="发送指令"
            onClick={() => void submitPrompt(draft)}
          >
            {ai.sending ? (
              <Loader2 size={13} className="jv-spin" />
            ) : (
              <Send size={13} />
            )}
          </button>
        </div>
      </div>

      {/* 4. Dynamic Tactical Intent Chips */}
      <div className="jv-intent-chips" role="toolbar" aria-label="战术意图快捷指令">
        <button
          type="button"
          className="jv-intent-chip"
          onClick={onQuickAudit}
        >
          <Stethoscope size={12} />
          <span>六维体检</span>
        </button>
        <button
          type="button"
          className="jv-intent-chip"
          onClick={onQuickDeepScan}
        >
          <Radar size={12} />
          <span>深度扫描</span>
        </button>
        <button
          type="button"
          className={`jv-intent-chip ${memPct >= 78 ? "hot" : ""}`}
          onClick={onQuickPurge}
        >
          <MemoryStick size={12} />
          <span>释放内存</span>
        </button>
        <button type="button" className="jv-intent-chip" onClick={() => onNavigate("ai")}>
          <Monitor size={12} />
          <span>实景代办</span>
        </button>
        {gameLive || guardEnabled ? (
          <button
            type="button"
            className={`jv-intent-chip ${gameLive ? "active" : ""}`}
            onClick={() => onNavigate("game")}
          >
            <Gamepad2 size={12} />
            <span>{gameLive ? "游戏护航中" : "游戏守护已武装"}</span>
          </button>
        ) : !focusActive ? (
          <button
            type="button"
            className="jv-intent-chip"
            onClick={() => onQuickScene("focus")}
          >
            <Sparkles size={12} />
            <span>专注模式</span>
          </button>
        ) : (
          <button
            type="button"
            className="jv-intent-chip"
            onClick={onQuickToggleGuard}
          >
            <Gamepad2 size={12} />
            <span>开启游戏守护</span>
          </button>
        )}
      </div>
    </div>
  );
};
