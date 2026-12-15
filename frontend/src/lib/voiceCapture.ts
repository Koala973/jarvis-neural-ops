// Browser-side voice capture helpers for the AI console.
// - Web Speech API (`SpeechRecognition` / `webkitSpeechRecognition`) for live zh-CN dictation.
// - Web Audio microphone capture → 16 kHz mono PCM16 WAV (Base64) for daemon transcription.
// - Lightweight RMS level meter shared by both paths.

interface SpeechRecognitionAlternativeLike {
  transcript: string;
}

interface SpeechRecognitionResultLike {
  readonly isFinal: boolean;
  readonly length: number;
  [index: number]: SpeechRecognitionAlternativeLike;
}

interface SpeechRecognitionEventLike {
  readonly resultIndex: number;
  readonly results: {
    readonly length: number;
    [index: number]: SpeechRecognitionResultLike;
  };
}

interface SpeechRecognitionLike {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  maxAlternatives: number;
  onresult: ((ev: SpeechRecognitionEventLike) => void) | null;
  onerror: ((ev: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}

type SpeechRecognitionCtor = new () => SpeechRecognitionLike;

const TARGET_SAMPLE_RATE = 16000;
export const MAX_RECORDING_MS = 60_000;

function speechCtor(): SpeechRecognitionCtor | null {
  if (typeof window === "undefined") return null;
  const w = window as unknown as {
    SpeechRecognition?: SpeechRecognitionCtor;
    webkitSpeechRecognition?: SpeechRecognitionCtor;
  };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

function audioCtor(): typeof AudioContext | null {
  if (typeof window === "undefined") return null;
  return (
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext ??
    null
  );
}

export function browserSpeechSupported(): boolean {
  return speechCtor() !== null;
}

export function micCaptureSupported(): boolean {
  return (
    typeof navigator !== "undefined" &&
    !!navigator.mediaDevices?.getUserMedia &&
    audioCtor() !== null
  );
}

const SPEECH_ERRORS: Record<string, string> = {
  "not-allowed": "麦克风权限被拒绝，请在浏览器地址栏允许麦克风访问",
  "service-not-allowed": "浏览器禁止了语音识别服务",
  "no-speech": "没有检测到语音，请靠近麦克风再试一次",
  "audio-capture": "未找到可用的麦克风设备",
  network: "浏览器语音识别需要联网，当前网络不可用",
  aborted: "",
};

export interface BrowserRecognitionHandle {
  stop: () => void;
  abort: () => void;
}

export interface BrowserRecognitionCallbacks {
  onText: (finalText: string, interimText: string) => void;
  onError: (message: string) => void;
  onEnd: (finalText: string) => void;
}

/** Start zh-CN live dictation. Throws when the API is unavailable. */
export function startBrowserRecognition(cb: BrowserRecognitionCallbacks): BrowserRecognitionHandle {
  const Ctor = speechCtor();
  if (!Ctor) throw new Error("当前浏览器不支持实时语音识别，请改用云端 API 或本机离线命令");
  const rec = new Ctor();
  rec.lang = "zh-CN";
  rec.interimResults = true;
  rec.continuous = true;
  rec.maxAlternatives = 1;

  let finalText = "";
  rec.onresult = (ev) => {
    let interim = "";
    for (let i = ev.resultIndex; i < ev.results.length; i += 1) {
      const r = ev.results[i];
      const t = r[0]?.transcript ?? "";
      if (r.isFinal) finalText += t;
      else interim += t;
    }
    cb.onText(finalText, interim);
  };
  rec.onerror = (ev) => {
    const msg = SPEECH_ERRORS[ev.error] ?? `语音识别出错（${ev.error}）`;
    if (msg) cb.onError(msg);
  };
  rec.onend = () => cb.onEnd(finalText);
  rec.start();
  return {
    stop: () => {
      try {
        rec.stop();
      } catch {
        // Ignore stop on an already-ended recognizer
      }
    },
    abort: () => {
      rec.onend = null;
      rec.onresult = null;
      rec.onerror = null;
      try {
        rec.abort();
      } catch {
        // Ignore
      }
    },
  };
}

function rms(buf: Float32Array): number {
  let sum = 0;
  for (let i = 0; i < buf.length; i += 1) sum += buf[i] * buf[i];
  return Math.sqrt(sum / Math.max(1, buf.length));
}

/** Perceptual 0..1 level from raw RMS. */
function levelFromRms(v: number): number {
  return Math.max(0, Math.min(1, Math.sqrt(v) * 2.2));
}

function downsample(input: Float32Array, fromRate: number, toRate: number): Float32Array {
  if (fromRate === toRate) return input;
  const ratio = fromRate / toRate;
  const outLen = Math.floor(input.length / ratio);
  const out = new Float32Array(outLen);
  let pos = 0;
  for (let i = 0; i < outLen; i += 1) {
    const next = Math.min(input.length, Math.round((i + 1) * ratio));
    let sum = 0;
    let n = 0;
    for (let j = pos; j < next; j += 1) {
      sum += input[j];
      n += 1;
    }
    out[i] = n > 0 ? sum / n : 0;
    pos = next;
  }
  return out;
}

function encodeWavBase64(samples: Float32Array, sampleRate: number): string {
  const dataBytes = samples.length * 2;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);
  const writeStr = (offset: number, s: string) => {
    for (let i = 0; i < s.length; i += 1) view.setUint8(offset + i, s.charCodeAt(i));
  };
  writeStr(0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true);
  writeStr(8, "WAVE");
  writeStr(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeStr(36, "data");
  view.setUint32(40, dataBytes, true);
  let offset = 44;
  for (let i = 0; i < samples.length; i += 1) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    view.setInt16(offset, s < 0 ? s * 0x8000 : s * 0x7fff, true);
    offset += 2;
  }
  const bytes = new Uint8Array(buffer);
  let bin = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    bin += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(bin);
}

export interface MicSession {
  /** Stop capture and return a 16 kHz mono WAV, or null when only metering. */
  stop: () => { wavBase64: string; durationMs: number } | null;
  cancel: () => void;
}

/**
 * Open the microphone. With `record = true` PCM is buffered for WAV export;
 * otherwise the session only reports levels (used alongside live dictation).
 */
export async function openMic(record: boolean, onLevel: (level: number) => void): Promise<MicSession> {
  const Ctx = audioCtor();
  if (!Ctx || !navigator.mediaDevices?.getUserMedia) {
    throw new Error("当前环境无法访问麦克风");
  }
  let stream: MediaStream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
  } catch (err) {
    const name = err instanceof DOMException ? err.name : "";
    throw new Error(
      name === "NotAllowedError"
        ? "麦克风权限被拒绝，请在浏览器中允许麦克风访问"
        : name === "NotFoundError"
          ? "未找到可用的麦克风设备"
          : "无法打开麦克风"
    );
  }

  let ctx: AudioContext;
  try {
    ctx = new Ctx({ sampleRate: TARGET_SAMPLE_RATE });
  } catch {
    ctx = new Ctx();
  }
  if (ctx.state === "suspended") await ctx.resume().catch(() => undefined);

  const source = ctx.createMediaStreamSource(stream);
  const proc = ctx.createScriptProcessor(4096, 1, 1);
  const mute = ctx.createGain();
  mute.gain.value = 0;
  const chunks: Float32Array[] = [];
  let total = 0;
  const maxSamples = Math.ceil((MAX_RECORDING_MS / 1000) * ctx.sampleRate);

  proc.onaudioprocess = (ev) => {
    const data = ev.inputBuffer.getChannelData(0);
    onLevel(levelFromRms(rms(data)));
    if (record && total < maxSamples) {
      chunks.push(new Float32Array(data));
      total += data.length;
    }
  };
  source.connect(proc);
  proc.connect(mute);
  mute.connect(ctx.destination);

  let closed = false;
  const teardown = () => {
    if (closed) return;
    closed = true;
    proc.onaudioprocess = null;
    try {
      source.disconnect();
      proc.disconnect();
      mute.disconnect();
    } catch {
      // Ignore
    }
    stream.getTracks().forEach((t) => t.stop());
    void ctx.close().catch(() => undefined);
  };

  return {
    stop: () => {
      const rate = ctx.sampleRate;
      teardown();
      if (!record) return null;
      const merged = new Float32Array(total);
      let offset = 0;
      for (const c of chunks) {
        merged.set(c, offset);
        offset += c.length;
      }
      const pcm = downsample(merged, rate, TARGET_SAMPLE_RATE);
      return {
        wavBase64: encodeWavBase64(pcm, TARGET_SAMPLE_RATE),
        durationMs: Math.round((pcm.length / TARGET_SAMPLE_RATE) * 1000),
      };
    },
    cancel: teardown,
  };
}
