use crate::VoiceError;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Networking::WinHttp::*;

type Raw = *mut c_void;
struct Handle(Raw);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn check(ok: i32) -> Result<(), VoiceError> {
    if ok == 0 {
        Err(VoiceError::Http(
            std::io::Error::last_os_error().to_string(),
        ))
    } else {
        Ok(())
    }
}
fn handle(raw: Raw) -> Result<Handle, VoiceError> {
    check(i32::from(!raw.is_null()))?;
    Ok(Handle(raw))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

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
    let path = wide(&format!("{prefix}/{route}"));
    let host = wide(&origin.host);
    let flags = if origin.secure {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let proxy = if origin.local() {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let headers = wide(&format!(
        "Authorization: Bearer {key}\r\nContent-Type: {content_type}\r\n"
    ));
    let len = u32::try_from(body.len()).map_err(|_| VoiceError::Invalid("语音请求过大".into()))?;
    // Synchronous WinHTTP: URL slices, request body and handles live through the final read.
    unsafe {
        let session = handle(WinHttpOpen(
            wide("JarvisVoice/1").as_ptr(),
            proxy,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 5000, 10000, 30000, 60000))?;
        let connection = handle(WinHttpConnect(session.0, host.as_ptr(), origin.port, 0))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            wide("POST").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        // Never forward credentials or recordings to a redirect target.
        let disable = WINHTTP_DISABLE_REDIRECTS;
        check(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        ))?;
        check(WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            u32::MAX,
            body.as_ptr().cast(),
            len,
            len,
            0,
        ))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        let mut status = 0u32;
        let mut size = 4;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            null_mut(),
        ))?;
        if !(200..300).contains(&status) {
            return Err(VoiceError::Http(format!("语音服务返回 HTTP {status}")));
        }
        let mut response = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            check(WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                break;
            }
            if response.len() + n as usize > 32 * 1024 * 1024 {
                return Err(VoiceError::Http("语音响应过大".into()));
            }
            response.extend_from_slice(&buf[..n as usize]);
        }
        Ok(response)
    }
}
