#[cfg(not(windows))]
#[path = "../../jarvis-ai/src/curl.rs"]
mod curl;
#[cfg(not(windows))]
pub(crate) use curl::Frame;
#[cfg(windows)]
#[path = "../../jarvis-ai/src/win_response.rs"]
mod win_response;
use crate::Error;
#[cfg(windows)]
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
#[cfg(windows)]
pub(crate) use win_response::Frame;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp::*;

pub struct Endpoint {
    host: String,
    port: u16,
    secure: bool,
    path: String,
}

impl Endpoint {
    pub fn parse(base: &str) -> Result<Self, Error> {
        let route = "/messages";
        let invalid = || Error::Invalid;
        let base = base.trim();
        if base.contains(['#', '\\']) || base.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(invalid());
        }
        let (scheme, rest) = base.split_once("://").ok_or_else(invalid)?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return Err(invalid()),
        };
        let (rest, query) = rest.split_at(rest.find('?').unwrap_or(rest.len()));
        let (authority, prefix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, suffix) = if authority.starts_with('[') {
            let (ip, suffix) = authority.split_at(authority.find(']').ok_or_else(invalid)? + 1);
            ip[1..ip.len() - 1]
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| invalid())?;
            (ip, suffix)
        } else {
            let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            {
                return Err(invalid());
            }
            (host, suffix)
        };
        let port = if suffix.is_empty() {
            if secure {
                443
            } else {
                80
            }
        } else {
            suffix
                .strip_prefix(':')
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|&p| p > 0)
                .ok_or_else(invalid)?
        };
        let prefix = prefix.trim_end_matches('/');
        let path = if prefix.ends_with(route) {
            format!("{prefix}{query}")
        } else if !prefix.ends_with("/v1") {
            format!("{prefix}/v1{route}{query}")
        } else {
            format!("{prefix}{route}{query}")
        };
        if !secure && !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
            return Err(invalid());
        }
        Ok(Self {
            host: host.to_ascii_lowercase(),
            port,
            secure,
            path,
        })
    }

    pub fn local(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
    }

    #[cfg(not(windows))]
    fn post(
        &self,
        headers: &[(&str, &str)],
        body: &[u8],
        stream: bool,
        emit: impl FnMut(Frame<'_>) -> crate::Result<()>,
    ) -> Result<Option<Vec<u8>>, Error> {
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
            stream,
        }
        .send(|_| Error::Upstream, || Ok(()), emit)
    }
    #[cfg(windows)]
    fn post(
        &self,
        headers: &[(&str, &str)],
        body: &[u8],
        stream: bool,
        emit: impl FnMut(Frame<'_>) -> crate::Result<()>,
    ) -> Result<Option<Vec<u8>>, Error> {
        let len = u32::try_from(body.len()).map_err(|_| Error::Invalid)?;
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
                    return Err(Error::Invalid);
                }
                let line = wide(&format!("{name}: {value}\r\n"));
                check(WinHttpAddRequestHeaders(
                    req.0,
                    line.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD,
                ))?;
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
                return Err(Error::Upstream);
            }
            win_response::read_body(
                req.0,
                stream,
                check,
                || Error::Upstream,
                || Error::Upstream,
                emit,
            )
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
#[cfg(windows)]
fn check(ok: i32) -> Result<(), Error> {
    if ok == 0 {
        return Err(Error::Upstream);
    }
    Ok(())
}

#[cfg(windows)]
struct Handle(*mut c_void);
#[cfg(windows)]
impl Handle {
    fn new(ptr: *mut c_void) -> Result<Self, Error> {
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

impl Endpoint {
    pub fn forward(
        &self,
        key: &str,
        body: &serde_json::Value,
        emit: impl FnMut(Frame<'_>) -> crate::Result<()>,
    ) -> crate::Result<Option<(serde_json::Value, u64)>> {
        let bytes = body.to_string();
        let Some(response) = self.post(
            &[
                ("Content-Type", "application/json"),
                ("anthropic-version", "2023-06-01"),
                ("x-api-key", key),
            ],
            bytes.as_bytes(),
            body["stream"] == true,
            emit,
        )?
        else {
            return Ok(None);
        };
        let v: serde_json::Value =
            serde_json::from_slice(&response).map_err(|_| Error::Upstream)?;
        let u = &v["usage"];
        let cost = u["input_tokens"]
            .as_u64()
            .zip(u["output_tokens"].as_u64())
            .map(|(a, b)| a.saturating_add(b))
            .filter(|n| *n > 0)
            .unwrap_or_else(|| (bytes.len() + response.len()).div_ceil(3) as u64);
        Ok(Some((v, cost)))
    }
}
