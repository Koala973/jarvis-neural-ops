use crate::{
    base64, http_win,
    polish::{polish_for_speech, split_cn_sentences},
    process, VoiceEngine, VoiceError,
};
use jarvis_protocol::{AiConfig, VoiceSpeakResult, VoiceTtsMode};
use serde_json::{json, Value};
use std::{process::Command, time::Duration};

fn minimax_audio(response: &[u8]) -> Result<Vec<u8>, VoiceError> {
    let invalid = || VoiceError::Http("MiniMax 未返回有效的十六进制音频".into());
    let value: Value = serde_json::from_slice(response).map_err(|_| invalid())?;
    if let Some(code) = value["base_resp"]["status_code"]
        .as_i64()
        .filter(|n| *n != 0)
    {
        return Err(VoiceError::Http(format!("MiniMax 合成失败（{code}）")));
    }
    let hex = value["data"]["audio"].as_str().ok_or_else(invalid)?;
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid());
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
        .collect()
}

fn cloud(text: &str, config: &AiConfig) -> Result<Vec<u8>, VoiceError> {
    let minimax = config.tts_base_url.to_ascii_lowercase().contains("minimax");
    let (route, body) = if minimax {
        (
            "t2a_v2",
            json!({"model":config.tts_model,"text":text,"stream":false,"output_format":"hex","voice_setting":{"voice_id":config.tts_voice},"audio_setting":{"format":"mp3"}}),
        )
    } else {
        (
            "audio/speech",
            json!({"model":config.tts_model,"voice":config.tts_voice,"input":text,"response_format":"mp3"}),
        )
    };
    let response = http_win::post(
        &config.tts_base_url,
        route,
        config.tts_api_key.trim(),
        "application/json",
        body.to_string().as_bytes(),
    )?;
    if minimax {
        return minimax_audio(&response);
    }
    if response.is_empty() || response.first() == Some(&b'{') {
        return Err(VoiceError::Http("语音合成服务未返回 MP3 音频".into()));
    }
    Ok(response)
}

#[cfg(windows)]
fn sapi_script(text: &str) -> String {
    let encoded = base64::encode(text.as_bytes());
    format!(
        r#"$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
$s=New-Object System.Speech.Synthesis.SpeechSynthesizer
try {{
    $v=$s.GetInstalledVoices() | Where-Object {{ $_.Enabled -and $_.VoiceInfo.Culture.Name -like 'zh-*' }} | Select-Object -First 1
    if ($v) {{ $s.SelectVoice($v.VoiceInfo.Name) }}
    $s.Speak([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')))
}} finally {{ $s.Dispose() }}"#
    )
}

#[cfg(windows)]
fn powershell(script: &str) -> Command {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut cmd = Command::new(
        std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]);
    cmd
}

#[cfg(windows)]
fn sapi(text: &str) -> Result<(), VoiceError> {
    process::run(
        &mut powershell(&sapi_script(text)),
        Duration::from_secs(240),
    )?;
    Ok(())
}

impl VoiceEngine {
    pub fn speak(&self, text: &str, config: &AiConfig) -> Result<VoiceSpeakResult, VoiceError> {
        synthesize(text, config, sapi)
    }
}

fn synthesize(
    text: &str,
    config: &AiConfig,
    local: impl FnOnce(&str) -> Result<(), VoiceError>,
) -> Result<VoiceSpeakResult, VoiceError> {
    let mut polished_text = polish_for_speech(text);
    if !polished_text.chars().any(char::is_alphanumeric) {
        return Err(VoiceError::Invalid("清洗后没有可播报的文字".into()));
    }
    let mut mode_used = config.tts_mode;
    let mut note = String::new();
    if mode_used == VoiceTtsMode::CloudApi && config.tts_api_key.trim().is_empty() {
        mode_used = VoiceTtsMode::LocalSapi;
        note.push_str("未配置语音合成 API Key，已切换为本机语音。");
    }
    if mode_used == VoiceTtsMode::LocalSapi {
        if let Some((end, _)) = polished_text.char_indices().nth(600) {
            polished_text.truncate(end);
            note.push_str("本机仅播报前 600 字。");
        }
    }
    let sentences = split_cn_sentences(&polished_text);
    let mut result = VoiceSpeakResult {
        mode_used,
        polished_text,
        sentences,
        audio_base64: None,
        audio_mime: None,
        spoken_locally: false,
        note,
    };
    match mode_used {
        VoiceTtsMode::BrowserSpeech => result.note = "请使用浏览器语音合成逐句播报".into(),
        VoiceTtsMode::LocalSapi => {
            #[cfg(not(windows))]
            if !std::path::Path::new("/usr/bin/say").exists() && !cfg!(test) {
                result.mode_used = VoiceTtsMode::BrowserSpeech;
                result.note = "请使用浏览器语音合成".into();
                return Ok(result);
            }
            local(&result.polished_text)?;
            result.spoken_locally = true;
        }
        VoiceTtsMode::CloudApi => {
            result.audio_base64 = Some(base64::encode(&cloud(&result.polished_text, config)?));
            result.audio_mime = Some("audio/mpeg".into());
        }
    }
    Ok(result)
}

#[test]
fn silent_fallback() {
    let config = AiConfig {
        tts_mode: VoiceTtsMode::CloudApi,
        api_key: "other-provider".into(),
        ..Default::default()
    };
    let result = synthesize(&"好".repeat(601), &config, |s| {
        assert_eq!(s.chars().count(), 600);
        Ok(())
    })
    .unwrap();
    assert!(result.spoken_locally && result.note.contains("API Key"));
    assert_eq!(result.mode_used, VoiceTtsMode::LocalSapi);
    assert!(synthesize("https://x", &config, |_| panic!()).is_err());
    for hex in ["", "1", "gg", "+1", "你好"] {
        assert!(minimax_audio(json!({"data":{"audio":hex}}).to_string().as_bytes()).is_err());
    }
}

#[test]
#[cfg(windows)]
fn sapi_script_round_trip_without_playback() {
    let text = "贾维斯 '); exit 42; # \n $env:PATH";
    let script = sapi_script(text);
    assert!(!script.contains("exit 42"));
    // Exercise the same PowerShell and System.Speech setup without calling Speak.
    let silent = script.replace(
        "$s.Speak(",
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; [Console]::Write(",
    );
    assert_ne!(silent, script);
    let bytes = process::run(&mut powershell(&silent), Duration::from_secs(20)).unwrap();
    assert_eq!(
        String::from_utf8(bytes)
            .unwrap()
            .trim_start_matches('\u{feff}'),
        text
    );
}

#[cfg(not(windows))]
fn sapi(text: &str) -> Result<(), VoiceError> {
    let mut say = Command::new("/usr/bin/say");
    if text.chars().any(|c| ('一'..='鿿').contains(&c)) {
        if let Ok(voices) = Command::new("/usr/bin/say").args(["-v", "?"]).output() {
            if let Some(v) = String::from_utf8_lossy(&voices.stdout)
                .lines()
                .find_map(|l| l.split_once("zh_CN").map(|(v, _)| v.trim()))
            {
                say.args(["-v", v]);
            }
        }
    }
    process::run(say.args(["--", text]), Duration::from_secs(240))?;
    Ok(())
}
