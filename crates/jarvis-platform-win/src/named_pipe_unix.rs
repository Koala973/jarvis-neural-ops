use crate::{privilege, protect_user_path, PlatformError};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
#[path = "socket_path.rs"]
pub(crate) mod socket_path;
pub fn normalize_pipe_name(name: &str) -> Result<String, PlatformError> {
    Ok(socket_path::normalize_pipe_name(name)?)
}
struct Bound {
    listener: UnixListener,
    path: String,
    _lock: File,
}
impl Drop for Bound {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
static BOUND: Mutex<Vec<Weak<Bound>>> = Mutex::new(Vec::new());
pub struct PipeServer(Arc<Bound>);
impl PipeServer {
    pub fn bind(name: &str) -> Result<Self, PlatformError> {
        let path = normalize_pipe_name(name)?;
        let dir = PathBuf::from(&path)
            .parent()
            .ok_or_else(|| io::Error::other("missing socket parent"))?
            .to_path_buf();
        fs::create_dir_all(&dir)?;
        protect_user_path(&dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(
                dir.join(PathBuf::from(&path).file_name().unwrap())
                    .with_extension("socket-lock"),
            )?;
        lock.try_lock().map_err(io::Error::from)?;
        if let Ok(m) = fs::symlink_metadata(&path) {
            if !m.file_type().is_socket() || UnixStream::connect(&path).is_ok() {
                return Err(io::Error::from(io::ErrorKind::AddrInUse).into());
            }
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        let b = Arc::new(Bound {
            listener,
            path,
            _lock: lock,
        });
        protect_user_path(b.path.as_ref())?;
        b.listener.set_nonblocking(true)?;
        let mut all = BOUND.lock().unwrap();
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&b));
        Ok(Self(b))
    }
    pub fn next_instance(name: &str) -> Result<Self, PlatformError> {
        let path = normalize_pipe_name(name)?;
        BOUND
            .lock()
            .unwrap()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|b| b.path == path)
            .map(Self)
            .ok_or_else(|| PlatformError::Invalid("missing listener".into()))
    }
    pub fn accept(&self, stop: impl Fn() -> bool) -> Result<Option<PipeConnection>, PlatformError> {
        while !stop() {
            match self.0.listener.accept() {
                Ok((s, _)) => match PipeConnection::new(s) {
                    Ok(conn) => return Ok(Some(conn)),
                    // A client probe (e.g. /api/health) can connect and close before accept()
                    // completes; macOS XNU may fail setsockopt on the closed peer socket.
                    Err(_) => continue,
                },
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::BrokenPipe
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(None)
    }
}
pub struct PipeClientIdentity {
    pub pid: u32,
    pub user_sid: String,
    pub integrity_rid: u32,
    pub image_path: PathBuf,
}
pub struct PipeConnection {
    stream: UnixStream,
    buf: Vec<u8>,
    stop: Option<Arc<AtomicBool>>,
    timeout: Duration,
}
impl PipeConnection {
    fn new(stream: UnixStream) -> Result<Self, PlatformError> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(Self {
            stream,
            buf: vec![],
            stop: None,
            timeout: Duration::from_secs(120),
        })
    }
    pub fn connect(name: &str, timeout: Duration) -> Result<Self, PlatformError> {
        let start = Instant::now();
        loop {
            match socket_path::connect(name) {
                Ok(s) => return Self::new(s),
                Err(e) if start.elapsed() >= timeout => return Err(e.into()),
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    pub fn client_identity(&self) -> Result<PipeClientIdentity, PlatformError> {
        let user_sid = privilege::current_user_sid()?;
        #[cfg(target_os = "macos")]
        {
            use std::os::fd::AsRawFd;
            unsafe extern "C" {
                fn getpeereid(fd: i32, uid: *mut u32, gid: *mut u32) -> i32;
            }
            let (mut uid, mut gid) = (0, 0);
            // The socket fd remains live and both output pointers are valid for this call.
            if unsafe { getpeereid(self.stream.as_raw_fd(), &mut uid, &mut gid) } != 0
                || uid.to_string() != user_sid
            {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
            }
        }
        Ok(PipeClientIdentity {
            pid: std::process::id(),
            user_sid,
            integrity_rid: 0x3000,
            image_path: std::env::current_exe()?,
        })
    }
    pub fn set_io_timeout(&mut self, t: Duration) {
        self.timeout = t;
    }
    pub fn cancel_reads_on(&mut self, s: Arc<AtomicBool>) {
        self.stop = Some(s)
    }
    pub fn close_after_write(self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Write);
    }
    pub fn read_line(&mut self) -> Result<Option<Vec<u8>>, PlatformError> {
        let start = Instant::now();
        let mut chunk = [0; 8192];
        let mut offset = 0;
        loop {
            if let Some(i) = self.buf[offset..].iter().position(|b| *b == b'\n') {
                let n = offset + i;
                if n > MAX_FRAME_BYTES {
                    break;
                }
                let mut frame: Vec<_> = self.buf.drain(..=n).collect();
                frame.pop();
                if frame.last() == Some(&b'\r') {
                    frame.pop();
                }
                return Ok(Some(frame));
            }
            offset = self.buf.len();
            if offset > MAX_FRAME_BYTES {
                break;
            }
            if self
                .stop
                .as_ref()
                .is_some_and(|s| s.load(Ordering::Acquire))
            {
                return Ok(None);
            }
            if start.elapsed() >= self.timeout {
                return Err(io::Error::from(io::ErrorKind::TimedOut).into());
            }
            match self.stream.read(&mut chunk) {
                Ok(0) if self.buf.is_empty() => return Ok(None),
                Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(PlatformError::Invalid("frame too large".into()))
    }
    pub fn write_line(&mut self, frame: &[u8]) -> Result<(), PlatformError> {
        if frame.len() > MAX_FRAME_BYTES || frame.contains(&b'\n') {
            return Err(PlatformError::Invalid("invalid frame".into()));
        }
        self.stream.set_write_timeout(Some(self.timeout))?;
        self.stream.write_all(frame)?;
        self.stream.write_all(b"\n")?;
        Ok(())
    }
    pub fn flush_to_peer(&mut self) -> Result<(), PlatformError> {
        Ok(self.stream.flush()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn reuse_socket_and_preserve_next_frame() {
        let name = format!("jarvis-test-{}-{}", std::process::id(), "x".repeat(150));
        let path = normalize_pipe_name(&name).unwrap();
        assert!(path.len() < 100);
        assert_eq!(normalize_pipe_name(&path).unwrap(), path);
        assert_eq!(
            normalize_pipe_name(&format!(r"\\.\pipe\{name}")).unwrap(),
            path
        );
        assert!(normalize_pipe_name("../escape").is_err());
        let first = PipeServer::bind(&name).unwrap();
        assert!(PipeServer::bind(&name).is_err());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let second = PipeServer::next_instance(&path).unwrap();
        drop(first);
        let mut client = UnixStream::connect(&path).unwrap();
        client.write_all(b"one\r\ntwo\n").unwrap();
        let mut accepted = second.accept(|| false).unwrap().unwrap();
        assert_eq!(accepted.read_line().unwrap().unwrap(), b"one");
        assert_eq!(accepted.read_line().unwrap().unwrap(), b"two");
        assert!(second.accept(|| true).unwrap().is_none());
        drop(second);
        assert!(!PathBuf::from(path).exists())
    }

    #[test]
    fn rapid_probe_and_drop_never_breaks_listener() {
        let name = format!("jarvis-probe-test-{}", std::process::id());
        let path = normalize_pipe_name(&name).unwrap();
        let server = PipeServer::bind(&name).unwrap();
        // Simulate repeated /api/health probes connecting and dropping before accept().
        for _ in 0..25 {
            let probe = socket_path::connect(&name).unwrap();
            drop(probe);
        }
        let mut real = socket_path::connect(&name).unwrap();
        real.write_all(b"alive\n").unwrap();
        let mut got = None;
        for _ in 0..30 {
            let Some(mut conn) = server.accept(|| false).unwrap() else {
                break;
            };
            if let Ok(Some(line)) = conn.read_line() {
                got = Some(line);
                break;
            }
        }
        assert_eq!(got.as_deref(), Some(b"alive".as_slice()));
        drop(server);
        assert!(!PathBuf::from(path).exists());
    }
}
