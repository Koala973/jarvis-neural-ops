// Browser-side playback for `VoiceSpeakResult`.
// - `audio_base64` (cloud TTS) → Blob URL + <audio>, released on stop/end.
// - `browser_speech` → window.speechSynthesis, sentence by sentence, Chinese voice preferred.
// - `spoken_locally` → the daemon already spoke through Windows SAPI; nothing to play.
// Playback is gated by `effects.voice_announcer`: disabling it stops immediately.

import { VoiceSpeakResult } from "../types/protocol";

export type VoicePlaybackRoute = "audio" | "speech_synthesis" | "daemon_local" | "none";

function base64ToBlob(b64: string, mime: string): Blob {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return new Blob([bytes], { type: mime });
}

function splitSentences(text: string): string[] {
  return text
    .split(/(?<=[。！？!?；;\n])/)
    .map((x) => x.trim())
    .filter((x) => x.length > 0);
}

function pickChineseVoice(): SpeechSynthesisVoice | null {
  if (typeof window === "undefined" || !("speechSynthesis" in window)) return null;
  const voices = window.speechSynthesis.getVoices();
  const zh = voices.filter((v) => /^zh(-|_)?(CN|Hans)?/i.test(v.lang) || /chinese|中文|普通话/i.test(v.name));
  return (
    zh.find((v) => /CN/i.test(v.lang) && /natural|neural|xiaoxiao|yunxi/i.test(v.name)) ??
    zh.find((v) => /CN/i.test(v.lang)) ??
    zh[0] ??
    null
  );
}

class VoicePlayer {
  private enabled = false;
  private token = 0;
  private audio: HTMLAudioElement | null = null;
  private blobUrl: string | null = null;
  private settle: (() => void) | null = null;

  public setEnabled(next: boolean): void {
    this.enabled = next;
    if (!next) this.stop();
  }

  public isEnabled(): boolean {
    return this.enabled;
  }

  public static speechSynthesisAvailable(): boolean {
    return typeof window !== "undefined" && "speechSynthesis" in window;
  }

  /** Decide how a result would be played without starting playback. */
  public routeFor(result: VoiceSpeakResult): VoicePlaybackRoute {
    if (result.audio_base64) return "audio";
    if (result.spoken_locally) return "daemon_local";
    if (VoicePlayer.speechSynthesisAvailable()) return "speech_synthesis";
    return "none";
  }

  /**
   * Play a speak result. Resolves when playback ends, is stopped, or the
   * announcer gets disabled. Never rejects; playback errors resolve as finished.
   */
  public play(result: VoiceSpeakResult): Promise<VoicePlaybackRoute> {
    this.stop();
    if (!this.enabled) return Promise.resolve("none");
    const route = this.routeFor(result);
    const token = ++this.token;

    return new Promise<VoicePlaybackRoute>((resolve) => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        if (this.token === token) {
          this.releaseAudio();
          this.settle = null;
        }
        resolve(route);
      };
      this.settle = finish;

      if (route === "audio" && result.audio_base64) {
        try {
          const blob = base64ToBlob(result.audio_base64, result.audio_mime || "audio/mpeg");
          this.blobUrl = URL.createObjectURL(blob);
          const el = new Audio(this.blobUrl);
          el.preload = "auto";
          el.onended = finish;
          el.onerror = finish;
          this.audio = el;
          void el.play().catch(finish);
        } catch {
          finish();
        }
        return;
      }

      if (route === "speech_synthesis") {
        const synth = window.speechSynthesis;
        const sentences =
          result.sentences.length > 0 ? result.sentences : splitSentences(result.polished_text);
        if (sentences.length === 0) {
          finish();
          return;
        }
        const voice = pickChineseVoice();
        synth.cancel();
        let idx = 0;
        const speakNext = () => {
          if (this.token !== token || !this.enabled) {
            finish();
            return;
          }
          if (idx >= sentences.length) {
            finish();
            return;
          }
          const u = new SpeechSynthesisUtterance(sentences[idx]);
          idx += 1;
          u.lang = voice?.lang ?? "zh-CN";
          if (voice) u.voice = voice;
          u.rate = 1.04;
          u.pitch = 1;
          u.onend = speakNext;
          u.onerror = finish;
          synth.speak(u);
        };
        speakNext();
        return;
      }

      // daemon_local / none: nothing to play in the browser.
      finish();
    });
  }

  public stop(): void {
    this.token += 1;
    if (VoicePlayer.speechSynthesisAvailable()) {
      try {
        window.speechSynthesis.cancel();
      } catch {
        // Ignore synthesis engines that throw when idle
      }
    }
    this.releaseAudio();
    const settle = this.settle;
    this.settle = null;
    settle?.();
  }

  private releaseAudio(): void {
    if (this.audio) {
      this.audio.onended = null;
      this.audio.onerror = null;
      try {
        this.audio.pause();
      } catch {
        // Ignore
      }
      this.audio.removeAttribute("src");
      this.audio = null;
    }
    if (this.blobUrl) {
      URL.revokeObjectURL(this.blobUrl);
      this.blobUrl = null;
    }
  }
}

export const voicePlayer = new VoicePlayer();

// Voices load asynchronously in Chromium; touch the list early so the first
// announcement already has a Chinese voice available.
if (VoicePlayer.speechSynthesisAvailable()) {
  try {
    window.speechSynthesis.getVoices();
    window.speechSynthesis.addEventListener?.("voiceschanged", () => {
      window.speechSynthesis.getVoices();
    });
  } catch {
    // Ignore
  }
}
