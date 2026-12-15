// Shared by AI, STT/TTS and the gateway. No curlrc, URL globbing or redirects.
// Pass secrets only through config stdin. Binary multipart bodies cannot be
// represented in curl config, so stage them with exclusive owner-only access.
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::{Command, Stdio},
};
pub enum Frame<'a> {
    Start,
    Line(&'a str),
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn quoted(s: &str) -> io::Result<String> {
    if s.chars().any(char::is_control) {
        return Err(io::Error::other("invalid curl parameter"));
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
pub struct Request<'a> {
    pub url: String,
    pub local: bool,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
    pub stream: bool,
    pub limit: u64,
}
impl Request<'_> {
    pub fn send<E>(
        &self,
        err: impl Fn(io::Error) -> E,
        authorize: impl FnOnce() -> Result<(), E>,
        mut emit: impl FnMut(Frame<'_>) -> Result<(), E>,
    ) -> Result<Option<Vec<u8>>, E> {
        let mut cfg = format!("url = {}\n", quoted(&self.url).map_err(&err)?);
        for &(name, value) in self.headers {
            if name.is_empty() || !name.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'-') {
                return Err(err(io::Error::other("invalid header")));
            }
            cfg += &format!(
                "header = {}\n",
                quoted(&format!("{name}: {value}")).map_err(&err)?
            );
        }
        let mut bytes = [0; 16];
        File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(&err)?;
        let path = std::env::temp_dir().join(format!("jarvis-{:032x}", u128::from_ne_bytes(bytes)));
        let mut f = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(&err)?;
        let _tmp = Temp(path.clone());
        f.write_all(self.body).map_err(&err)?;
        drop(f);
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.env_remove("JARVIS_UPSTREAM_API_KEY")
            .env_remove("JARVIS_GATEWAY_ADMIN_KEY");
        cmd.args([
            "-q",
            "-gsSN",
            "--no-buffer",
            "--http1.1",
            "--include",
            "--suppress-connect-headers",
            "--connect-timeout",
            "8",
            "--max-time",
            "120",
            "-H",
            "Expect:",
            "--data-binary",
        ])
        .arg(format!("@{}", path.display()))
        .args(["-K", "-"]);
        if self.local {
            cmd.args(["--noproxy", "*"]);
        }
        authorize()?;
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(&err)?;
        let result = (|| {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(cfg.as_bytes())
                .map_err(&err)?;
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            let mut h = (&mut reader).take(65536);
            let mut line = String::new();
            h.read_line(&mut line).map_err(&err)?;
            let code = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or_default();
            if !(200..300).contains(&code) {
                return Err(err(io::Error::other(format!("HTTP {code}"))));
            }
            let mut sse = false;
            loop {
                line.clear();
                if h.read_line(&mut line).map_err(&err)? == 0 {
                    return Err(err(io::Error::other("invalid HTTP headers")));
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("content-type") {
                        sse = self.stream
                            && v.split(';')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .eq_ignore_ascii_case("text/event-stream")
                    }
                }
            }
            let mut body = reader.take(self.limit + 1);
            if sse {
                emit(Frame::Start)?;
                loop {
                    line.clear();
                    if body.read_line(&mut line).map_err(&err)? == 0 {
                        break;
                    }
                    if body.limit() == 0 {
                        return Err(err(io::Error::other(format!(
                            "响应超过 {} MiB",
                            self.limit / 1048576
                        ))));
                    }
                    emit(Frame::Line(line.trim_end_matches(['\r', '\n'])))?
                }
                Ok(None)
            } else {
                let mut data = vec![];
                body.read_to_end(&mut data).map_err(&err)?;
                if body.limit() == 0 {
                    return Err(err(io::Error::other(format!(
                        "响应超过 {} MiB",
                        self.limit / 1048576
                    ))));
                }
                Ok(Some(data))
            }
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(&err)?;
        let value = result?;
        if !status.success() {
            return Err(err(io::Error::other("curl request failed")));
        }
        Ok(value)
    }
}
