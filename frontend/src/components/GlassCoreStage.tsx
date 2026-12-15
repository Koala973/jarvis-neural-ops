import React, { useCallback, useEffect, useRef } from "react";
import { CoreActivityState, ThemeGrade } from "../types/protocol";

export interface CoreTapEvent {
  x: number;
  y: number;
  ts: number;
}

export interface CoreEffectSignal {
  seq: number;
  payload: Record<string, unknown>;
}

export interface GlassCoreStageProps {
  enabled: boolean;
  grade: ThemeGrade;
  activityState: CoreActivityState;
  alertActive?: boolean;
  recentReplyActive?: boolean;
  alive: boolean;
  loadRatio: number;
  loadSource: "live" | "demo";
  impulseTick: number;
  scanTick: number;
  reducedMotion: boolean;
  safeCorridor?: [number, number, number, number] | null;
  cameraLift?: boolean;
  effectSignal?: CoreEffectSignal | null;
  onEnableCore?: () => void;
  onCoreTap?: (tap: CoreTapEvent) => void;
}

const ALERT_IMPULSE_COOLDOWN_MS = 30_000;

/**
 * Unidirectional priority mapping from real business state -> glass-core state:
 * 1. voice_listening -> listening (HALO)
 * 2. ai_thinking     -> thinking  (CROWN)
 * 3. voice_speaking / recentReplyActive -> speaking (INFINITY)
 * 4. scanning / auditing / cleaning / tuning -> tool (CROWN)
 * 5. gaming          -> halo      (HALO)
 * 6. alert / default -> idle      (MÖBIUS; alert overlays red rim pulse + 30s-cooldown impulse)
 */
export function resolveCoreVisualState(
  activityState: CoreActivityState,
  recentReplyActive = false
): string {
  if (activityState === "voice_listening") return "listening";
  if (activityState === "ai_thinking") return "thinking";
  if (activityState === "voice_speaking" || recentReplyActive) return "speaking";
  if (
    activityState === "scanning" ||
    activityState === "auditing" ||
    activityState === "cleaning" ||
    activityState === "tuning"
  ) {
    return "tool";
  }
  if (activityState === "gaming") return "halo";
  return "idle";
}

export const GlassCoreStage: React.FC<GlassCoreStageProps> = ({
  enabled,
  grade,
  activityState,
  alertActive = false,
  recentReplyActive = false,
  alive,
  loadRatio,
  loadSource,
  impulseTick,
  scanTick,
  reducedMotion,
  safeCorridor = null,
  cameraLift = false,
  effectSignal = null,
  onEnableCore,
  onCoreTap,
}) => {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const readyRef = useRef(false);
  const lastImpulseRef = useRef(impulseTick);
  const lastScanRef = useRef(scanTick);
  const lastEffectSeqRef = useRef(0);
  const lastAlertImpulseAtRef = useRef(0);
  const prevAlertRef = useRef(false);

  const postToCore = useCallback((payload: Record<string, unknown>) => {
    const win = iframeRef.current?.contentWindow;
    if (!win) return;
    try {
      win.postMessage({ type: "jarvis-core", ...payload }, "*");
    } catch {
      // Ignore postMessage before iframe document attaches
    }
  }, []);

  const resolvedState = resolveCoreVisualState(activityState, recentReplyActive);
  const isAlert = alertActive || activityState === "alert";

  const syncFullState = useCallback(() => {
    if (!readyRef.current) return;
    const payload: Record<string, unknown> = {
      grade,
      state: resolvedState,
      alive,
      alert: isAlert,
      paused: typeof document !== "undefined" ? document.hidden : false,
      reducedMotion,
      autoFit: Boolean(safeCorridor),
      reading: cameraLift,
      hud: !cameraLift,
      ctx: {
        used: Math.max(0, Math.min(1, loadRatio)),
        src: loadSource,
      },
    };
    if (safeCorridor) {
      payload.safe = safeCorridor;
    } else {
      payload.oy = cameraLift ? -84 : -46;
    }
    postToCore(payload);
  }, [
    alive,
    cameraLift,
    grade,
    isAlert,
    loadRatio,
    loadSource,
    postToCore,
    reducedMotion,
    resolvedState,
    safeCorridor,
  ]);

  // Reset ready flag whenever iframe unmounts (effects.glass_core === false)
  useEffect(() => {
    if (!enabled) {
      readyRef.current = false;
    }
  }, [enabled]);

  // Push live state updates whenever props change
  useEffect(() => {
    if (!enabled) return;
    syncFullState();
  }, [enabled, syncFullState]);

  // High-load alert red-rim impulse with strict 30s cooldown lock
  useEffect(() => {
    if (!enabled || !readyRef.current) {
      prevAlertRef.current = isAlert;
      return;
    }
    const risingEdge = isAlert && !prevAlertRef.current;
    prevAlertRef.current = isAlert;
    if (risingEdge) {
      const now = Date.now();
      if (now - lastAlertImpulseAtRef.current >= ALERT_IMPULSE_COOLDOWN_MS) {
        lastAlertImpulseAtRef.current = now;
        postToCore({ alert: true, impulse: true });
      }
    }
  }, [enabled, isAlert, postToCore]);

  // Fire impulse wave on user action / telemetry trigger
  useEffect(() => {
    if (!enabled || !readyRef.current) return;
    if (impulseTick !== lastImpulseRef.current) {
      lastImpulseRef.current = impulseTick;
      postToCore({ impulse: true });
    }
  }, [enabled, impulseTick, postToCore]);

  // Fire section scan on cleaner scan / diagnostic trigger
  useEffect(() => {
    if (!enabled || !readyRef.current) return;
    if (scanTick !== lastScanRef.current) {
      lastScanRef.current = scanTick;
      postToCore({ scan: true });
    }
  }, [enabled, scanTick, postToCore]);

  // Fire one-shot visual effects (keyPulse, intentCatch, exhale, invert, explode)
  useEffect(() => {
    if (!enabled || !readyRef.current || !effectSignal) return;
    if (effectSignal.seq !== lastEffectSeqRef.current) {
      lastEffectSeqRef.current = effectSignal.seq;
      postToCore(effectSignal.payload);
    }
  }, [effectSignal, enabled, postToCore]);

  // Auto-pause WebGL2 loop when tab/window is hidden
  useEffect(() => {
    if (!enabled) return;
    const onVis = () => {
      postToCore({ paused: document.hidden });
    };
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
  }, [enabled, postToCore]);

  // Listen for tap events from inside the embedded 3D glass core
  useEffect(() => {
    if (!enabled || !onCoreTap) return;
    const onMsg = (ev: MessageEvent) => {
      const data = ev.data;
      if (
        data &&
        typeof data === "object" &&
        data.type === "jarvis-core-out" &&
        data.event === "core-tap"
      ) {
        onCoreTap({
          x: typeof data.x === "number" ? data.x : 0,
          y: typeof data.y === "number" ? data.y : 0,
          ts: typeof data.ts === "number" ? data.ts : Date.now(),
        });
      }
    };
    window.addEventListener("message", onMsg);
    return () => window.removeEventListener("message", onMsg);
  }, [enabled, onCoreTap]);

  // Hard requirement: completely unmount iframe when glass_core === false -> 0 GPU usage
  if (!enabled) {
    const loadPct = Math.round(Math.max(0, Math.min(1, loadRatio)) * 100);
    return (
      <div
        className={`jv-static-reticle ${isAlert ? "is-alert" : ""}`}
        role="region"
        aria-label="静态光学标尺"
        data-activity={activityState}
        onClick={(e) => {
          if ((e.target as HTMLElement).closest("button")) return;
          onCoreTap?.({
            x: Math.round(e.clientX),
            y: Math.round(e.clientY),
            ts: Date.now(),
          });
        }}
      >
        <svg
          className="jv-reticle-svg"
          viewBox="0 0 360 360"
          aria-hidden="true"
        >
          <circle
            cx="180"
            cy="180"
            r="142"
            fill="none"
            stroke="var(--jv-line)"
            strokeWidth="1"
            strokeDasharray="4 6"
          />
          <circle
            cx="180"
            cy="180"
            r="108"
            fill="none"
            stroke={isAlert ? "var(--jv-red)" : "var(--jv-line-strong)"}
            strokeWidth="1"
          />
          <circle
            cx="180"
            cy="180"
            r="68"
            fill="none"
            stroke="var(--jv-line)"
            strokeWidth="1"
          />
          <path
            d="M180 20 V64 M180 296 V340 M20 180 H64 M296 180 H340"
            stroke="var(--jv-line-strong)"
            strokeWidth="1"
          />
          <path
            d="M168 180 H192 M180 168 V192"
            stroke="var(--jv-red)"
            strokeWidth="1.5"
          />
          <polygon points="180,32 184,40 176,40" fill="var(--jv-red)" />
          <polygon points="180,328 184,320 176,320" fill="var(--jv-line-strong)" />
        </svg>

        <div className="jv-reticle-meta">
          <div className="jv-mono-chip">
            <span className="jv-chip-dot" />
            <span>OPTICAL RETICLE // 0 GPU MODE</span>
          </div>
          <div className="jv-reticle-readout">
            <span>综合负载</span>
            <strong>{loadPct}%</strong>
          </div>
          <p className="jv-reticle-hint">
            3D WebGL2 莫比乌斯玻璃核心已卸载，WebGL 上下文完全释放。
          </p>
          {onEnableCore && (
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              onClick={onEnableCore}
            >
              重新挂载 3D 玻璃核心
            </button>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="jv-core-stage">
      <iframe
        ref={iframeRef}
        src="/glass-core.html?embed&interactive"
        title="JARVIS 3D 莫比乌斯玻璃核心"
        className="jv-core-iframe"
        allow="autoplay"
        onLoad={() => {
          readyRef.current = true;
          syncFullState();
        }}
      />
    </div>
  );
};
