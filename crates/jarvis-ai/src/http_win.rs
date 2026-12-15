#[cfg(not(windows))]
#[path = "curl.rs"]
mod curl;
#[cfg(windows)]
#[path = "win_response.rs"]
mod win_response;
use crate::AiError;
#[cfg(windows)]
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
};
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp::*;

pub struct Endpoint {
    host: String,
    port: u16,
    secure: bool,
    path: String,
}

impl Endpoint {
    pub fn parse(base: &str, route: &str) -> Result<Self, AiError> {
        let (origin, prefix, query) =
            crate::origin::Origin::parse(base).map_err(|s| AiError::Invalid(s.into()))?;
        let prefix = prefix.trim_end_matches('/');
        let path = if prefix.ends_with(route) {
            format!("{prefix}{query}")
        } else if prefix.is_empty() || (route == "/messages" && !prefix.ends_with("/v1")) {
            format!("{prefix}/v1{route}{query}")
        } else {
            format!("{prefix}{route}{query}")
        };
        Ok(Self {
            host: origin.host,
            port: origin.port,
            secure: origin.secure,
            path,
        })
    }

    pub fn local(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
    }

    #[cfg(test)]
    pub fn post(&self, headers: &[(&str, &str)], body: &[u8]) -> Result<Vec<u8>, AiError> {
        Ok(self
            .post_stream(headers, body, |_| Ok(()))?
            .unwrap_or_default())
    }
    #[cfg(not(windows))]
    pub fn post_stream(
        &self,
        headers: &[(&str, &str)],
        body: &[u8],
        mut on_line: impl FnMut(&str) -> Result<(), AiError>,
    ) -> Result<Option<Vec<u8>>, AiError> {
        if headers.iter().any(|(name, value)| {
            name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || value.chars().any(char::is_control)
        }) {
            return Err(AiError::Invalid("请求头包含无效字符".into()));
        }
        curl::Request {
            url: format!(
                "{}://{}:{}{}",
                if self.secure { "https" } else { "http" },
                self.host,
                self.port,
                self.path
            ),
            headers,
            body,
            local: self.local(),
            limit: 4 * 1024 * 1024,
            stream: true,
        }
        .send(
            |e| AiError::Http(e.to_string()),
            || {
                if self.local() {
                    Ok(())
                } else {
                    crate::soul::reserve_cloud_call()
                }
            },
            |frame| match frame {
                curl::Frame::Start => Ok(()),
                curl::Frame::Line(line) => on_line(line),
            },
        )
    }
    #[cfg(windows)]
    pub fn post_stream(
        &self,
        headers: &[(&str, &str)],
        body: &[u8],
        mut on_line: impl FnMut(&str) -> Result<(), AiError>,
    ) -> Result<Option<Vec<u8>>, AiError> {
        let len = u32::try_from(body.len()).map_err(|_| AiError::Invalid("请求过长".into()))?;
        let proxy = if self.local() {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let flags = if self.secure { WINHTTP_FLAG_SECURE } else { 0 };
        // Synchronous WinHTTP. Each input stays alive through its call, and RAII
        // closes the request before its connection and parent session.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                wide("Jarvis/1").as_ptr(),
                proxy,
                null(),
                null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(session.0, 8000, 8000, 15000, 90000))?;
            let conn = Handle::new(WinHttpConnect(
                session.0,
                wide(&self.host).as_ptr(),
                self.port,
                0,
            ))?;
            let req = Handle::new(WinHttpOpenRequest(
                conn.0,
                wide("POST").as_ptr(),
                wide(&self.path).as_ptr(),
                null(),
                null(),
                null(),
                flags,
            ))?;
            // Never forward credentials or local data to a redirect target.
            let disable = WINHTTP_DISABLE_REDIRECTS;
            check(WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&disable as *const u32).cast(),
                4,
            ))?;
            for &(name, value) in headers {
                if name.contains([':', '\r', '\n', '\0']) || value.chars().any(char::is_control) {
                    return Err(AiError::Invalid("请求头包含无效字符".into()));
                }
                let line = wide(&format!("{name}: {value}\r\n"));
                check(WinHttpAddRequestHeaders(
                    req.0,
                    line.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD,
                ))?;
            }
            // Count each outbound attempt, including probes and tool follow-ups,
            // only after local validation and WinHTTP setup have succeeded.
            if !self.local() {
                crate::soul::reserve_cloud_call()?;
            }
            check(WinHttpSendRequest(
                req.0,
                null(),
                0,
                body.as_ptr().cast(),
                len,
                len,
                0,
            ))?;
            check(WinHttpReceiveResponse(req.0, null_mut()))?;
            let mut code = 0u32;
            let mut size = 4;
            check(WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut code as *mut u32).cast(),
                &mut size,
                null_mut(),
            ))?;
            if !(200..300).contains(&code) {
                let mut err_buf = [0u8; 4096];
                let mut err_read = 0;
                if WinHttpReadData(
                    req.0,
                    err_buf.as_mut_ptr().cast(),
                    err_buf.len() as u32,
                    &mut err_read,
                ) != 0
                    && err_read > 0
                {
                    if let Ok(v) =
                        serde_json::from_slice::<serde_json::Value>(&err_buf[..err_read as usize])
                    {
                        if let Some(msg) = v["error"]["message"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                        {
                            let clipped: String = msg.chars().take(180).collect();
                            return Err(AiError::Http(format!("HTTP {code} · {clipped}")));
                        }
                    }
                }
                return Err(AiError::Http(format!(
                    "模型服务返回 HTTP {code}，请检查地址、密钥及模型名称"
                )));
            }
            win_response::read_body(
                req.0,
                true,
                check,
                || AiError::Http("模型响应超过 4 MiB".into()),
                || AiError::Http("无效的 UTF-8 事件流".into()),
                |frame| match frame {
                    win_response::Frame::Start => Ok(()),
                    win_response::Frame::Line(line) => on_line(line),
                },
            )
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
#[cfg(windows)]
fn format_winhttp_error(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(12029) => {
            "无法连接到 API 服务（如使用本地安全网关，请确认 jarvis-gateway 已运行）".into()
        }
        Some(12002) => "连接或读取 API 服务超时，请稍后重试".into(),
        Some(12007) => "无法解析 API 域名，请检查网络或配置地址".into(),
        Some(12030) => "与 API 服务的连接意外中断，请稍后重试".into(),
        Some(12175) => "TLS/SSL 安全连接握手失败，请检查证书或网络环境".into(),
        _ => error.to_string(),
    }
}

#[cfg(windows)]
fn check(ok: i32) -> Result<(), AiError> {
    if ok == 0 {
        return Err(AiError::Http(format_winhttp_error(
            &io::Error::last_os_error(),
        )));
    }
    Ok(())
}

#[cfg(windows)]
struct Handle(*mut c_void);
#[cfg(windows)]
impl Handle {
    fn new(ptr: *mut c_void) -> Result<Self, AiError> {
        check(i32::from(!ptr.is_null()))?;
        Ok(Self(ptr))
    }
}
#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        // A Handle owns one non-null HINTERNET, never cloned.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(windows)]
    fn winhttp_error_messages_are_readable() {
        let conn = format_winhttp_error(&io::Error::from_raw_os_error(12029));
        assert!(conn.contains("jarvis-gateway"));
        let timeout = format_winhttp_error(&io::Error::from_raw_os_error(12002));
        assert!(timeout.contains("超时"));
    }

    #[test]
    fn routes() {
        for prefix in [
            "",
            "/proxy/v1",
            "/plan/anthropic/",
            "/plan/anthropic/v1/messages/",
        ] {
            let expected = match prefix {
                "" => "/v1/messages?q=test",
                "/proxy/v1" => "/proxy/v1/messages?q=test",
                _ => "/plan/anthropic/v1/messages?q=test",
            };
            assert_eq!(
                Endpoint::parse(
                    &format!("https://tokenhub.tencentmaas.com{prefix}?q=test"),
                    "/messages"
                )
                .unwrap()
                .path,
                expected
            );
        }
        assert_eq!(
            Endpoint::parse("https://example.com/plan", "/chat/completions")
                .unwrap()
                .path,
            "/plan/chat/completions"
        );
        let route = "/chat/completions";
        let a = Endpoint::parse("https://api.example.com/gateway/v1/?q=test", route).unwrap();
        assert!(a.secure && !a.local());
        assert_eq!(a.port, 443);
        assert_eq!(a.path, "/gateway/v1/chat/completions?q=test");
        let b = Endpoint::parse("http://127.0.0.1:11434", route).unwrap();
        assert!(b.local() && !b.secure);
        assert_eq!(b.port, 11434);
        assert_eq!(b.path, "/v1/chat/completions");
        assert_eq!(
            Endpoint::parse("https://localhost:9443/v1/messages/", "/messages")
                .unwrap()
                .path,
            "/v1/messages"
        );
        assert!(Endpoint::parse("http://localhost.example", route).is_err());
        assert!(Endpoint::parse("http://[::1]", route).unwrap().local());
        assert!(!Endpoint::parse("https://localhost.example", route)
            .unwrap()
            .local());
        for s in [
            "",
            "ftp://localhost",
            "http://",
            "https://a:0",
            "http://localhost@evil",
            "http://[bad]",
            "http://a:70000",
        ] {
            assert!(Endpoint::parse(s, route).is_err());
        }
    }
}
