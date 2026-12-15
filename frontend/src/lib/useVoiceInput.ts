import { useCallback, useEffect, useRef, useState } from "react";
import {
  browserSpeechSupported,
  BrowserRecognitionHandle,
  MAX_RECORDING_MS,
  micCaptureSupported,
  MicSession,
  openMic,
  startBrowserRecognition,
} from "./voiceCapture";
import { isStaleModeError, Phase3Ops } from "./usePhase3Ops";
import { soundEngine } from "./sound";
import { VoiceSttMode, VoiceTranscribeResult } from "../types/protocol";

export type VoiceInputEngine = "browser_speech" | "web_audio" | "native_capture";
export type VoiceInputPhase = "idle" | "starting" | "recording" | "transcribing";

export const VOICE_LEVEL_BARS = 28;

interface VoiceInputOptions {
  sttMode: VoiceSttMode;
  bridgeMode: string;
  ops: Pick<
    Phase3Ops,
    "voiceCancelNative" | "voiceStartNative" | "voiceStopNative" | "voiceTranscribeWav" | "setListening"
  >;
  onTranscript: (result: VoiceTranscribeResult) => void;
  notify: (msg: string) => void;
}

export interface VoiceInputState {
  phase: VoiceInputPhase;
  engine: VoiceInputEngine | null;
  elapsedMs: number;
  levels: number[];
  interim: string;
  start: () => Promise<void>;
  stop: () => Promise<void>;
  cancel: () => void;
}

// The daemon has one recording slot, with no capture ID. A late discard must
// finish before another console instance can open a new native session.
let nativeCaptureBusy = false;

const flatLevels = () => Array.from({ length: VOICE_LEVEL_BARS }, () => 0);

/**
 * Dual-mode voice input for the AI console:
 * - `browser_speech`: Web Speech API live dictation (zh-CN, interim results).
 * - `cloud_api` / `local_command`: browser mic → 16 kHz WAV → daemon transcription,
 *   falling back to the daemon's native capture when the browser mic is unavailable.
 */
export function useVoiceInput({
  sttMode,
  bridgeMode,
  ops,
  onTranscript,
  notify,
}: VoiceInputOptions): VoiceInputState {
  const [phase, setPhase] = useState<VoiceInputPhase>("idle");
  const [engine, setEngine] = useState<VoiceInputEngine | null>(null);
  const [elapsedMs, setElapsedMs] = useState(0);
  const [levels, setLevels] = useState<number[]>(flatLevels);
  const [interim, setInterim] = useState("");

  const generation = useRef(0);
  const discardRef = useRef<(() => Promise<void>) | null>(null);
  const phaseRef = useRef<VoiceInputPhase>("idle");
  const engineRef = useRef<VoiceInputEngine | null>(null);
  const micRef = useRef<MicSession | null>(null);
  const recRef = useRef<BrowserRecognitionHandle | null>(null);
  const finalTextRef = useRef("");
  const recEndedRef = useRef(false);
  const errorShownRef = useRef(false);
  const levelRef = useRef(0);
  const realLevelRef = useRef(false);
  const startedAtRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const endWaiterRef = useRef<((text: string) => void) | null>(null);
  const opsRef = useRef(ops);
  opsRef.current = ops;
  const onTranscriptRef = useRef(onTranscript);
  onTranscriptRef.current = onTranscript;
  const notifyRef = useRef(notify);
  notifyRef.current = notify;
  const stopRef = useRef<() => Promise<void>>(async () => undefined);

  const setPhaseBoth = (p: VoiceInputPhase) => {
    phaseRef.current = p;
    setPhase(p);
  };

  const clearTimer = () => {
    if (timerRef.current !== null) {
      window.clearInterval(timerRef.current);
      timerRef.current = null;
    }
  };

  const releaseDevices = () => {
    micRef.current?.cancel();
    micRef.current = null;
    recRef.current?.abort();
    recRef.current = null;
  };

  const reset = useCallback(() => {
    clearTimer();
    releaseDevices();
    endWaiterRef.current?.("");
    endWaiterRef.current = null;
    discardRef.current = null;
    engineRef.current = null;
    setEngine(null);
    setElapsedMs(0);
    setLevels(flatLevels());
    setInterim("");
    levelRef.current = 0;
    realLevelRef.current = false;
    setPhaseBoth("idle");
    opsRef.current.setListening(false);
  }, []);

  const startTicker = () => {
    startedAtRef.current = performance.now();
    clearTimer();
    timerRef.current = window.setInterval(() => {
      const elapsed = performance.now() - startedAtRef.current;
      setElapsedMs(elapsed);
      // Real mic levels decay between audio callbacks; native capture gets a soft synthetic trace.
      const base = realLevelRef.current
        ? levelRef.current
        : 0.18 + Math.abs(Math.sin(elapsed / 210)) * 0.32 + Math.random() * 0.22;
      const next = Math.max(0.03, Math.min(1, base * (0.82 + Math.random() * 0.36)));
      if (realLevelRef.current) levelRef.current *= 0.86;
      setLevels((prev) => [...prev.slice(1), next]);
      if (elapsed >= MAX_RECORDING_MS) void stopRef.current();
    }, 90);
  };

  const onLevel = (lvl: number) => {
    realLevelRef.current = true;
    levelRef.current = Math.max(levelRef.current, lvl);
  };

  const deliver = (result: VoiceTranscribeResult) => {
    const text = result.text.trim();
    if (!text) {
      if (!errorShownRef.current) notifyRef.current("没有识别到语音内容，请再说一次");
      return;
    }
    soundEngine.playComplete();
    onTranscriptRef.current({ ...result, text });
  };

  const start = useCallback(async () => {
    if (phaseRef.current !== "idle") return;
    const turn = ++generation.current;
    setPhaseBoth("starting");
    finalTextRef.current = "";
    recEndedRef.current = false;
    errorShownRef.current = false;
    setInterim("");
    opsRef.current.setListening(true);
    soundEngine.playToggle(true);

    let chosen: VoiceInputEngine | null = null;
    try {
      if (sttMode === "browser_speech") {
        if (browserSpeechSupported()) {
          recRef.current = startBrowserRecognition({
            onText: (finalText, interimText) => {
              if (turn !== generation.current) return;
              finalTextRef.current = finalText;
              setInterim(finalText + interimText);
            },
            onError: (msg) => {
              if (turn !== generation.current) return;
              errorShownRef.current = true;
              notifyRef.current(msg);
            },
            onEnd: (finalText) => {
              if (turn !== generation.current) return;
              recEndedRef.current = true;
              finalTextRef.current = finalText || finalTextRef.current;
              const waiter = endWaiterRef.current;
              endWaiterRef.current = null;
              if (waiter) waiter(finalTextRef.current);
              else if (phaseRef.current === "recording") void stopRef.current();
            },
          });
          chosen = "browser_speech";
          // Level meter only; dictation keeps working when the meter cannot open.
          if (micCaptureSupported()) {
            openMic(false, onLevel)
              .then((m) => {
                if (
                  turn === generation.current &&
                  engineRef.current === "browser_speech" &&
                  phaseRef.current !== "idle"
                )
                  micRef.current = m;
                else m.cancel();
              })
              .catch(() => undefined);
          }
        } else {
          notifyRef.current("当前浏览器不支持实时识别，已改用录音转写");
        }
      }

      if (!chosen && micCaptureSupported()) {
        try {
          const mic = await openMic(true, onLevel);
          if (turn !== generation.current) return mic.cancel();
          micRef.current = mic;
          chosen = "web_audio";
        } catch (err) {
          if (turn !== generation.current) return;
          notifyRef.current(
            `${err instanceof Error ? err.message : "无法打开麦克风"}，已切换至守护进程原生录音`
          );
        }
      }

      if (!chosen) {
        if (nativeCaptureBusy) throw new Error("上一段录音仍在清理，请稍后再试");
        nativeCaptureBusy = true;
        const capture = opsRef.current;
        const discard = () =>
          capture
            .voiceCancelNative()
            .catch(() => {
              notifyRef.current("未能确认原生录音已取消，请检查守护进程");
            })
            .finally(() => {
              nativeCaptureBusy = false;
            });
        try {
          await capture.voiceStartNative();
        } catch (err) {
          if (isStaleModeError(err) || turn !== generation.current) await discard();
          else nativeCaptureBusy = false;
          throw err;
        }
        if (turn !== generation.current) return discard();
        discardRef.current = discard;
        chosen = "native_capture";
      }
    } catch (err) {
      if (turn !== generation.current) return;
      if (!isStaleModeError(err)) {
        soundEngine.playAlert();
        notifyRef.current(err instanceof Error && err.message ? err.message : "无法开始录音");
      }
      reset();
      return;
    }

    engineRef.current = chosen;
    setEngine(chosen);
    setPhaseBoth("recording");
    startTicker();
  }, [reset, sttMode]);

  const cancel = useCallback(() => {
    if (phaseRef.current === "idle") return;
    generation.current += 1;
    if (phaseRef.current === "recording") void discardRef.current?.();
    reset();
  }, [reset]);

  const stop = useCallback(async () => {
    if (phaseRef.current === "starting") return cancel();
    const turn = generation.current;
    const publish = (result: VoiceTranscribeResult) => {
      if (turn === generation.current) deliver(result);
    };
    if (phaseRef.current !== "recording") return;
    const used = engineRef.current;
    const elapsed = Math.round(performance.now() - startedAtRef.current);
    clearTimer();
    setPhaseBoth("transcribing");
    soundEngine.playToggle(false);
    try {
      if (used === "browser_speech") {
        const rec = recRef.current;
        const text = await new Promise<string>((resolve) => {
          endWaiterRef.current = resolve;
          const guard = window.setTimeout(() => {
            if (endWaiterRef.current === resolve) {
              endWaiterRef.current = null;
              resolve(finalTextRef.current);
            }
          }, 2500);
          rec?.stop();
          if (!rec || recEndedRef.current) {
            window.clearTimeout(guard);
            resolve(finalTextRef.current);
          }
        });
        publish({
          text,
          raw_text: text,
          mode_used: "browser_speech",
          duration_ms: elapsed,
          hotwords_applied: 0,
        });
      } else if (used === "web_audio") {
        const out = micRef.current?.stop() ?? null;
        micRef.current = null;
        if (!out) throw new Error("录音数据为空");
        if (out.durationMs < 300) throw new Error("录音过短（不足 0.3 秒），请说完整一句话");
        publish(await opsRef.current.voiceTranscribeWav(out.wavBase64));
      } else if (used === "native_capture") {
        try {
          publish(await opsRef.current.voiceStopNative());
        } finally {
          nativeCaptureBusy = false;
        }
      }
    } catch (err) {
      if (turn !== generation.current) return;
      if (!isStaleModeError(err)) {
        soundEngine.playAlert();
        notifyRef.current(err instanceof Error && err.message ? err.message : "语音转写失败");
      }
    } finally {
      if (turn === generation.current) reset();
    }
  }, [reset, cancel]);
  stopRef.current = stop;

  // Abort any capture when the console unmounts or the STT mode changes.
  useEffect(() => cancel, [cancel, sttMode, bridgeMode]);

  return { phase, engine, elapsedMs, levels, interim, start, stop, cancel };
}
