use crate::VoiceError;
use jarvis_protocol::VoiceCaptureState;
#[derive(Default)]
pub struct Recorder;
fn unavailable() -> VoiceError {
    VoiceError::Audio("请在浏览器中使用 WebAudio 录音并上传 WAV".into())
}
impl Recorder {
    pub fn start(&self) -> Result<VoiceCaptureState, VoiceError> {
        Err(unavailable())
    }
    pub fn stop(&self) -> Result<Vec<i16>, VoiceError> {
        Err(unavailable())
    }
    pub fn cancel(&self) -> Result<VoiceCaptureState, VoiceError> {
        Ok(VoiceCaptureState {
            recording: false,
            duration_ms: 0,
            rms_level: 0,
            device_name: String::new(),
        })
    }
}
