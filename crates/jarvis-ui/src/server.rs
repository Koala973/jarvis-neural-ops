use crate::pipe::{NamedPipeClient, PipeError};
use jarvis_protocol::{DaemonRequest, DaemonResponse, PROTOCOL_VERSION};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

const MAX_HTTP_CLIENTS: usize = 32;
const MAX_LINE_BYTES: usize = 8192;
const CSP:&str="default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' https://api.open-meteo.com https://geocoding-api.open-meteo.com; frame-src 'self'; frame-ancestors 'self'; object-src 'none'; base-uri 'self'";

const MAX_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_COUNT: usize = 64;
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(30);
const WINDOW_CLOSE_GRACE: Duration = Duration::from_millis(2500);

pub trait RpcForwarder: Send + Sync {
    fn forward(&self, request: DaemonRequest) -> Result<DaemonResponse, PipeError>;
    fn is_daemon_reachable(&self) -> bool;
    fn pipe_name(&self) -> &str;
}

impl RpcForwarder for NamedPipeClient {
    fn forward(&self, request: DaemonRequest) -> Result<DaemonResponse, PipeError> {
        self.send(request)
    }

    fn is_daemon_reachable(&self) -> bool {
        self.is_available()
    }

    fn pipe_name(&self) -> &str {
        NamedPipeClient::pipe_name(self)
    }
}

#[derive(Serialize)]
struct HealthResponse<'a> {
    ok: bool,
    ui_version: &'a str,
    protocol_version: &'a str,
    daemon_pipe: &'a str,
    daemon_reachable: bool,
    platform: &'a str,
}

#[derive(Serialize)]
struct SessionResponse<'a> {
    token: &'a str,
    protocol_version: &'a str,
}

#[derive(Serialize)]
struct ErrorResponse<'a> {
    error: String,
    code: &'a str,
}

pub struct ServerState {
    pub dist_dir: Option<PathBuf>,
    session_token: String,
    cookie_secret: String,
    boot_nonce: String,
    boot_used: AtomicBool,
    active: AtomicUsize,
    auto_exit_on_close: AtomicBool,
    close_requested_at: Mutex<Option<Instant>>,
    pub bound_port: u16,
    pub forwarder: Arc<dyn RpcForwarder>,
}

pub struct UiServer {
    listener: TcpListener,
    addr: SocketAddr,
    state: Arc<ServerState>,
}

impl UiServer {
    pub fn bind(
        port: u16,
        dist_dir: Option<PathBuf>,
        forwarder: Arc<dyn RpcForwarder>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let addr = listener.local_addr()?;
        let state = Arc::new(ServerState {
            dist_dir,
            session_token: generate_secret()?,
            cookie_secret: generate_secret()?,
            boot_nonce: generate_secret()?,
            boot_used: AtomicBool::new(false),
            active: AtomicUsize::new(0),
            auto_exit_on_close: AtomicBool::new(false),
            close_requested_at: Mutex::new(None),
            bound_port: addr.port(),
            forwarder,
        });
        Ok(Self {
            listener,
            addr,
            state,
        })
    }

    #[cfg(test)]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn boot_url(&self) -> String {
        format!("{}/?boot={}", self.url(), self.state.boot_nonce)
    }

    #[cfg(test)]
    pub fn session_token(&self) -> &str {
        &self.state.session_token
    }

    pub fn set_auto_exit_on_close(&self, enabled: bool) {
        self.state
            .auto_exit_on_close
            .store(enabled, Ordering::Release);
    }

    pub fn serve_forever(self) -> io::Result<()> {
        self.listener.set_nonblocking(true)?;
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if self
                        .state
                        .active
                        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                            (n < MAX_HTTP_CLIENTS).then_some(n + 1)
                        })
                        .is_err()
                    {
                        continue;
                    }
                    let slot = HttpSlot(Arc::clone(&self.state));
                    thread::Builder::new().spawn(move || {
                        let _ = handle_connection(stream, &slot.0);
                    })?;
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    if self
                        .state
                        .should_exit_after_window_close(WINDOW_CLOSE_GRACE)
                    {
                        self.state.finalize_window_close();
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(80));
                }
                Err(err) => {
                    eprintln!("jarvis-ui accept error: {err}");
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
    }
}

struct HttpSlot(Arc<ServerState>);

impl Drop for HttpSlot {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Release);
    }
}

#[cfg(windows)]
fn generate_secret() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!(
            "BCryptGenRandom: NTSTATUS {status:#010x}"
        )));
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl ServerState {
    fn clear_pending_close(&self) {
        *self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn mark_window_closed(&self) {
        *self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn should_exit_after_window_close(&self, grace: Duration) -> bool {
        if !self.auto_exit_on_close.load(Ordering::Acquire) {
            return false;
        }
        let guard = self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.is_some_and(|at| at.elapsed() >= grace)
    }

    fn should_shutdown_daemon_on_close(&self) -> bool {
        matches!(self.forwarder.forward(DaemonRequest::GetConfig),
            Ok(DaemonResponse::Config(cfg)) if !cfg.close_to_tray)
            && matches!(self.forwarder.forward(DaemonRequest::GetGameState),
                Ok(DaemonResponse::GameState(gs)) if gs.active_session.is_none())
    }

    fn finalize_window_close(&self) {
        if self.should_shutdown_daemon_on_close() {
            let _ = self.forwarder.forward(DaemonRequest::ShutdownDaemon);
        }
    }

    fn cookie_name(&self) -> String {
        format!("jarvis_session_{}", self.bound_port)
    }

    fn valid_cookie(&self, req: &ParsedRequest) -> bool {
        req.headers.get("cookie").is_some_and(|cookie| {
            let name = self.cookie_name();
            cookie
                .split(';')
                .filter_map(|pair| pair.trim().split_once('='))
                .any(|(key, value)| {
                    key == name && constant_time_eq(value.as_bytes(), self.cookie_secret.as_bytes())
                })
        })
    }

    fn valid_boot(&self, req: &ParsedRequest) -> bool {
        req.method == "GET"
            && req.target.split_once('?').is_some_and(|(_, query)| {
                query
                    .split('&')
                    .filter_map(|p| p.strip_prefix("boot="))
                    .any(|value| constant_time_eq(value.as_bytes(), self.boot_nonce.as_bytes()))
            })
            && !self.boot_used.load(Ordering::Acquire)
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    diff == 0
}

pub fn is_allowed_loopback_host(host: &str, bound_port: u16) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    let expected_v4 = format!("127.0.0.1:{bound_port}");
    let expected_lh = format!("localhost:{bound_port}");
    let expected_v6 = format!("[::1]:{bound_port}");
    matches!(lower.as_str(), "127.0.0.1" | "localhost" | "[::1]")
        || lower == expected_v4
        || lower == expected_lh
        || lower == expected_v6
}

pub fn is_allowed_origin(origin: &str, bound_port: u16) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    lower == format!("http://127.0.0.1:{bound_port}")
        || lower == format!("http://localhost:{bound_port}")
        || (bound_port == 80 && (lower == "http://127.0.0.1" || lower == "http://localhost"))
}

pub fn is_allowed_sec_fetch_site(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "same-origin")
}

pub fn content_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub fn inject_session_meta(html: &str, token: &str) -> String {
    let meta = format!(r#"<meta name="jarvis-session-token" content="{token}" />"#);
    if let Some(pos) = html.find("</head>") {
        let mut out = String::with_capacity(html.len() + meta.len() + 2);
        out.push_str(&html[..pos]);
        out.push_str(&meta);
        out.push('\n');
        out.push_str(&html[pos..]);
        out
    } else {
        format!("{meta}\n{html}")
    }
}

pub fn resolve_safe_static_path(dist_dir: &Path, raw_target: &str) -> Option<PathBuf> {
    let path_only = raw_target.split('?').next().unwrap_or("/");
    if path_only.contains('\\') || path_only.contains('\0') {
        return None;
    }

    let trimmed = path_only.trim_start_matches('/');
    let rel = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };

    let rel_path = Path::new(rel);
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return None,
        }
    }

    let canonical_root = fs::canonicalize(dist_dir).ok()?;
    let candidate = canonical_root.join(rel_path);
    if candidate.is_file() {
        let canonical_file = fs::canonicalize(&candidate).ok()?;
        if canonical_file.starts_with(&canonical_root) {
            return Some(canonical_file);
        }
        return None;
    }

    // SPA fallback for extensionless routes (e.g. /cleaner, /settings)
    if rel_path.extension().is_none() {
        let fallback = canonical_root.join("index.html");
        if fallback.is_file() {
            let canonical_fallback = fs::canonicalize(&fallback).ok()?;
            if canonical_fallback.starts_with(&canonical_root) {
                return Some(canonical_fallback);
            }
        }
    }

    None
}

struct ParsedRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

type HttpError = (u16, &'static str);

fn read_bounded_line(reader: &mut impl BufRead, oversized: HttpError) -> Result<String, HttpError> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_LINE_BYTES + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| (400, "Bad Request"))?;
    if bytes.len() > MAX_LINE_BYTES {
        return Err(oversized);
    }
    if !bytes.is_empty() && !bytes.ends_with(b"\r\n") {
        return Err((400, "Bad Request"));
    }
    String::from_utf8(bytes).map_err(|_| (400, "Bad Request"))
}

fn read_http_request(stream: &mut TcpStream) -> Result<Option<ParsedRequest>, HttpError> {
    let mut reader = BufReader::new(stream);
    let req_line = read_bounded_line(&mut reader, (414, "URI Too Long"))?;
    if req_line.is_empty() {
        return Ok(None);
    }

    let mut parts = req_line.trim_end_matches(['\r', '\n']).split_whitespace();
    let method = parts.next().ok_or((400, "Bad Request"))?.to_string();
    let target = parts.next().ok_or((400, "Bad Request"))?.to_string();
    let version = parts.next().ok_or((400, "Bad Request"))?;
    if !version.starts_with("HTTP/1.") {
        return Err((400, "Bad Request"));
    }

    let mut headers = HashMap::new();
    loop {
        let too_large = (431, "Request Header Fields Too Large");
        let line = read_bounded_line(&mut reader, too_large)?;
        if line == "\r\n" {
            break;
        }
        if headers.len() >= MAX_HEADER_COUNT {
            return Err(too_large);
        }
        let (k, v) = line.split_once(':').ok_or((400, "Bad Request"))?;
        let key = k.trim().to_ascii_lowercase();
        if key == "transfer-encoding" || headers.insert(key, v.trim().to_string()).is_some() {
            return Err((400, "Bad Request"));
        }
    }

    let content_len = match headers.get("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| (400, "Bad Request"))?,
        None => 0,
    };

    if content_len > MAX_REQUEST_BODY_BYTES {
        return Err((413, "Payload Too Large"));
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| (400, "Bad Request"))?;
    }

    Ok(Some(ParsedRequest {
        method,
        target,
        headers,
        body,
    }))
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
    cookie: Option<String>,
) -> io::Result<()> {
    let cookie = cookie
        .map(|value| format!("Set-Cookie: {value}; HttpOnly; SameSite=Strict; Path=/\r\n"))
        .unwrap_or_default();
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: SAMEORIGIN\r\n\
         Content-Security-Policy: {CSP}\r\n\
         Referrer-Policy: no-referrer\r\n\
         {cookie}Connection: close\r\n\
         \r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head_only && !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn write_json<T: Serialize>(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    payload: &T,
    head_only: bool,
) -> io::Result<()> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    write_response(
        stream,
        status,
        reason,
        "application/json; charset=utf-8",
        &body,
        head_only,
        None,
    )
}

fn write_error(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    code: &'static str,
    message: impl Into<String>,
) -> io::Result<()> {
    let payload = ErrorResponse {
        error: message.into(),
        code,
    };
    write_json(stream, status, reason, &payload, false)
}

fn validate_same_origin(headers: &HashMap<String, String>, bound_port: u16) -> Result<(), String> {
    if !headers.contains_key("origin") && !headers.contains_key("sec-fetch-site") {
        return Err("missing same-origin evidence".into());
    }
    if let Some(origin) = headers.get("origin") {
        if !headers
            .get("host")
            .is_some_and(|host| origin.eq_ignore_ascii_case(&format!("http://{host}")))
        {
            return Err("origin does not match host".into());
        }
        if !is_allowed_origin(origin, bound_port) {
            return Err(format!("cross-origin request blocked: {origin}"));
        }
    }
    if let Some(site) = headers.get("sec-fetch-site") {
        if !is_allowed_sec_fetch_site(site) {
            return Err(format!("cross-site fetch blocked: {site}"));
        }
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, state: &ServerState) -> io::Result<()> {
    let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));

    let req = match read_http_request(&mut stream) {
        Ok(Some(r)) => r,
        Ok(None) => return Ok(()),
        Err((status, reason)) => {
            return write_error(&mut stream, status, reason, "bad_request", reason);
        }
    };

    // 1. Strict loopback Host validation on every route to defeat DNS rebinding.
    match req.headers.get("host") {
        Some(host) if is_allowed_loopback_host(host, state.bound_port) => {}
        _ => {
            return write_error(
                &mut stream,
                403,
                "Forbidden",
                "invalid_host",
                "Host header must target loopback 127.0.0.1 or localhost",
            );
        }
    }

    let path_only = req.target.split('?').next().unwrap_or("/");
    let head_only = req.method.eq_ignore_ascii_case("HEAD");

    // 2. API routes
    if path_only == "/api/health" {
        if !req.method.eq_ignore_ascii_case("GET") && !head_only {
            return write_error(
                &mut stream,
                405,
                "Method Not Allowed",
                "method_not_allowed",
                "GET or HEAD required",
            );
        }
        let health = HealthResponse {
            ok: true,
            ui_version: env!("CARGO_PKG_VERSION"),
            protocol_version: PROTOCOL_VERSION,
            daemon_pipe: state.forwarder.pipe_name(),
            daemon_reachable: state.forwarder.is_daemon_reachable(),
            platform: std::env::consts::OS,
        };
        return write_json(&mut stream, 200, "OK", &health, head_only);
    }

    if path_only == "/api/session" {
        if !req.method.eq_ignore_ascii_case("GET") && !head_only {
            return write_error(
                &mut stream,
                405,
                "Method Not Allowed",
                "method_not_allowed",
                "GET or HEAD required",
            );
        }
        if !state.valid_cookie(&req) {
            return write_error(
                &mut stream,
                401,
                "Unauthorized",
                "invalid_session",
                "Missing or invalid session cookie",
            );
        }
        if let Err(reason) = validate_same_origin(&req.headers, state.bound_port) {
            return write_error(&mut stream, 403, "Forbidden", "cross_origin", reason);
        }
        state.clear_pending_close();
        let session = SessionResponse {
            token: &state.session_token,
            protocol_version: PROTOCOL_VERSION,
        };
        return write_json(&mut stream, 200, "OK", &session, head_only);
    }

    if path_only == "/api/window-closed" {
        if !req.method.eq_ignore_ascii_case("POST") {
            return write_error(
                &mut stream,
                405,
                "Method Not Allowed",
                "method_not_allowed",
                "POST required",
            );
        }
        if let Err(reason) = validate_same_origin(&req.headers, state.bound_port) {
            return write_error(&mut stream, 403, "Forbidden", "cross_origin", reason);
        }
        if !state.valid_cookie(&req) {
            return write_error(
                &mut stream,
                401,
                "Unauthorized",
                "invalid_session",
                "Missing or invalid session cookie",
            );
        }
        state.mark_window_closed();
        return write_response(
            &mut stream,
            204,
            "No Content",
            "text/plain; charset=utf-8",
            &[],
            false,
            None,
        );
    }

    if path_only == "/api/rpc" {
        if !req.method.eq_ignore_ascii_case("POST") {
            return write_error(
                &mut stream,
                405,
                "Method Not Allowed",
                "method_not_allowed",
                "POST required",
            );
        }
        if let Err(reason) = validate_same_origin(&req.headers, state.bound_port) {
            return write_error(&mut stream, 403, "Forbidden", "cross_origin", reason);
        }
        if !state.valid_cookie(&req) {
            return write_error(
                &mut stream,
                401,
                "Unauthorized",
                "invalid_session",
                "Missing or invalid session cookie",
            );
        }
        let provided_token = req
            .headers
            .get("x-jarvis-token")
            .map(|s| s.trim())
            .unwrap_or("");
        if !constant_time_eq(provided_token.as_bytes(), state.session_token.as_bytes()) {
            return write_error(
                &mut stream,
                401,
                "Unauthorized",
                "invalid_session_token",
                "Missing or invalid X-Jarvis-Token header",
            );
        }
        state.clear_pending_close();

        let daemon_req: DaemonRequest = match serde_json::from_slice(&req.body) {
            Ok(parsed) => parsed,
            Err(err) => {
                return write_error(
                    &mut stream,
                    400,
                    "Bad Request",
                    "invalid_rpc_payload",
                    format!("invalid DaemonRequest JSON: {err}"),
                );
            }
        };

        return match state.forwarder.forward(daemon_req) {
            Ok(daemon_resp) => write_json(&mut stream, 200, "OK", &daemon_resp, false),
            Err(pipe_err) => {
                let (status, reason) = if pipe_err.is_offline() {
                    (503, "Service Unavailable")
                } else {
                    (502, "Bad Gateway")
                };
                write_error(
                    &mut stream,
                    status,
                    reason,
                    pipe_err.code(),
                    pipe_err.to_string(),
                )
            }
        };
    }

    // 3. Static asset serving for frontend/dist
    if !req.method.eq_ignore_ascii_case("GET") && !head_only {
        return write_error(
            &mut stream,
            405,
            "Method Not Allowed",
            "method_not_allowed",
            "GET or HEAD required for static assets",
        );
    }

    if path_only == "/" && !state.valid_cookie(&req) && !state.valid_boot(&req) {
        return write_error(
            &mut stream,
            401,
            "Unauthorized",
            "invalid_session",
            "Open Jarvis from the desktop launcher",
        );
    }
    let Some(dist_dir) = &state.dist_dir else {
        let msg = "frontend/dist not found. Run `npm run build` in frontend/ first.";
        return write_response(
            &mut stream,
            404,
            "Not Found",
            "text/plain; charset=utf-8",
            msg.as_bytes(),
            head_only,
            None,
        );
    };

    let Some(file_path) = resolve_safe_static_path(dist_dir, &req.target) else {
        return write_error(
            &mut stream,
            404,
            "Not Found",
            "asset_not_found",
            format!("static asset not found: {path_only}"),
        );
    };

    let content_type = content_type_for_path(&file_path);
    let raw_bytes = match fs::read(&file_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            return write_error(
                &mut stream,
                500,
                "Internal Server Error",
                "asset_read_error",
                format!("failed to read static asset: {err}"),
            );
        }
    };

    if file_path.file_name().and_then(|n| n.to_str()) == Some("index.html") {
        let redeem = state.valid_boot(&req) && !state.boot_used.swap(true, Ordering::AcqRel);
        if !redeem && !state.valid_cookie(&req) {
            return write_error(
                &mut stream,
                401,
                "Unauthorized",
                "invalid_session",
                "Open Jarvis from the desktop launcher",
            );
        }
        state.clear_pending_close();
        if let Ok(html) = String::from_utf8(raw_bytes.clone()) {
            let injected = inject_session_meta(&html, &state.session_token);
            return write_response(
                &mut stream,
                200,
                "OK",
                content_type,
                injected.as_bytes(),
                head_only,
                redeem.then(|| format!("{}={}", state.cookie_name(), state.cookie_secret)),
            );
        }
    }

    write_response(
        &mut stream,
        200,
        "OK",
        content_type,
        &raw_bytes,
        head_only,
        None,
    )
}

#[cfg(not(windows))]
fn generate_secret() -> io::Result<String> {
    let mut b = [0u8; 32];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_protocol::DAEMON_PIPE_NAME;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct MockForwarder {
        online: bool,
    }

    impl RpcForwarder for MockForwarder {
        fn forward(&self, request: DaemonRequest) -> Result<DaemonResponse, PipeError> {
            if !self.online {
                return Err(PipeError::Offline("mock daemon offline".into()));
            }
            match request {
                DaemonRequest::Ping => Ok(DaemonResponse::Pong {
                    timestamp_ms: 999888,
                }),
                DaemonRequest::GetConfig => Ok(DaemonResponse::Config(Default::default())),
                _ => Ok(DaemonResponse::Ack {
                    message: "mock ok".into(),
                }),
            }
        }

        fn is_daemon_reachable(&self) -> bool {
            self.online
        }

        fn pipe_name(&self) -> &str {
            DAEMON_PIPE_NAME
        }
    }

    fn send_raw_http(addr: SocketAddr, raw: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(addr).expect("connect test server");
        s.write_all(raw.as_bytes()).expect("write request");
        let mut resp = String::new();
        s.read_to_string(&mut resp).expect("read response");
        let (head, body) = resp.split_once("\r\n\r\n").expect("valid HTTP response");
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, head.to_string(), body.to_string())
    }

    fn start_test_server(
        online: bool,
        dist: Option<PathBuf>,
    ) -> (SocketAddr, String, String, String) {
        let server = UiServer::bind(0, dist, Arc::new(MockForwarder { online })).unwrap();
        let addr = server.addr();
        let token = server.session_token().to_string();
        let url = server.boot_url();
        let cookie = format!(
            "jarvis_session_{}={}",
            addr.port(),
            server.state.cookie_secret
        );
        thread::spawn(move || {
            let _ = server.serve_forever();
        });
        (addr, token, url, cookie)
    }

    #[test]
    fn host_and_origin_validation_blocks_rebinding_and_csrf() {
        assert!(is_allowed_loopback_host("127.0.0.1:4200", 4200));
        assert!(is_allowed_loopback_host("localhost:4200", 4200));
        assert!(!is_allowed_loopback_host("evil.example.com:4200", 4200));
        assert!(!is_allowed_loopback_host("127.0.0.1.evil.com", 4200));

        assert!(is_allowed_origin("http://127.0.0.1:4200", 4200));
        assert!(is_allowed_origin("http://localhost:4200", 4200));
        assert!(!is_allowed_origin("https://evil.example", 4200));
        assert!(!is_allowed_origin("http://127.0.0.1:9999", 4200));

        assert!(is_allowed_sec_fetch_site("same-origin"));
        assert!(!is_allowed_sec_fetch_site("none"));
        assert!(!is_allowed_sec_fetch_site("cross-site"));
    }

    #[test]
    fn shared_cookie_jar_keeps_both_ports_authenticated() {
        let dist = std::env::temp_dir().join(format!("jarvis-ui-{}", generate_secret().unwrap()));
        fs::create_dir(&dist).unwrap();
        fs::write(dist.join("index.html"), "<html><head></head></html>").unwrap();
        let a = start_test_server(true, Some(dist.clone()));
        let b = start_test_server(true, Some(dist.clone()));
        assert_ne!(a.0.port(), b.0.port());
        // Both servers share host and Path=/, so the last value for a name wins.
        let mut jar = std::collections::BTreeMap::new();
        let mut cookies = String::new();
        for (addr, token, url, _) in [&a, &b, &a] {
            if !jar.contains_key(&format!("jarvis_session_{}", addr.port())) {
                let path = url.strip_prefix(&format!("http://{addr}")).unwrap();
                let (status, head, _) = send_raw_http(
                    *addr,
                    &format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookies}\r\n\r\n"),
                );
                assert_eq!(status, 200);
                let (name, value) = head
                    .lines()
                    .find_map(|h| h.strip_prefix("Set-Cookie: "))
                    .unwrap()
                    .split_once(';')
                    .unwrap()
                    .0
                    .split_once('=')
                    .unwrap();
                assert_eq!(name, format!("jarvis_session_{}", addr.port()));
                jar.insert(name.to_owned(), value.to_owned());
                cookies = jar
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            let (status, _, body) = send_raw_http(*addr, &format!(
                "GET /api/session HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookies}\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
            assert_eq!(status, 200);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&body).unwrap()["token"],
                token.as_str()
            );
        }
        let (addr, token, _, _) = a;
        let rpc = r#"{"type":"ping"}"#;
        let (status, _, _) = send_raw_http(addr, &format!(
            "POST /api/rpc HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nCookie: {cookies}\r\nX-Jarvis-Token: {token}\r\nContent-Length: {}\r\n\r\n{rpc}", rpc.len()));
        assert_eq!(status, 200);
        fs::remove_dir_all(dist).unwrap();
    }

    #[test]
    fn http_security_guards_and_rpc_forwarding() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dist = std::env::temp_dir().join(format!("jarvis-ui-dist-{nonce}"));
        fs::create_dir_all(dist.join("assets")).unwrap();
        fs::write(
            dist.join("index.html"),
            "<!doctype html><html><head><title>Jarvis</title></head><body>ok</body></html>",
        )
        .unwrap();
        fs::write(dist.join("assets").join("app.js"), "console.log('ok');").unwrap();

        let (addr, token, boot_url, expected_cookie) = start_test_server(true, Some(dist.clone()));
        let host = format!("127.0.0.1:{}", addr.port());

        // 1. Rejects spoofed Host header
        let (st, _, _) =
            send_raw_http(addr, "GET /api/health HTTP/1.1\r\nHost: evil.local\r\n\r\n");
        assert_eq!(st, 403);

        // 2. Serves /api/health
        let (st, _, body) = send_raw_http(
            addr,
            &format!("GET /api/health HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert_eq!(st, 200);
        assert!(body.contains("\"daemon_reachable\":true"));

        for path in [
            "/",
            "/settings",
            "/index.html",
            "/?boot=invalid",
            "/api/session",
        ] {
            let (st, head, body) = send_raw_http(
                addr,
                &format!(
                    "GET {path} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: same-origin\r\n\r\n"
                ),
            );
            assert_eq!(st, 401);
            assert!(!body.contains(&token));
            assert!(!head.contains("Set-Cookie"));
            assert!(head.contains(&format!("Content-Security-Policy: {CSP}")));
        }

        let boot = boot_url.strip_prefix(&format!("http://{host}")).unwrap();
        let get_boot = format!("GET {boot} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let (st, head, body) = send_raw_http(addr, &get_boot);
        assert_eq!(st, 200);
        let cookie = head
            .lines()
            .find_map(|h| h.strip_prefix("Set-Cookie: "))
            .unwrap()
            .strip_suffix("; HttpOnly; SameSite=Strict; Path=/")
            .unwrap();
        assert_eq!(cookie, expected_cookie);
        assert_eq!(send_raw_http(addr, &get_boot).0, 401);
        for path in ["/", "/settings", "/api/session"] {
            let (st,_,page)=send_raw_http(addr,&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nCookie: other=1; {cookie}\r\nSec-Fetch-Site: same-origin\r\n\r\n"));
            assert_eq!(st, 200);
            assert!(page.contains(&token));
        }
        for (headers, status) in [
            (format!("Cookie: {cookie}\r\nX-Jarvis-Token: {token}"), 403),
            (
                format!("Origin: http://{host}\r\nX-Jarvis-Token: {token}"),
                401,
            ),
            (
                format!("Origin: http://{host}\r\nCookie: {cookie}\r\nX-Jarvis-Token: bad"),
                401,
            ),
        ] {
            let (st, _, body) = send_raw_http(
                addr,
                &format!("POST /api/rpc HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n\r\n"),
            );
            assert_eq!(st, status);
            if status == 403 {
                assert!(body.contains("cross_origin"));
            }
        }
        assert!(head.contains("text/html; charset=utf-8"));
        assert!(body.contains(&format!(
            r#"<meta name="jarvis-session-token" content="{token}" />"#
        )));

        // 4. Serves static JS with correct MIME and blocks traversal
        let (st, head, _) = send_raw_http(
            addr,
            &format!("GET /assets/app.js HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert_eq!(st, 200);
        assert!(head.contains("application/javascript; charset=utf-8"));

        let (st, _, _) = send_raw_http(
            addr,
            &format!("GET /../secret.txt HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert_eq!(st, 404);

        // 5. Rejects /api/rpc without token (401)
        let rpc_body = r#"{"type":"ping"}"#;
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nCookie: {cookie}\r\nContent-Length: {}\r\n\r\n{rpc_body}",
                rpc_body.len()
            ),
        );
        assert_eq!(st, 401);

        // 6. Rejects cross-origin /api/rpc (403)
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {host}\r\nOrigin: https://attacker.test\r\nX-Jarvis-Token: {token}\r\nContent-Length: {}\r\n\r\n{rpc_body}",
                rpc_body.len()
            ),
        );
        assert_eq!(st, 403);

        // 7. Accepts authorized /api/rpc and returns DaemonResponse
        let (st, _, body) = send_raw_http(
            addr,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nOrigin: http://{host}\r\nX-Jarvis-Token: {token}\r\nContent-Length: {}\r\n\r\n{rpc_body}",
                rpc_body.len()
            ),
        );
        assert_eq!(st, 200);
        let parsed: DaemonResponse = serde_json::from_str(&body).expect("parse DaemonResponse");
        assert_eq!(
            parsed,
            DaemonResponse::Pong {
                timestamp_ms: 999888
            }
        );

        let _ = fs::remove_dir_all(&dist);
    }

    #[test]
    fn http_connection_limit_rejects_excess_and_releases_slots() {
        let server = UiServer::bind(0, None, Arc::new(MockForwarder { online: true })).unwrap();
        let addr = server.addr();
        let state = Arc::clone(&server.state);
        thread::spawn(move || server.serve_forever().unwrap());
        let clients: Vec<_> = (0..MAX_HTTP_CLIENTS)
            .map(|_| TcpStream::connect(addr).unwrap())
            .collect();
        let mut extra = TcpStream::connect(addr).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!(extra.read(&mut [0]).unwrap(), 0);
        assert_eq!(state.active.load(Ordering::Acquire), MAX_HTTP_CLIENTS);
        drop(clients);
        let start = std::time::Instant::now();
        while state.active.load(Ordering::Acquire) != 0 {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            send_raw_http(
                addr,
                &format!("GET /api/health HTTP/1.1\r\nHost: {addr}\r\n\r\n")
            )
            .0,
            200
        );
    }

    #[test]
    fn rejects_oversized_lines_and_missing_origin_evidence() {
        let (addr, _, _, cookie) = start_test_server(true, None);
        let long = "a".repeat(9 * 1024);
        for (request, status) in [
            (format!("GET /{long} HTTP/1.1\r\nHost: {addr}\r\n\r\n"), 414),
            (
                format!("GET / HTTP/1.1\r\nHost: {addr}\r\nX-Test: {long}\r\n\r\n"),
                431,
            ),
            (
                format!("GET /api/session HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\n\r\n"),
                403,
            ),
        ] {
            assert_eq!(send_raw_http(addr, &request).0, status);
        }
    }

    #[test]
    fn offline_daemon_returns_503() {
        let (addr, token, _, cookie) = start_test_server(false, None);
        let host = format!("127.0.0.1:{}", addr.port());
        let rpc_body = r#"{"type":"ping"}"#;
        let (st, _, body) = send_raw_http(
            addr,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nSec-Fetch-Site: same-origin\r\nX-Jarvis-Token: {token}\r\nContent-Length: {}\r\n\r\n{rpc_body}",
                rpc_body.len()
            ),
        );
        assert_eq!(st, 503);
        assert!(body.contains("daemon_offline"));
    }

    #[test]
    fn session_endpoint_bad_json_and_mime_types() {
        assert_eq!(
            content_type_for_path(Path::new("index.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path(Path::new("app.js")),
            "application/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path(Path::new("style.css")),
            "text/css; charset=utf-8"
        );
        assert_eq!(
            content_type_for_path(Path::new("logo.svg")),
            "image/svg+xml"
        );
        assert_eq!(content_type_for_path(Path::new("font.woff2")), "font/woff2");
        assert_eq!(content_type_for_path(Path::new("shot.png")), "image/png");

        let (addr, token, _, cookie) = start_test_server(true, None);
        let host = format!("127.0.0.1:{}", addr.port());

        for path in ["/", "/api/session"] {
            let (status, _, body) = send_raw_http(
                addr,
                &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            );
            assert_eq!(status, 401);
            assert!(!body.contains(&token));
        }

        // GET /api/session returns matching session token
        let (st, _, body) = send_raw_http(
            addr,
            &format!("GET /api/session HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nSec-Fetch-Site: same-origin\r\n\r\n"),
        );
        assert_eq!(st, 200);
        assert!(body.contains(&token));

        // Cross-origin GET /api/session blocked
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "GET /api/session HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nOrigin: https://evil.test\r\n\r\n"
            ),
        );
        assert_eq!(st, 403);

        // Malformed RPC payload returns 400
        let bad_body = r#"{"type":"nonexistent_variant"}"#;
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "POST /api/rpc HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nSec-Fetch-Site: same-origin\r\nX-Jarvis-Token: {token}\r\nContent-Length: {}\r\n\r\n{bad_body}",
                bad_body.len()
            ),
        );
        assert_eq!(st, 400);

        // Unauthenticated window-closed beacon is rejected (401), authenticated returns 204
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "POST /api/window-closed HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: same-origin\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert_eq!(st, 401);
        let (st, _, _) = send_raw_http(
            addr,
            &format!(
                "POST /api/window-closed HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nSec-Fetch-Site: same-origin\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert_eq!(st, 204);
    }

    #[test]
    fn window_close_shuts_down_daemon_only_when_not_kept_in_tray() {
        struct CloseMock {
            close_to_tray: Option<bool>,
            game_known: bool,
            shutdown_called: AtomicBool,
        }
        impl RpcForwarder for CloseMock {
            fn forward(&self, request: DaemonRequest) -> Result<DaemonResponse, PipeError> {
                match request {
                    DaemonRequest::GetConfig => Ok(DaemonResponse::Config(
                        jarvis_protocol::JarvisConfig {
                            close_to_tray: self.close_to_tray.ok_or_else(|| PipeError::Offline("config".into()))?,
                            ..Default::default()
                        },
                    )),
                    DaemonRequest::GetGameState if self.game_known => Ok(DaemonResponse::GameState(
                        serde_json::from_value(serde_json::json!({
                            "guard_enabled":false, "mode":"smart","exit_grace_secs":0,
                            "topology":{"brand":"","logical_count":1,"physical_count":1,"ccd_count":1,"has_hybrid_cores":false,"cores":[]},
                            "gpu":{"adapter_name":"","vendor":"","driver_version":"","shader_cache_dirs":[]},
                            "library":[],"anticheat_rules":[],"peripheral_rules":[],"user_whitelist":[]
                        })).unwrap()
                    )),
                    DaemonRequest::ShutdownDaemon => {
                        self.shutdown_called.store(true, Ordering::SeqCst);
                        Ok(DaemonResponse::Ack {
                            message: "stopping".into(),
                        })
                    }
                    _ => Err(PipeError::Offline("unused".into())),
                }
            }
            fn is_daemon_reachable(&self) -> bool {
                true
            }
            fn pipe_name(&self) -> &str {
                DAEMON_PIPE_NAME
            }
        }

        let mock_exit = Arc::new(CloseMock {
            close_to_tray: Some(false),
            game_known: true,
            shutdown_called: AtomicBool::new(false),
        });
        let srv_exit = UiServer::bind(0, None, mock_exit.clone()).unwrap();
        srv_exit.set_auto_exit_on_close(true);
        srv_exit.state.mark_window_closed();
        srv_exit.state.clear_pending_close();
        assert!(!srv_exit
            .state
            .should_exit_after_window_close(Duration::ZERO));
        srv_exit.state.mark_window_closed();
        assert!(srv_exit
            .state
            .should_exit_after_window_close(Duration::ZERO));
        srv_exit.state.finalize_window_close();
        assert!(mock_exit.shutdown_called.load(Ordering::SeqCst));

        for (close_to_tray, game_known) in [(Some(true), true), (None, true), (Some(false), false)]
        {
            let mock = Arc::new(CloseMock {
                close_to_tray,
                game_known,
                shutdown_called: AtomicBool::new(false),
            });
            let srv = UiServer::bind(0, None, mock.clone()).unwrap();
            srv.state.finalize_window_close();
            assert!(!mock.shutdown_called.load(Ordering::SeqCst));
        }
    }
}
