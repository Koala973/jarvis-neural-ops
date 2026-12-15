use crate::{
    auth::{equal, sha256, Store},
    gateway_version, policy,
    upstream::{Endpoint, Frame},
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub struct Config {
    pub data_dir: PathBuf,
    pub bind: String,
    pub upstream_base_url: String,
    pub upstream_api_key: String,
    pub admin_key: String,
    pub allowed_models: Vec<String>,
}
struct State {
    cfg: Config,
    store: Mutex<Store>,
    endpoint: Endpoint,
    admin_hash: String,
}
pub struct Server {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    task: Option<JoinHandle<()>>,
}
impl Server {
    pub fn start(cfg: Config) -> Result<Self> {
        if cfg.admin_key.trim().is_empty()
            || cfg.upstream_api_key.trim().is_empty()
            || cfg.admin_key == cfg.upstream_api_key
            || cfg.allowed_models.is_empty()
            || cfg.upstream_api_key.chars().any(char::is_control)
        {
            return Err(Error::Invalid);
        }
        let endpoint = Endpoint::parse(&cfg.upstream_base_url)?;
        let listener = TcpListener::bind(&cfg.bind)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let state = Arc::new(State {
            store: Mutex::new(Store::open(&cfg.data_dir)?),
            endpoint,
            admin_hash: sha256(cfg.admin_key.as_bytes()),
            cfg,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let task = thread::spawn(move || {
            let mut jobs: Vec<JoinHandle<()>> = vec![];
            while !done.load(Ordering::Acquire) {
                jobs.retain(|job| !job.is_finished());
                if jobs.len() < 64 {
                    if let Ok((stream, _)) = listener.accept() {
                        let state = state.clone();
                        jobs.push(thread::spawn(move || {
                            let _ = serve(stream, &state);
                        }));
                        continue;
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            for job in jobs {
                let _ = job.join();
            }
        });
        Ok(Self {
            addr,
            task: Some(task),
            stop,
        })
    }
    pub fn shutdown(mut self) {
        self.close();
    }
    fn close(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.close();
    }
}

fn serve(mut stream: TcpStream, state: &State) -> Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut started = false;
    let result = request(&stream, state, &mut started);
    if started {
        return result.map(|_| ());
    }
    let (status, out) = match result {
        Ok(v) => (200, v),
        Err(e) => {
            let (n, code) = e.status();
            (n, json!({"error":{"code":code},"code":code}))
        }
    };
    let bytes = out.to_string();
    let reason = if status == 200 { "OK" } else { "Error" };
    write!(stream,"HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{bytes}",bytes.len())?;
    // Send FIN before discarding any rejected oversize body. On Windows a close
    // with unread inbound bytes can otherwise reset the connection and hide 413.
    if status == 413 {
        stream.shutdown(std::net::Shutdown::Write)?;
        stream.set_read_timeout(Some(Duration::from_millis(150)))?;
        let _ = std::io::copy(&mut stream.take(512 * 1024), &mut std::io::sink());
    }
    Ok(())
}
fn request(mut stream: &TcpStream, state: &State, started: &mut bool) -> Result<Value> {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        let before = head.len();
        if before >= 16384
            || reader
                .by_ref()
                .take((16384 - before) as u64)
                .read_line(&mut head)?
                == 0
        {
            return Err(Error::Invalid);
        }
    }
    let mut lines = head.lines();
    let route = lines
        .next()
        .and_then(|l| l.strip_suffix(" HTTP/1.1"))
        .ok_or(Error::Invalid)?;
    let mut headers = HashMap::new();
    for line in lines.take_while(|l| !l.is_empty()) {
        let (k, v) = line.split_once(':').ok_or(Error::Invalid)?;
        let k = k.to_ascii_lowercase();
        if k.trim() != k || k == "transfer-encoding" || headers.insert(k, v.trim()).is_some() {
            return Err(Error::Invalid);
        }
    }
    let header = |k: &str| headers.get(k).copied().unwrap_or_default();
    let len = match headers.get("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| Error::Invalid)?,
        None => 0,
    };
    if len > 256 * 1024 {
        return Err(Error::Http(413, "BODY_TOO_LARGE"));
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    let cfg = &state.cfg;
    if route.contains(" /admin/")
        && !equal(&state.admin_hash, &sha256(header("x-admin-key").as_bytes()))
    {
        return Err(Error::Http(401, "INVALID_ADMIN_KEY"));
    }

    let body = || serde_json::from_slice::<Value>(&bytes).map_err(|_| Error::Invalid);
    let store = || state.store.lock().map_err(|_| Error::Internal);
    match route {
        "GET /health" => Ok(
            json!({"ok":true,"service":"jarvis-gateway","version":gateway_version(),"allowed_models":cfg.allowed_models}),
        ),
        "GET /admin/tokens" => Ok(store()?.list()),
        "GET /admin/audit" => Ok(store()?.audit()),
        "POST /admin/tokens" => store()?.issue(
            serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?,
            &cfg.allowed_models,
        ),
        "POST /admin/tokens/revoke" => {
            let v = body()?;
            store()?.revoke(
                v["id"]
                    .as_str()
                    .or_else(|| v["token_prefix"].as_str())
                    .ok_or(Error::Invalid)?,
            )
        }
        "POST /v1/messages" => {
            let key = headers
                .get("x-api-key")
                .copied()
                .or_else(|| {
                    header("authorization")
                        .split_once(' ')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("Bearer"))
                        .map(|(_, s)| s)
                })
                .ok_or(Error::Http(401, "INVALID_TOKEN"))?;
            let payload = body()?;
            let (index, clean) = store()?.begin(key, &payload, &cfg.allowed_models)?;
            let secrets = [cfg.upstream_api_key.as_str(), cfg.admin_key.as_str(), key];
            let mut usage = StreamUsage::default();
            const SSE_HEADERS: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
            let response = state
                .endpoint
                .forward(&cfg.upstream_api_key, &clean, |frame| {
                    match frame {
                        Frame::Start => {
                            *started = true;
                            stream.write_all(SSE_HEADERS)?;
                        }
                        Frame::Line(line) => {
                            let line = usage.sanitize(line, &secrets)?;
                            writeln!(stream, "{line}")?;
                        }
                    }
                    Ok(())
                });
            // Settle even on upstream read errors or downstream disconnects.
            let tokens = match &response {
                Ok(Some((_, cost))) => *cost,
                _ if *started => usage.cost(&clean),
                _ => 0,
            };
            store()?.finish(index, tokens)?;
            match response? {
                Some((v, _)) => Ok(policy::sanitize(v, &secrets)),
                None => Ok(Value::Null),
            }
        }
        _ => Err(Error::Http(404, "NOT_FOUND")),
    }
}

#[derive(Default)]
pub(crate) struct StreamUsage {
    input: u64,
    output: u64,
    bytes: usize,
    tails: [String; 3],
}

impl StreamUsage {
    fn cost(&self, request: &Value) -> u64 {
        let tokens = self.input.saturating_add(self.output);
        if tokens > 0 {
            tokens
        } else {
            (request.to_string().len() + self.bytes).div_ceil(3) as u64
        }
    }

    pub(crate) fn sanitize(&mut self, line: &str, secrets: &[&str]) -> Result<String> {
        self.bytes += line.len() + 1;
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return Ok(policy::redact(line, secrets));
        };
        if data.is_empty() || data == "[DONE]" {
            return Ok(line.into());
        }
        let mut event: Value = serde_json::from_str(data).map_err(|_| Error::Upstream)?;
        // Provider counters are cumulative, not increments per message_delta.
        match event["type"].as_str() {
            Some("message_start") => {
                let u = &event["message"]["usage"];
                self.input = u["input_tokens"].as_u64().unwrap_or_default();
                self.output = u["output_tokens"].as_u64().unwrap_or_default();
            }
            Some("message_delta") => {
                if let Some(n) = event["usage"]["output_tokens"].as_u64() {
                    self.output = n;
                }
            }
            _ => {}
        }
        // A credential may span multiple JSON events as well as TCP reads.
        for section in ["content_block", "delta"] {
            for (field, tail) in ["text", "thinking", "partial_json"]
                .into_iter()
                .zip(&mut self.tails)
            {
                if let Some(Value::String(part)) =
                    event.get_mut(section).and_then(|b| b.get_mut(field))
                {
                    let offset = tail.len();
                    tail.push_str(part);
                    *part = policy::redact::redact_from(tail, secrets, true, offset);
                    let keep = secrets
                        .iter()
                        .map(|k| k.len())
                        .max()
                        .unwrap_or_default()
                        .max(128)
                        * 2;
                    if let Some((cut, c)) = tail.char_indices().rev().nth(keep) {
                        tail.drain(..cut + c.len_utf8());
                    }
                }
            }
        }
        Ok(format!("data: {}", policy::sanitize(event, secrets)))
    }
}
