//! Dual-path Windows voice engine (WinMM mic capture, Cloud/Local STT + hotwords,
//! Chinese-polished Cloud/Local SAPI TTS). Owned by Worker `p3-voice`.
//! Keep public API signatures stable.

mod base64;
mod hotwords;
#[cfg_attr(not(windows), path = "http_win_unix.rs")]
mod http_win;
#[path = "../../jarvis-ai/src/origin.rs"]
mod origin;
mod polish;
#[cfg_attr(not(windows), path = "process_unix.rs")]
mod process;
#[cfg_attr(not(windows), path = "recorder_unix.rs")]
mod recorder;
mod stt;
mod tts;
mod wav;

use std::path::{Path, PathBuf};

use jarvis_protocol::{AiConfig, VoiceCaptureState, VoiceTranscribeResult};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VoiceError {
    #[error("voice io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("audio device error: {0}")]
    Audio(String),
    #[error("http error: {0}")]
    Http(String),
    #[error("invalid voice input: {0}")]
    Invalid(String),
}

pub struct VoiceEngine {
    data_dir: PathBuf,
    recorder: recorder::Recorder,
    hotwords: std::sync::Mutex<hotwords::HotwordCorrector>,
}

impl VoiceEngine {
    pub fn open(data_dir: &Path) -> Result<Self, VoiceError> {
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            recorder: Default::default(),
            hotwords: Default::default(),
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn start_capture(&self) -> Result<VoiceCaptureState, VoiceError> {
        self.recorder.start()
    }

    pub fn stop_and_transcribe(
        &self,
        config: &AiConfig,
    ) -> Result<VoiceTranscribeResult, VoiceError> {
        let samples = self.recorder.stop()?;
        self.transcribe_wav_bytes(&wav::encode(&samples), config)
    }

    pub fn cancel_capture(&self) -> Result<VoiceCaptureState, VoiceError> {
        self.recorder.cancel()
    }
}

#[cfg(test)]
mod tests;
