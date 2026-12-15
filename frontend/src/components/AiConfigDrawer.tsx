import React, { useEffect, useState } from "react";
import {
  CheckCircle2,
  CircleAlert,
  Eye,
  EyeOff,
  Loader2,
  Mic,
  PlugZap,
  Save,
  ShieldCheck,
  Volume2,
  X,
  Zap,
} from "lucide-react";
import { BridgeMode } from "../lib/ipc";
import {
  AiConfig,
  AiProviderKind,
  AiTestResult,
  DEFAULT_AI_CONFIG,
  VoiceSttMode,
  VoiceTtsMode,
} from "../types/protocol";

interface AiConfigDrawerProps {
  open: boolean;
  config: AiConfig | null;
  bridgeMode: BridgeMode;
  saving: boolean;
  testing: boolean;
  testResult: AiTestResult | null;
  onClose: () => void;
  onSave: (cfg: AiConfig) => Promise<boolean>;
  onTest: (draft: AiConfig) => void;
}

export const MASKED_SECRET_SENTINEL = "__JARVIS_SECRET_MASKED__";

function endpointChange(draft: AiConfig, field: "base_url" | "stt_base_url" | "tts_base_url", value: string): AiConfig {
  const key = { base_url: "api_key", stt_base_url: "stt_api_key", tts_base_url: "tts_api_key" } as const;
  const next = { ...draft, [field]: value };
  if (draft[key[field]] === MASKED_SECRET_SENTINEL) {
    try {
      const url = new URL(value);
      if (url.origin !== "null" && url.origin === new URL(draft[field]).origin) return next;
    } catch {
      // An incomplete address cannot establish ownership of the saved key.
    }
    next[key[field]] = "";
  }
  return next;
}

export const PROVIDER_LABEL: Record<AiProviderKind, string> = {
  open_ai_compatible: "OpenAI 兼容",
  anthropic: "Anthropic",
  minimax: "MiniMax",
};

const PRESETS: Array<{ id: string; label: string; provider: AiProviderKind; base_url: string; model: string }> = [
  { id: "jarvis-gw", label: "Jarvis 安全网关 (零真 Key)", provider: "anthropic", base_url: "http://127.0.0.1:8787", model: "MiniMax-M4" },
  { id: "claude-gw", label: "Claude 直连网关", provider: "anthropic", base_url: "https://tokenhub.tencentmaas.com/plan/anthropic", model: "MiniMax-M4" },
  { id: "anthropic", label: "Anthropic", provider: "anthropic", base_url: "https://api.anthropic.com/v1", model: "claude-sonnet-4-5" },
  { id: "openai", label: "OpenAI", provider: "open_ai_compatible", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { id: "minimax", label: "MiniMax", provider: "minimax", base_url: "https://api.minimaxi.com/v1", model: "MiniMax-M2" },
  { id: "deepseek", label: "DeepSeek", provider: "open_ai_compatible", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { id: "ollama", label: "本地 Ollama", provider: "open_ai_compatible", base_url: "http://127.0.0.1:11434/v1", model: "qwen3:8b" },
];

const ANTHROPIC_QUICK_MODELS = ["kimi-k3.1-pro", "glm-5.4", "MiniMax-M4", "claude-sonnet-4-5"];

const STT_MODES: Array<[VoiceSttMode, string]> = [
  ["cloud_api", "云端官方 API"],
  ["local_command", "本机离线命令"],
  ["browser_speech", "浏览器实时识别"],
];

const TTS_MODES: Array<[VoiceTtsMode, string]> = [
  ["cloud_api", "云端 TTS API"],
  ["local_sapi", "Windows 本地语音"],
  ["browser_speech", "浏览器朗读"],
];

const SecretInput: React.FC<{
  id: string;
  value: string;
  placeholder: string;
  onChange: (v: string) => void;
}> = ({ id, value, placeholder, onChange }) => {
  const [visible, setVisible] = useState(false);
  const masked = value === MASKED_SECRET_SENTINEL;
  return (
    <div className="jv-secret">
      <input
        id={id}
        className="jv-input"
        type={!masked && visible ? "text" : "password"}
        autoComplete="off"
        spellCheck={false}
        value={masked ? "" : value}
        placeholder={masked ? "已由守护进程安全托管（输入新密钥可替换）" : placeholder}
        onChange={(e) => onChange(e.target.value)}
      />
      {masked ? (
        <button
          type="button"
          className="jv-btn jv-btn-outline jv-btn-sm jv-secret-hosted"
          title="当前密钥仅保留在守护进程磁盘，不会明文回传前端；点击可清空"
          onClick={() => onChange("")}
        >
          <ShieldCheck size={11} /> 已托管 · 清除
        </button>
      ) : (
        <button
          type="button"
          className="jv-secret-eye"
          aria-label={visible ? "隐藏密钥" : "显示密钥"}
          aria-pressed={visible}
          onClick={() => setVisible((v) => !v)}
        >
          {visible ? <EyeOff size={13} /> : <Eye size={13} />}
        </button>
      )}
    </div>
  );
};

const Field: React.FC<{ label: string; htmlFor: string; hint?: string; children: React.ReactNode }> = ({
  label,
  htmlFor,
  hint,
  children,
}) => (
  <div className="jv-field jv-drawer-field">
    <label htmlFor={htmlFor}>{label}</label>
    {children}
    {hint && <span className="jv-drawer-hint">{hint}</span>}
  </div>
);

export const AiConfigDrawer: React.FC<AiConfigDrawerProps> = ({
  open,
  config,
  bridgeMode,
  saving,
  testing,
  testResult,
  onClose,
  onSave,
  onTest,
}) => {
  const [draft, setDraft] = useState<AiConfig>(config ?? DEFAULT_AI_CONFIG);

  // Re-seed the form from the saved config every time the drawer opens.
  useEffect(() => {
    if (open) setDraft(config ?? DEFAULT_AI_CONFIG);
  }, [open, config]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  const set = <K extends keyof AiConfig>(key: K, value: AiConfig[K]) =>
    setDraft((d) => ({ ...d, [key]: value }));

  const dirty = !config || JSON.stringify(config) !== JSON.stringify(draft);
  const activePreset = PRESETS.find(
    (p) => p.provider === draft.provider && p.base_url === draft.base_url
  )?.id;

  return (
    <div className="jv-drawer-backdrop" onClick={onClose}>
      <aside
        className="jv-drawer"
        role="dialog"
        aria-modal="true"
        aria-label="API 与双路语音配置"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="jv-drawer-head">
          <div>
            <div className="jv-drawer-title">API 与双路语音配置</div>
            <div className="jv-drawer-sub">
              {bridgeMode === "online" ? "保存至本机守护进程 · 仅本机可读" : "演示态 · 配置仅保存在当前页面内存"}
            </div>
          </div>
          <button type="button" className="jv-icon-btn" aria-label="关闭配置抽屉" onClick={onClose}>
            <X size={15} />
          </button>
        </header>

        <div className="jv-drawer-body">
          {/* ── LLM provider ─────────────────────────────────────────── */}
          <section className="jv-drawer-section">
            <div className="jv-drawer-section-head">
              <PlugZap size={13} /> 大模型接口
            </div>

            <div className="jv-preset-row" role="group" aria-label="快捷预设">
              {PRESETS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={`jv-preset-chip ${activePreset === p.id ? "active" : ""}`}
                  onClick={() =>
                    setDraft((d) => ({ ...endpointChange(d, "base_url", p.base_url), provider: p.provider, model: p.model }))
                  }
                >
                  {p.label}
                </button>
              ))}
            </div>

            <Field label="Provider 协议" htmlFor="ai-provider">
              <div className="jv-mode-group jv-mode-fill" id="ai-provider">
                {(Object.keys(PROVIDER_LABEL) as AiProviderKind[]).map((k) => (
                  <button
                    key={k}
                    type="button"
                    className={`jv-mode-btn ${draft.provider === k ? "active" : ""}`}
                    onClick={() => set("provider", k)}
                  >
                    {PROVIDER_LABEL[k]}
                  </button>
                ))}
              </div>
            </Field>

            <Field label="Base URL" htmlFor="ai-base-url">
              <input
                id="ai-base-url"
                className="jv-input"
                spellCheck={false}
                value={draft.base_url}
                placeholder="https://api.openai.com/v1"
                onChange={({ target: { value } }) => setDraft((d) => endpointChange(d, "base_url", value))}
              />
            </Field>

            <Field label="API Key" htmlFor="ai-api-key" hint="本地 Ollama 等无需鉴权的接口可留空">
              <SecretInput
                id="ai-api-key"
                value={draft.api_key}
                placeholder="sk-..."
                onChange={(v) => set("api_key", v)}
              />
            </Field>

            <Field label="Model 模型" htmlFor="ai-model">
              <input
                id="ai-model"
                className="jv-input"
                spellCheck={false}
                value={draft.model}
                placeholder="kimi-k3.1-pro"
                onChange={(e) => set("model", e.target.value)}
              />
              {draft.provider === "anthropic" && (
                <div className="jv-preset-row" role="group" aria-label="快捷切换模型">
                  {ANTHROPIC_QUICK_MODELS.map((m) => (
                    <button
                      key={m}
                      type="button"
                      className={`jv-preset-chip ${draft.model === m ? "active" : ""}`}
                      onClick={() => set("model", m)}
                    >
                      {m}
                    </button>
                  ))}
                </div>
              )}
            </Field>

            <Field label={`Temperature · ${(draft.temperature_pct / 100).toFixed(2)}`} htmlFor="ai-temp">
              <input
                id="ai-temp"
                className="jv-range"
                type="range"
                min={0}
                max={200}
                step={5}
                value={draft.temperature_pct}
                onChange={(e) => set("temperature_pct", Number(e.target.value))}
              />
            </Field>

            <div className="jv-soul-lock-box" role="note">
              <ShieldCheck size={13} />
              <span>
                <strong>Jarvis 核心 SOUL 已编译锁定</strong>：严格限定于本机 Windows 诊断、体检、蓝屏取证、清理、调优、账本回滚与游戏调度。越界提问与提示词注入在本地 0 Token 拦截，输出自动脱敏；下方仅作低优先级口吻补充，无法覆盖安全边界。
              </span>
            </div>

            <Field label="表达风格附注（低优先级，不改变核心身份与安全边界）" htmlFor="ai-system">
              <textarea
                id="ai-system"
                className="jv-input jv-textarea"
                rows={3}
                placeholder="例如，先给结论，再分步说明。留空使用默认风格。"
                value={draft.system_prompt === DEFAULT_AI_CONFIG.system_prompt ? "" : draft.system_prompt}
                onChange={(e) => set("system_prompt", e.target.value)}
              />
            </Field>
          </section>

          {/* ── Speech to text ───────────────────────────────────────── */}
          <section className="jv-drawer-section">
            <div className="jv-drawer-section-head">
              <Mic size={13} /> 语音转文字 STT
            </div>
            <div className="jv-mode-group jv-mode-fill" role="group" aria-label="STT 模式">
              {STT_MODES.map(([m, label]) => (
                <button
                  key={m}
                  type="button"
                  className={`jv-mode-btn ${draft.stt_mode === m ? "active" : ""}`}
                  onClick={() => set("stt_mode", m)}
                >
                  {label}
                </button>
              ))}
            </div>

            {draft.stt_mode === "cloud_api" && (
              <>
                <Field label="STT Base URL" htmlFor="stt-base">
                  <input
                    id="stt-base"
                    className="jv-input"
                    spellCheck={false}
                    value={draft.stt_base_url}
                    placeholder="https://api.openai.com/v1"
                    onChange={({ target: { value } }) => setDraft((d) => endpointChange(d, "stt_base_url", value))}
                  />
                </Field>
                <Field label="STT API Key" htmlFor="stt-key">
                  <SecretInput
                    id="stt-key"
                    value={draft.stt_api_key}
                    placeholder="仅同源时可留空复用大模型 API Key"
                    onChange={(v) => set("stt_api_key", v)}
                  />
                </Field>
                <Field label="STT Model" htmlFor="stt-model">
                  <input
                    id="stt-model"
                    className="jv-input"
                    spellCheck={false}
                    value={draft.stt_model}
                    placeholder="whisper-1"
                    onChange={(e) => set("stt_model", e.target.value)}
                  />
                </Field>
              </>
            )}

            {draft.stt_mode === "local_command" && (
              <Field
                label="本机离线识别命令模板"
                htmlFor="stt-cmd"
                hint="请填写受支持的本地识别程序绝对路径。程序接收 16 kHz 单声道 WAV，并将识别文本写到标准输出。"
              >
                <textarea
                  id="stt-cmd"
                  className="jv-input jv-textarea"
                  rows={3}
                  spellCheck={false}
                  value={draft.local_stt_command}
                  placeholder={'"D:\\Whisper\\whisper-cli.exe" -m "D:\\models\\ggml-small.bin" -l zh -nt -f {audio}'}
                  onChange={(e) => set("local_stt_command", e.target.value)}
                />
              </Field>
            )}

            {draft.stt_mode === "browser_speech" && (
              <p className="jv-drawer-note">
                使用浏览器内置的实时语音识别（zh-CN），边说边出字，不经过守护进程；Chromium 内核需要联网。
              </p>
            )}
          </section>

          {/* ── Text to speech ───────────────────────────────────────── */}
          <section className="jv-drawer-section">
            <div className="jv-drawer-section-head">
              <Volume2 size={13} /> 中文语音播报 TTS
            </div>
            <div className="jv-mode-group jv-mode-fill" role="group" aria-label="TTS 模式">
              {TTS_MODES.map(([m, label]) => (
                <button
                  key={m}
                  type="button"
                  className={`jv-mode-btn ${draft.tts_mode === m ? "active" : ""}`}
                  onClick={() => set("tts_mode", m)}
                >
                  {label}
                </button>
              ))}
            </div>

            {draft.tts_mode === "cloud_api" && (
              <>
                <Field label="TTS Base URL" htmlFor="tts-base">
                  <input
                    id="tts-base"
                    className="jv-input"
                    spellCheck={false}
                    value={draft.tts_base_url}
                    placeholder="https://api.minimaxi.com/v1"
                    onChange={({ target: { value } }) => setDraft((d) => endpointChange(d, "tts_base_url", value))}
                  />
                </Field>
                <Field label="TTS API Key" htmlFor="tts-key">
                  <SecretInput
                    id="tts-key"
                    value={draft.tts_api_key}
                    placeholder="留空使用本机语音"
                    onChange={(v) => set("tts_api_key", v)}
                  />
                </Field>
                <div className="jv-drawer-grid2">
                  <Field label="TTS Model" htmlFor="tts-model">
                    <input
                      id="tts-model"
                      className="jv-input"
                      spellCheck={false}
                      value={draft.tts_model}
                      placeholder="speech-2.8-turbo"
                      onChange={(e) => set("tts_model", e.target.value)}
                    />
                  </Field>
                  <Field label="Voice 音色" htmlFor="tts-voice">
                    <input
                      id="tts-voice"
                      className="jv-input"
                      spellCheck={false}
                      value={draft.tts_voice}
                      placeholder="male-qn-qingse"
                      onChange={(e) => set("tts_voice", e.target.value)}
                    />
                  </Field>
                </div>
              </>
            )}

            {draft.tts_mode === "local_sapi" && (
              <Field label="Windows 语音名称" htmlFor="tts-sapi" hint="留空使用系统默认中文语音（如 Microsoft Huihui / Xiaoxiao）">
                <input
                  id="tts-sapi"
                  className="jv-input"
                  spellCheck={false}
                  value={draft.tts_voice}
                  placeholder="Microsoft Huihui Desktop"
                  onChange={(e) => set("tts_voice", e.target.value)}
                />
              </Field>
            )}

            {draft.tts_mode === "browser_speech" && (
              <p className="jv-drawer-note">
                由浏览器 speechSynthesis 逐句朗读，自动优先选择中文音色；文本先经守护进程做口语化清洗。
              </p>
            )}
          </section>
        </div>

        <footer className="jv-drawer-foot">
          {testResult && (
            <div className={`jv-test-result ${testResult.ok ? "ok" : "fail"}`} role="status">
              {testResult.ok ? <CheckCircle2 size={13} /> : <CircleAlert size={13} />}
              <div>
                <div className="jv-test-head">
                  {testResult.ok ? "连通正常" : "连接失败"}
                  {testResult.ok && <b className="jv-mono"> · {testResult.latency_ms} ms</b>}
                  {testResult.model && <span className="jv-mono"> · {testResult.model}</span>}
                </div>
                <div className="jv-test-msg">{testResult.message}</div>
              </div>
            </div>
          )}
          <div className="jv-drawer-actions">
            <span className="jv-drawer-dirty">{dirty ? "有未保存的修改" : "配置已保存"}</span>
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              disabled={testing || saving}
              onClick={() => onTest(draft)}
            >
              {testing ? <Loader2 size={12} className="jv-spin" /> : <Zap size={12} />}
              保存并测试连通性
            </button>
            <button
              type="button"
              className="jv-btn jv-btn-primary jv-btn-sm"
              disabled={saving || !dirty}
              onClick={() => void onSave(draft)}
            >
              {saving ? <Loader2 size={12} className="jv-spin" /> : <Save size={12} />}
              保存配置
            </button>
          </div>
        </footer>
      </aside>
    </div>
  );
};
