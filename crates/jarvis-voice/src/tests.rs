use super::*;
use jarvis_protocol::{VoiceSttMode, VoiceTtsMode};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Command,
    thread::{self, JoinHandle},
    time::Duration,
};

fn mock(response: &'static [u8]) -> (String, JoinHandle<(String, Vec<u8>)>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
        }
        let length = headers
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")?
                    .trim()
                    .parse::<usize>()
                    .ok()
            })
            .unwrap();
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response.len()
        )
        .unwrap();
        socket.write_all(response).unwrap();
        (headers, body)
    });
    (base, worker)
}

fn engine() -> VoiceEngine {
    VoiceEngine::open(&std::env::temp_dir().join(format!("jarvis-test-{}", std::process::id())))
        .unwrap()
}

#[test]
fn winhttp_stt() {
    let (base, server) = mock(r#"{"text":"贾维斯斯坦拜"}"#.as_bytes());
    let cfg = AiConfig {
        base_url: base.clone(),
        stt_base_url: base,
        api_key: "fallback".into(),
        ..Default::default()
    };
    let wave = wav::encode(&[123; 1600]);
    let result = engine()
        .transcribe_wav_base64(&base64::encode(&wave), &cfg)
        .unwrap();
    let (headers, body) = server.join().unwrap();
    assert!(headers.starts_with("POST /v1/audio/transcriptions "));
    assert!(headers.contains("Authorization: Bearer fallback\r\n"));
    let boundary = headers
        .split_once("multipart/form-data; boundary=")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap();
    assert!(body.starts_with(format!("--{boundary}\r\n").as_bytes()));
    assert!(body.ends_with(format!("\r\n--{boundary}--\r\n").as_bytes()));
    assert!(body.windows(wave.len()).any(|window| window == wave));
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav"));
    assert!(text.contains("name=\"language\"\r\n\r\nzh\r\n"));
    assert!(text.contains("name=\"model\"\r\n\r\nwhisper-1\r\n"));
    assert_eq!(result.raw_text, "贾维斯斯坦拜");
    assert_eq!(result.text, "JarvisStandby");
    assert_eq!(result.hotwords_applied, 2);
    assert_eq!(result.duration_ms, 100);
}

#[test]
fn winhttp_tts() {
    for mini in [false, true] {
        let (base, server) = mock(if mini {
            br#"{"data":{"audio":"494433ff00"}}"#
        } else {
            b"ID3\xff\0"
        });
        let config = AiConfig {
            tts_mode: VoiceTtsMode::CloudApi,
            tts_base_url: if mini {
                format!("{base}/minimaxi/")
            } else {
                base
            },
            tts_api_key: "voice-key".into(),
            ..Default::default()
        };
        let speech = engine().speak("**你好**！", &config).unwrap();
        let (headers, body) = server.join().unwrap();
        assert!(headers.contains("Authorization: Bearer voice-key\r\n"));
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["model"], config.tts_model);
        if mini {
            assert!(headers.starts_with("POST /v1/minimaxi/t2a_v2 "));
            assert_eq!(payload["voice_setting"]["voice_id"], config.tts_voice);
            assert_eq!(payload["text"], "你好！");
        } else {
            assert!(headers.starts_with("POST /v1/audio/speech "));
            assert_eq!(payload["input"], "你好！");
            assert_eq!(payload["voice"], config.tts_voice);
            assert_eq!(payload["response_format"], "mp3");
        }
        assert_eq!(speech.audio_mime.as_deref(), Some("audio/mpeg"));
        assert_eq!(speech.audio_base64.unwrap(), base64::encode(b"ID3\xff\0"));
        assert!(!speech.spoken_locally);
    }
}

#[test]
fn local_command() {
    let dir = std::env::temp_dir().join(format!("jarvis-local-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("hotwords.json"), r#"{"jarviss":"Jarvis"}"#).unwrap();
    let engine = VoiceEngine::open(&dir).unwrap();
    // A harmless compiled fixture exercises argument substitution, hotwords and cleanup.
    let source = dir.join("fixture.rs");
    let exe = dir.join("Whisper-CLI.exe");
    fs::write(
        &source,
        r#"fn main(){println!("jarviss {}",std::env::args().nth(1).unwrap());}"#,
    )
    .unwrap();
    assert!(Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    for suffix in [" {audio}", ""] {
        let template = format!(r#""{}"{suffix}"#, exe.display());
        let config = AiConfig {
            stt_mode: VoiceSttMode::LocalCommand,
            local_stt_command: template,
            ..Default::default()
        };
        let result = engine
            .transcribe_wav_bytes(&wav::encode(&[42; 100]), &config)
            .unwrap();
        assert_eq!(result.hotwords_applied, 1);
        let path = result
            .text
            .strip_prefix("Jarvis ")
            .unwrap()
            .trim_matches('"');
        assert!(path.ends_with(".wav"));
        assert!(!Path::new(path).exists());
    }
    for bad in [
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        "whisper-cli.exe",
        r".\main.exe",
        r"\\server\share\whisper.exe",
        r"C:\temp\..\main.exe",
        r"C:\test.ps1",
    ] {
        let cfg = AiConfig {
            stt_mode: VoiceSttMode::LocalCommand,
            local_stt_command: bad.into(),
            ..Default::default()
        };
        assert!(
            matches!(
                engine.transcribe_wav_bytes(&wav::encode(&[42; 100]), &cfg),
                Err(VoiceError::Invalid(_))
            ),
            "{bad}"
        );
    }
    for file in [exe, source, dir.join("hotwords.json")] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}

#[test]
fn isolated_and_bounded() {
    #[cfg(not(windows))]
    let mut cmd = Command::new("/usr/bin/env");
    #[cfg(windows)]
    let mut cmd = Command::new("cmd.exe");
    #[cfg(windows)]
    cmd.args(["/d", "/c", "set"]);
    let output = process::run(&mut cmd, Duration::from_secs(5)).unwrap();
    for var in String::from_utf8_lossy(&output).to_uppercase().lines() {
        assert!(
            !var.starts_with("PYTHON")
                && !var.starts_with("VIRTUAL_ENV=")
                && !var.starts_with("CONDA_")
        );
    }
    #[cfg(not(windows))]
    let mut cmd = Command::new("/bin/echo");
    #[cfg(windows)]
    let mut cmd = Command::new("cmd.exe");
    #[cfg(windows)]
    cmd.args(["/d", "/c", "echo", "hello"]);
    assert!(process::run(&mut cmd, Duration::ZERO)
        .unwrap_err()
        .to_string()
        .contains("超时"));
}

#[test]
fn modes_and_validation() {
    let engine = engine();
    let mut config = AiConfig {
        tts_mode: VoiceTtsMode::BrowserSpeech,
        ..Default::default()
    };
    let result = engine.speak("# 你好。\n测试！", &config).unwrap();
    assert_eq!(result.sentences, ["你好。", "测试！"]);
    assert!(result.audio_base64.is_none() && !result.spoken_locally);
    assert!(engine.stop_and_transcribe(&config).is_err());
    assert!(engine.transcribe_wav_base64("Zm9v", &config).is_err());
    for (mode, msg) in [
        (VoiceSttMode::CloudApi, "API Key"),
        (VoiceSttMode::LocalCommand, "本地识别命令"),
        (VoiceSttMode::BrowserSpeech, "浏览器"),
    ] {
        config.stt_mode = mode;
        assert!(engine
            .transcribe_wav_bytes(&wav::encode(&[1]), &config)
            .unwrap_err()
            .to_string()
            .contains(msg));
    }
}
