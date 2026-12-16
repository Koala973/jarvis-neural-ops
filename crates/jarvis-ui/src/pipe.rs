use jarvis_protocol::{DaemonRequest, DaemonResponse, IpcRequestEnvelope, IpcResponseEnvelope};
#[cfg(windows)]
use std::ffi::OsStr;
use std::fmt;
use std::fs;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(windows)]
use std::thread;
use std::time::Duration;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE,
    INVALID_HANDLE_VALUE,
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    OPEN_EXISTING,
};
#[cfg(windows)]
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

/// Upper bound for a single NDJSON IPC response line (16 MiB).
const MAX_IPC_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
#[cfg(windows)]
const PIPE_CONNECT_RETRIES: usize = 10;
#[cfg(windows)]
const PIPE_WAIT_TIMEOUT_MS: u32 = 1500;

#[derive(Debug)]
pub enum PipeError {
    Offline(String),
    TokenMissing(String),
    Io(String),
    Protocol(String),
    DaemonError(String),
}

impl PipeError {
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Offline(_) | Self::TokenMissing(_))
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Offline(_) => "daemon_offline",
            Self::TokenMissing(_) => "token_missing",
            Self::Io(_) => "pipe_io_error",
            Self::Protocol(_) => "protocol_error",
            Self::DaemonError(_) => "daemon_error",
        }
    }
}

impl fmt::Display for PipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline(m)
            | Self::TokenMissing(m)
            | Self::Io(m)
            | Self::Protocol(m)
            | Self::DaemonError(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PipeError {}

/// RAII wrapper around a Win32 `HANDLE`.
#[cfg(windows)]
struct PipeHandle(HANDLE);

#[cfg(windows)]
impl PipeHandle {
    fn open(pipe_name: &str) -> Result<Self, PipeError> {
        let wide = to_wide_null(pipe_name);
        for attempt in 0..PIPE_CONNECT_RETRIES {
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };

            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                return Ok(Self(handle));
            }

            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND {
                return Err(PipeError::Offline(format!(
                    "jarvis-daemon pipe not found ({pipe_name})"
                )));
            }
            if err == ERROR_PIPE_BUSY {
                let waited = unsafe { WaitNamedPipeW(wide.as_ptr(), PIPE_WAIT_TIMEOUT_MS) };
                if waited != 0 {
                    continue;
                }
                if attempt + 1 < PIPE_CONNECT_RETRIES {
                    thread::sleep(Duration::from_millis(80));
                    continue;
                }
                return Err(PipeError::Offline(format!(
                    "jarvis-daemon pipe busy ({pipe_name})"
                )));
            }

            return Err(PipeError::Io(format!(
                "CreateFileW failed on {pipe_name} (win32 error {err})"
            )));
        }

        Err(PipeError::Offline(format!(
            "jarvis-daemon pipe busy after retries ({pipe_name})"
        )))
    }

    fn write_all(&self, mut buf: &[u8]) -> Result<(), PipeError> {
        while !buf.is_empty() {
            let chunk_len = buf.len().min(u32::MAX as usize) as u32;
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    self.0,
                    buf.as_ptr(),
                    chunk_len,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(PipeError::Io(format!(
                    "WriteFile failed on daemon pipe (win32 error {err})"
                )));
            }
            if written == 0 {
                return Err(PipeError::Io(
                    "WriteFile wrote zero bytes to daemon pipe".into(),
                ));
            }
            buf = &buf[written as usize..];
        }
        Ok(())
    }

    fn read_line(&self) -> Result<Vec<u8>, PipeError> {
        let mut out = Vec::with_capacity(4096);
        let mut chunk = [0u8; 4096];

        loop {
            let mut read_bytes: u32 = 0;
            let ok = unsafe {
                ReadFile(
                    self.0,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut read_bytes,
                    std::ptr::null_mut(),
                )
            };

            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE && !out.is_empty() {
                    break;
                }
                return Err(PipeError::Io(format!(
                    "ReadFile failed on daemon pipe (win32 error {err})"
                )));
            }

            if read_bytes == 0 {
                break;
            }

            let slice = &chunk[..read_bytes as usize];
            if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                out.extend_from_slice(&slice[..=pos]);
                break;
            }

            out.extend_from_slice(slice);
            if out.len() > MAX_IPC_RESPONSE_BYTES {
                return Err(PipeError::Protocol(format!(
                    "daemon response exceeded {MAX_IPC_RESPONSE_BYTES} bytes"
                )));
            }
        }

        if out.is_empty() {
            return Err(PipeError::Protocol(
                "daemon closed pipe without sending response".into(),
            ));
        }
        Ok(out)
    }
}

#[cfg(windows)]
impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
pub fn default_token_path() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local_app_data)
            .join("Jarvis")
            .join("ipc.token");
    }
    PathBuf::from("ipc.token")
}

pub fn read_ipc_token(path: &Path) -> Result<String, PipeError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        PipeError::TokenMissing(format!(
            "cannot read daemon IPC token at {}: {e}",
            path.display()
        ))
    })?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PipeError::TokenMissing(format!(
            "daemon IPC token at {} is empty",
            path.display()
        )));
    }
    Ok(trimmed.to_string())
}

pub fn encode_ndjson_request(envelope: &IpcRequestEnvelope) -> Result<Vec<u8>, PipeError> {
    let mut line = serde_json::to_string(envelope)
        .map_err(|e| PipeError::Protocol(format!("serialize IPC request failed: {e}")))?;
    if line.contains('\n') || line.contains('\r') {
        return Err(PipeError::Protocol(
            "serialized NDJSON frame must be single-line".into(),
        ));
    }
    line.push('\n');
    Ok(line.into_bytes())
}

pub fn decode_ndjson_response(raw: &[u8]) -> Result<IpcResponseEnvelope, PipeError> {
    let text = std::str::from_utf8(raw)
        .map_err(|e| PipeError::Protocol(format!("invalid UTF-8 in daemon response: {e}")))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(PipeError::Protocol("empty daemon response frame".into()));
    }
    serde_json::from_str(trimmed)
        .map_err(|e| PipeError::Protocol(format!("invalid IPC response JSON: {e}")))
}

/// Thread-safe Named Pipe client for synchronous NDJSON roundtrips with `jarvis-daemon`.
pub struct NamedPipeClient {
    pipe_name: String,
    token_path: PathBuf,
    seq: AtomicU64,
}

impl NamedPipeClient {
    pub fn new(pipe_name: impl Into<String>, token_path: PathBuf) -> Self {
        Self {
            pipe_name: pipe_name.into(),
            token_path,
            seq: AtomicU64::new(1),
        }
    }

    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// Lightweight non-intrusive availability probe (does not consume a daemon accept slot).
    #[cfg(not(windows))]
    pub fn is_available(&self) -> bool {
        PipeHandle::open(&self.pipe_name).is_ok()
    }
    #[cfg(windows)]
    pub fn is_available(&self) -> bool {
        let wide = to_wide_null(&self.pipe_name);
        let ok = unsafe { WaitNamedPipeW(wide.as_ptr(), 15) };
        if ok != 0 {
            return true;
        }
        let err = unsafe { GetLastError() };
        err != ERROR_FILE_NOT_FOUND
    }

    pub fn send(&self, request: DaemonRequest) -> Result<DaemonResponse, PipeError> {
        let token = read_ipc_token(&self.token_path)?;
        let id = format!(
            "ui-{}-{}",
            std::process::id(),
            self.seq.fetch_add(1, Ordering::Relaxed)
        );
        let mut envelope = IpcRequestEnvelope { id, token, request };
        match self.exchange(&envelope) {
            Err(PipeError::DaemonError(reason)) if reason == "authentication failed" => {
                // Only explicit rejection guarantees the request was never executed.
                envelope.token = read_ipc_token(&self.token_path)?;
                self.exchange(&envelope)
            }
            result => result,
        }
    }

    fn exchange(&self, envelope: &IpcRequestEnvelope) -> Result<DaemonResponse, PipeError> {
        let id = &envelope.id;
        let frame = encode_ndjson_request(envelope)?;
        let handle = PipeHandle::open(&self.pipe_name)?;
        handle.write_all(&frame)?;
        let response_bytes = handle.read_line()?;
        let response_env = decode_ndjson_response(&response_bytes)?;

        if &response_env.id != id {
            return Err(PipeError::Protocol(format!(
                "IPC response id mismatch: expected {id}, got {}",
                response_env.id
            )));
        }

        if !response_env.ok {
            return Err(PipeError::DaemonError(
                response_env
                    .error
                    .unwrap_or_else(|| "daemon returned unsuccessful status".into()),
            ));
        }

        response_env
            .response
            .ok_or_else(|| PipeError::Protocol("daemon response missing payload".into()))
    }
}

#[cfg(not(windows))]
#[path = "../../jarvis-platform-win/src/socket_path.rs"]
mod socket_path;
#[cfg(not(windows))]
pub fn default_token_path() -> PathBuf {
    socket_path::data_dir()
        .unwrap_or_default()
        .join("ipc.token")
}
#[cfg(not(windows))]
struct PipeHandle(std::os::unix::net::UnixStream);
#[cfg(not(windows))]
impl PipeHandle {
    fn open(name: &str) -> Result<Self, PipeError> {
        let s = socket_path::connect(name).map_err(|e| PipeError::Offline(e.to_string()))?;
        s.set_read_timeout(Some(Duration::from_secs(300)))
            .and_then(|_| s.set_write_timeout(Some(Duration::from_secs(10))))
            .map_err(|e| PipeError::Io(e.to_string()))?;
        Ok(Self(s))
    }
    fn write_all(&self, b: &[u8]) -> Result<(), PipeError> {
        use std::io::Write;
        (&self.0)
            .write_all(b)
            .map_err(|e| PipeError::Io(e.to_string()))
    }
    fn read_line(&self) -> Result<Vec<u8>, PipeError> {
        use std::io::{BufRead, BufReader, Read};
        let mut v = vec![];
        BufReader::new(&self.0)
            .take(MAX_IPC_RESPONSE_BYTES as u64 + 1)
            .read_until(10, &mut v)
            .map_err(|e| PipeError::Io(e.to_string()))?;
        if v.pop() != Some(10) {
            return Err(PipeError::Protocol("invalid frame".into()));
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_protocol::JarvisConfig;
    use std::time::{SystemTime, UNIX_EPOCH};
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED;
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX};
    #[cfg(windows)]
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    #[test]
    fn ndjson_encode_and_decode_roundtrip() {
        let env = IpcRequestEnvelope {
            id: "ui-1".into(),
            token: "tok-abc".into(),
            request: DaemonRequest::UpdateConfig(JarvisConfig::default()),
        };
        let bytes = encode_ndjson_request(&env).expect("encode request");
        assert!(bytes.ends_with(b"\n"));
        assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 1);

        let resp = IpcResponseEnvelope::success(
            "ui-1",
            DaemonResponse::Pong {
                timestamp_ms: 1700000000000,
            },
        );
        let mut resp_bytes = serde_json::to_vec(&resp).expect("serialize response");
        resp_bytes.extend_from_slice(b"\r\n");
        let decoded = decode_ndjson_response(&resp_bytes).expect("decode response");
        assert_eq!(decoded, resp);
    }

    #[test]
    fn read_ipc_token_trims_and_rejects_empty() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("jarvis-ui-token-{nonce}.token"));
        fs::write(&path, "  secret-token-42 \r\n").expect("write token");
        assert_eq!(read_ipc_token(&path).unwrap(), "secret-token-42");

        fs::write(&path, "   \r\n").expect("write empty token");
        let err = read_ipc_token(&path).unwrap_err();
        assert!(matches!(err, PipeError::TokenMissing(_)));

        let _ = fs::remove_file(&path);
    }

    #[test]
    #[cfg(windows)]
    fn real_windows_named_pipe_roundtrip() {
        roundtrip(false);
    }

    #[test]
    #[cfg(windows)]
    fn retries_after_daemon_token_rotation() {
        roundtrip(true);
    }

    #[cfg(windows)]
    fn roundtrip(rotate: bool) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let pipe_name = format!(r"\\.\pipe\jarvis-ui-test-{}-{nonce}", std::process::id());
        let token_path = std::env::temp_dir().join(format!("jarvis-pipe-tok-{nonce}.token"));
        fs::write(&token_path, "pipe-test-token\n").expect("write token file");

        let server_pipe = pipe_name.clone();
        let wide_server = to_wide_null(&server_pipe);
        let raw_server = unsafe {
            CreateNamedPipeW(
                wide_server.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                8192,
                8192,
                1000,
                std::ptr::null(),
            )
        };
        assert!(
            raw_server != INVALID_HANDLE_VALUE && !raw_server.is_null(),
            "CreateNamedPipeW failed"
        );
        let server_handle_addr = raw_server as usize;

        let path = token_path.clone();
        let server_thread = thread::spawn(move || {
            let h = server_handle_addr as HANDLE;
            for attempt in 0..=usize::from(rotate) {
                let connected = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
                if connected == 0 {
                    let err = unsafe { GetLastError() };
                    assert_eq!(err, ERROR_PIPE_CONNECTED, "ConnectNamedPipe failed: {err}");
                }

                let mut buf = [0u8; 4096];
                let mut n: u32 = 0;
                let ok = unsafe {
                    ReadFile(
                        h,
                        buf.as_mut_ptr(),
                        buf.len() as u32,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                };
                assert_ne!(ok, 0, "server ReadFile failed");
                let req_text = std::str::from_utf8(&buf[..n as usize]).unwrap().trim();
                let req_env: IpcRequestEnvelope = serde_json::from_str(req_text).unwrap();
                assert_eq!(
                    req_env.token,
                    if attempt == 0 {
                        "pipe-test-token"
                    } else {
                        "rotated-token"
                    }
                );
                assert_eq!(req_env.request, DaemonRequest::Ping);

                let resp_env = if rotate && attempt == 0 {
                    fs::write(&path, "rotated-token").unwrap();
                    IpcResponseEnvelope::failure(req_env.id, "authentication failed")
                } else {
                    IpcResponseEnvelope::success(
                        req_env.id,
                        DaemonResponse::Pong {
                            timestamp_ms: 424242,
                        },
                    )
                };
                let mut out = serde_json::to_vec(&resp_env).unwrap();
                out.push(b'\n');
                let mut written: u32 = 0;
                let wok = unsafe {
                    WriteFile(
                        h,
                        out.as_ptr(),
                        out.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    )
                };
                assert_ne!(wok, 0, "server WriteFile failed");
                unsafe {
                    FlushFileBuffers(h);
                    DisconnectNamedPipe(h);
                }
            }
            unsafe {
                CloseHandle(h);
            }
        });

        let client = NamedPipeClient::new(pipe_name, token_path.clone());
        assert!(client.is_available());
        let resp = client
            .send(DaemonRequest::Ping)
            .expect("named pipe roundtrip failed");
        assert_eq!(
            resp,
            DaemonResponse::Pong {
                timestamp_ms: 424242
            }
        );

        server_thread.join().expect("server thread panicked");
        let _ = fs::remove_file(&token_path);
    }
}

#[cfg(all(test, not(windows)))]
#[test]
fn unix_retries_only_after_token_rejection() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
    };
    let name = format!("jarvis-ui-{}-{}", std::process::id(), "x".repeat(110));
    let path = socket_path::normalize_pipe_name(&name).unwrap();
    let token = PathBuf::from(&path).with_extension("token");
    fs::write(&token, "old").unwrap();
    let listener = UnixListener::bind(&path).unwrap();
    let client = NamedPipeClient::new(name, token.clone());
    std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            for expected in ["old", "new"] {
                let (mut s, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&s).read_line(&mut line).unwrap();
                let req: IpcRequestEnvelope = serde_json::from_str(&line).unwrap();
                assert_eq!(req.token, expected);
                let res = if expected == "old" {
                    fs::write(&token, "new").unwrap();
                    IpcResponseEnvelope::failure(req.id, "authentication failed")
                } else {
                    IpcResponseEnvelope::success(req.id, DaemonResponse::Pong { timestamp_ms: 42 })
                };
                writeln!(s, "{}", serde_json::to_string(&res).unwrap()).unwrap();
            }
        });
        assert_eq!(
            client.send(DaemonRequest::Ping).unwrap(),
            DaemonResponse::Pong { timestamp_ms: 42 }
        );
        server.join().unwrap();
    });
    fs::remove_file(path).unwrap();
    fs::remove_file(token).unwrap();
}

#[cfg(all(test, not(windows)))]
#[test]
fn unix_is_available_probe_connects_cleanly() {
    use std::os::unix::net::UnixListener;
    let name = format!("jarvis-ui-avail-{}", std::process::id());
    let path = socket_path::normalize_pipe_name(&name).unwrap();
    if let Some(parent) = Path::new(&path).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let token = PathBuf::from(&path).with_extension("token");
    let client = NamedPipeClient::new(name, token);
    assert!(!client.is_available());
    let listener = UnixListener::bind(&path).unwrap();
    assert!(client.is_available());
    drop(listener);
    fs::remove_file(path).unwrap();
}
