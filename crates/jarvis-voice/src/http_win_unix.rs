use crate::VoiceError;
#[path = "../../jarvis-ai/src/curl.rs"]
mod curl;
pub fn post(
    base: &str,
    route: &str,
    key: &str,
    content_type: &str,
    body: &[u8],
) -> Result<Vec<u8>, VoiceError> {
    let base = base.trim().trim_end_matches('/');
    if base.is_empty()
        || base.contains(['?', '#', '\0', '\r', '\n'])
        || key.chars().any(char::is_control)
    {
        return Err(VoiceError::Invalid("请检查语音 API 地址和密钥".into()));
    }
    let (origin, prefix, _) =
        crate::origin::Origin::parse(base).map_err(|s| VoiceError::Invalid(s.into()))?;

    let auth = format!("Bearer {key}");
    curl::Request {
        url: format!(
            "{}://{}:{}{prefix}/{route}",
            if origin.secure { "https" } else { "http" },
            origin.host,
            origin.port
        ),
        headers: &[("Authorization", &auth), ("Content-Type", content_type)],
        body,
        local: origin.local(),
        limit: 32 * 1024 * 1024,
        stream: false,
    }
    .send(
        |e| VoiceError::Http(e.to_string()),
        || Ok(()),
        |frame| {
            if let curl::Frame::Line(line) = frame {
                let _ = line;
            }
            Ok(())
        },
    )?
    .ok_or_else(|| VoiceError::Http("missing audio response".into()))
}
