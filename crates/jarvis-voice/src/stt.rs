use crate::{base64, http_win, process, wav, VoiceEngine, VoiceError};
use jarvis_protocol::{AiConfig, VoiceSttMode, VoiceTranscribeResult};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
#[path = "../../jarvis-ai/src/local_stt.rs"]
mod local_stt;

fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    format!(
        "jarvis-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

fn cloud(wav: &[u8], config: &AiConfig) -> Result<String, VoiceError> {
    let key = if config.stt_api_key.trim().is_empty() {
        if !crate::origin::same_origin(&config.stt_base_url, &config.base_url) {
            return Err(VoiceError::Invalid(
                "语音识别与大模型地址不同源，请配置独立的 STT API Key".into(),
            ));
        }
        config.api_key.trim()
    } else {
        config.stt_api_key.trim()
    };
    if key.is_empty() {
        return Err(VoiceError::Invalid(
            "请配置语音识别 API Key 或通用 API Key".into(),
        ));
    }
    let boundary = unique();
    let model = config.stt_model.trim();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nzh\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\
         Content-Type: audio/wav\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(wav);
    body.extend(format!("\r\n--{boundary}--\r\n").bytes());
    let response = http_win::post(
        &config.stt_base_url,
        "audio/transcriptions",
        key,
        &format!("multipart/form-data; boundary={boundary}"),
        &body,
    )?;
    let value: serde_json::Value = serde_json::from_slice(&response)
        .map_err(|_| VoiceError::Http("转写服务返回的 JSON 无效".into()))?;
    value["text"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| VoiceError::Http("转写响应缺少 text".into()))
}

struct TempWav(PathBuf);
impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn command(template: &str, path: &Path) -> Result<Command, VoiceError> {
    let args = local_stt::parse(template).map_err(|e| VoiceError::Invalid(e.into()))?;
    let mut cmd = Command::new(&args[0]);
    let mut used = false;
    for arg in &args[1..] {
        let hit = arg.contains("{audio}") || arg.contains("{wav}");
        used |= hit;
        let path_str = path.to_string_lossy();
        cmd.arg(
            arg.replace("{audio}", &path_str)
                .replace("{wav}", &path_str),
        );
    }
    if !used {
        cmd.arg(path);
    }
    Ok(cmd)
}

fn local(wav: &[u8], template: &str) -> Result<String, VoiceError> {
    let path = std::env::temp_dir().join(format!("{}.wav", unique()));
    let mut cmd = command(template, &path)?;
    #[cfg(not(windows))]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?
    };
    #[cfg(windows)]
    let mut file = fs::File::create_new(&path)?;
    let _temp = TempWav(path);
    file.write_all(wav)?;
    drop(file);
    let bytes = process::run(&mut cmd, Duration::from_secs(30))?;
    String::from_utf8(bytes)
        .map_err(|_| VoiceError::Invalid("请让本地识别命令输出 UTF-8 文本".into()))
}

impl VoiceEngine {
    pub fn transcribe_wav_base64(
        &self,
        wav_base64: &str,
        config: &AiConfig,
    ) -> Result<VoiceTranscribeResult, VoiceError> {
        self.transcribe_wav_bytes(&base64::decode(wav_base64, wav::LIMIT)?, config)
    }
    pub fn transcribe_wav_bytes(
        &self,
        wav: &[u8],
        config: &AiConfig,
    ) -> Result<VoiceTranscribeResult, VoiceError> {
        let duration_ms = wav::duration_ms(wav)?;
        let raw = match config.stt_mode {
            VoiceSttMode::CloudApi => cloud(wav, config)?,
            VoiceSttMode::LocalCommand => local(wav, &config.local_stt_command)?,
            VoiceSttMode::BrowserSpeech => {
                return Err(VoiceError::Invalid(
                    "请在浏览器使用实时语音识别或直接提交文本".into(),
                ))
            }
        };
        let raw_text = raw.trim().trim_start_matches('\u{feff}').trim().to_owned();
        if raw_text.is_empty() {
            return Err(VoiceError::Invalid("未识别到语音，请重试".into()));
        }
        let (text, hotwords_applied) = self
            .hotwords
            .lock()
            .map_err(|_| VoiceError::Invalid("热词表不可用".into()))?
            .correct(self.data_dir(), &raw_text);
        Ok(VoiceTranscribeResult {
            text,
            raw_text,
            mode_used: config.stt_mode,
            duration_ms,
            hotwords_applied,
        })
    }
}

#[test]
fn cloud_rejects_foreign_fallback_and_plaintext() {
    let mut config = AiConfig {
        api_key: "main".into(),
        stt_base_url: "https://other.invalid".into(),
        ..Default::default()
    };
    assert!(matches!(cloud(&[],&config),Err(VoiceError::Invalid(msg)) if msg.contains("独立")));
    config.stt_api_key = "dedicated".into();
    config.stt_base_url = "http://localhost.example".into();
    assert!(matches!(cloud(&[],&config),Err(VoiceError::Invalid(msg)) if msg.contains("https")));
}
