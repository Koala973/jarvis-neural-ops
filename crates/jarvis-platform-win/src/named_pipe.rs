use std::{
    io::{self, BufRead, BufReader, Read, Write},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, ERROR_SUCCESS, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        OWNER_SECURITY_INFORMATION,
    },
    Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE,
        FILE_FLAG_OVERLAPPED, FILE_READ_DATA, FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        READ_CONTROL, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, SYNCHRONIZE,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
            WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_WAIT,
        },
        Threading::{CreateEventW, WaitForSingleObject},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

use crate::{privilege, wide, win32, Handle, LocalAllocation, PlatformError, UserSecurity};

pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(120);

pub fn normalize_pipe_name(name: &str) -> Result<String, PlatformError> {
    const PREFIX: &str = r"\\.\pipe\";
    let suffix = name.strip_prefix(PREFIX).unwrap_or(name);
    if suffix.is_empty()
        || suffix.contains(['\\', '/', '\0'])
        || suffix.encode_utf16().count() > 240
    {
        return Err(PlatformError::Invalid(
            "invalid local Named Pipe name".into(),
        ));
    }
    Ok(format!("{PREFIX}{suffix}"))
}

pub struct PipeServer(Handle);

impl PipeServer {
    pub fn bind(name: &str) -> Result<Self, PlatformError> {
        Self::create(name, FILE_FLAG_FIRST_PIPE_INSTANCE)
    }

    /// Opens another listener while an existing instance still holds the name.
    pub fn next_instance(name: &str) -> Result<Self, PlatformError> {
        Self::create(name, 0)
    }

    fn create(name: &str, flags: u32) -> Result<Self, PlatformError> {
        let name = wide(normalize_pipe_name(name)?);
        let security = UserSecurity::new(true)?;
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                32,
                16 * 1024,
                16 * 1024,
                0,
                &security.attributes(),
            )
        };
        Ok(Self(Handle::new(handle, "CreateNamedPipeW")?))
    }

    pub fn accept(self, stop: impl Fn() -> bool) -> Result<Option<PipeConnection>, PlatformError> {
        loop {
            if stop() {
                return Ok(None);
            }
            let event = io_event()?;
            let mut operation = OVERLAPPED {
                hEvent: event.0,
                ..unsafe { std::mem::zeroed() }
            };
            if unsafe { ConnectNamedPipe(self.0 .0, &mut operation) } == 0 {
                let error = io::Error::last_os_error();
                match error.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_PIPE_CONNECTED) => {}
                    Some(ERROR_NO_DATA) => {
                        unsafe { DisconnectNamedPipe(self.0 .0) };
                        continue;
                    }
                    Some(ERROR_IO_PENDING) => {
                        if let Err(error) = finish_pending(&self.0, &mut operation, None, stop) {
                            if error.kind() == io::ErrorKind::Interrupted {
                                return Ok(None);
                            }
                            return Err(error.into());
                        }
                    }
                    _ => return Err(error.into()),
                }
            }
            return Ok(Some(PipeConnection::new(self.0, true)));
        }
    }
}

pub struct PipeClientIdentity {
    pub pid: u32,
    pub user_sid: String,
    pub integrity_rid: u32,
    pub image_path: std::path::PathBuf,
}

pub struct PipeConnection {
    reader: BufReader<PipeIo>,
    timeout: Duration,
}

impl PipeConnection {
    fn new(handle: Handle, server: bool) -> Self {
        Self {
            reader: BufReader::new(PipeIo {
                handle,
                server,
                deadline: Instant::now(),
                stop_reads: None,
            }),
            timeout: DEFAULT_IO_TIMEOUT,
        }
    }

    pub fn connect(name: &str, timeout: Duration) -> Result<Self, PlatformError> {
        let name = wide(normalize_pipe_name(name)?);
        let start = Instant::now();
        loop {
            let raw = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    FILE_READ_DATA | FILE_WRITE_DATA | READ_CONTROL | SYNCHRONIZE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            };
            match Handle::new(raw, "CreateFileW(Named Pipe)") {
                Ok(handle) => {
                    verify_owner(&handle)?;
                    return Ok(Self::new(handle, false));
                }
                Err(error) => {
                    let PlatformError::Win32(_, source) = &error else {
                        return Err(error);
                    };
                    let Some(remaining) = timeout.checked_sub(start.elapsed()) else {
                        return Err(error);
                    };
                    let delay = remaining.min(Duration::from_millis(50));
                    match source.raw_os_error().map(|code| code as u32) {
                        Some(ERROR_PIPE_BUSY) => {
                            if unsafe {
                                WaitNamedPipeW(name.as_ptr(), delay.as_millis().max(1) as u32)
                            } == 0
                            {
                                std::thread::sleep(delay);
                            }
                        }
                        Some(ERROR_FILE_NOT_FOUND) => std::thread::sleep(delay),
                        _ => return Err(error),
                    }
                }
            }
        }
    }

    pub fn client_identity(&self) -> Result<PipeClientIdentity, PlatformError> {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        use windows_sys::Win32::{
            Security::TOKEN_QUERY,
            System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        let mut pid = 0;
        if unsafe { GetNamedPipeClientProcessId(self.reader.get_ref().handle.0, &mut pid) } == 0 {
            return Err(win32("GetNamedPipeClientProcessId"));
        }
        let process = Handle::new(
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
            "OpenProcess",
        )?;
        let token = privilege::process_token(process.0, TOKEN_QUERY)?;
        let mut image = vec![0u16; 32768];
        let mut size = image.len() as u32;
        if unsafe { QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut size) } == 0 {
            return Err(win32("QueryFullProcessImageNameW"));
        }
        Ok(PipeClientIdentity {
            pid,
            user_sid: privilege::user_sid(token.0)?,
            integrity_rid: privilege::integrity_rid(token.0)?,
            image_path: OsString::from_wide(&image[..size as usize]).into(),
        })
    }

    pub fn set_io_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn cancel_reads_on(&mut self, stop: Arc<AtomicBool>) {
        self.reader.get_mut().stop_reads = Some(stop);
    }

    /// Close the handle while leaving buffered output available to the peer.
    pub fn close_after_write(mut self) {
        self.reader.get_mut().server = false;
    }

    pub fn read_line(&mut self) -> Result<Option<Vec<u8>>, PlatformError> {
        self.reader.get_mut().deadline = Instant::now() + self.timeout;
        let mut frame = Vec::new();
        self.reader
            .by_ref()
            .take((MAX_FRAME_BYTES + 2) as u64)
            .read_until(b'\n', &mut frame)?;
        if frame.is_empty() {
            return Ok(None);
        }
        if frame.pop() != Some(b'\n') {
            return Err(PlatformError::Invalid(
                "NDJSON frame is oversized or missing a newline".into(),
            ));
        }
        if frame.last() == Some(&b'\r') {
            frame.pop();
        }
        if frame.len() > MAX_FRAME_BYTES {
            return Err(PlatformError::Invalid("NDJSON frame exceeds 4 MiB".into()));
        }
        Ok(Some(frame))
    }

    pub fn write_line(&mut self, frame: &[u8]) -> Result<(), PlatformError> {
        if frame.len() > MAX_FRAME_BYTES || frame.contains(&b'\n') || frame.contains(&b'\r') {
            return Err(PlatformError::Invalid("invalid NDJSON frame".into()));
        }
        let stream = self.reader.get_mut();
        stream.deadline = Instant::now() + self.timeout;
        stream.write_all(frame)?;
        stream.write_all(b"\n")?;
        Ok(())
    }

    /// Waits until the peer reads pending output. Only use with a peer known to read it.
    pub fn flush_to_peer(&mut self) -> Result<(), PlatformError> {
        if unsafe { FlushFileBuffers(self.reader.get_mut().handle.0) } == 0 {
            return Err(win32("FlushFileBuffers(Named Pipe)"));
        }
        Ok(())
    }
}

fn verify_owner(handle: &Handle) -> Result<(), PlatformError> {
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    let _descriptor = LocalAllocation(descriptor);
    if owner.is_null() || privilege::sid_string(owner)? != privilege::current_user_sid()? {
        return Err(PlatformError::Invalid(
            "Named Pipe is owned by a different Windows user".into(),
        ));
    }
    Ok(())
}

fn io_event() -> Result<Handle, PlatformError> {
    Handle::new(
        unsafe { CreateEventW(null(), 1, 0, null()) },
        "CreateEventW(overlapped I/O)",
    )
}

fn finish_pending(
    handle: &Handle,
    operation: &mut OVERLAPPED,
    deadline: Option<Instant>,
    stop: impl Fn() -> bool,
) -> io::Result<u32> {
    let mut transferred = 0;
    let result = loop {
        if stop() {
            break io::Error::from(io::ErrorKind::Interrupted);
        }
        let wait = match deadline {
            Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                Some(remaining) => remaining.as_millis().clamp(1, 100) as u32,
                None => break io::Error::from(io::ErrorKind::TimedOut),
            },
            None => 100,
        };
        match unsafe { WaitForSingleObject(operation.hEvent, wait) } {
            WAIT_OBJECT_0 => {
                if unsafe { GetOverlappedResult(handle.0, operation, &mut transferred, 0) } != 0 {
                    return Ok(transferred);
                }
                return Err(io::Error::last_os_error());
            }
            WAIT_TIMEOUT => {}
            _ => break io::Error::last_os_error(),
        }
    };
    // Cancellation can race completion. Wait until the kernel no longer has pointers
    // to the OVERLAPPED structure or the caller's buffer.
    unsafe {
        CancelIoEx(handle.0, operation);
        GetOverlappedResult(handle.0, operation, &mut transferred, 1);
    }
    Err(result)
}

struct PipeIo {
    handle: Handle,
    server: bool,
    deadline: Instant,
    stop_reads: Option<Arc<AtomicBool>>,
}

impl PipeIo {
    fn transfer(
        &self,
        reading: bool,
        start: impl FnOnce(*mut u32, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let stop = || {
            reading
                && self
                    .stop_reads
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
        };
        if stop() {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let event = io_event().map_err(io::Error::other)?;
        let mut operation = OVERLAPPED {
            hEvent: event.0,
            ..unsafe { std::mem::zeroed() }
        };
        let mut count = 0;
        if start(&mut count, &mut operation) != 0 {
            return Ok(count as usize);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        finish_pending(&self.handle, &mut operation, Some(self.deadline), stop)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::Interrupted {
                    io::ErrorKind::ConnectionAborted.into()
                } else {
                    error
                }
            })
            .map(|count| count as usize)
    }
}

impl Read for PipeIo {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = buffer.len().min(u32::MAX as usize) as u32;
        match self.transfer(true, |count, operation| unsafe {
            ReadFile(self.handle.0, buffer.as_mut_ptr(), length, count, operation)
        }) {
            Err(error)
                if matches!(
                    error.raw_os_error().map(|code| code as u32),
                    Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
                ) =>
            {
                Ok(0)
            }
            result => result,
        }
    }
}

impl Write for PipeIo {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let length = buffer.len().min(u32::MAX as usize) as u32;
        self.transfer(false, |count, operation| unsafe {
            WriteFile(self.handle.0, buffer.as_ptr(), length, count, operation)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PipeIo {
    fn drop(&mut self) {
        if self.server {
            unsafe { DisconnectNamedPipe(self.handle.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_frames_over_a_real_local_pipe() {
        let name = format!("jarvis-pipe-unit-{}", std::process::id());
        let server = PipeServer::bind(&name).unwrap();
        assert!(PipeServer::bind(&name).is_err());
        let worker = std::thread::spawn(move || {
            let mut stream = server.accept(|| false).unwrap().unwrap();
            let identity = stream.client_identity().unwrap();
            assert_eq!(identity.pid, std::process::id());
            assert_eq!(identity.user_sid, privilege::current_user_sid().unwrap());
            assert!(identity.integrity_rid >= 0x2000);
            assert_eq!(
                identity.image_path.canonicalize().unwrap(),
                std::env::current_exe().unwrap().canonicalize().unwrap()
            );
            for payload in [b"{}".as_slice(), b"{\"a\":1}".as_slice()] {
                assert_eq!(stream.read_line().unwrap().unwrap(), payload);
                stream.write_line(payload).unwrap();
                stream.flush_to_peer().unwrap();
            }
        });
        let mut client = PipeConnection::connect(&name, Duration::from_secs(1)).unwrap();
        assert!(client.write_line(b"{\n}").is_err());
        assert!(client.write_line(&vec![b'x'; MAX_FRAME_BYTES + 1]).is_err());
        for payload in [b"{}".as_slice(), b"{\"a\":1}".as_slice()] {
            client.write_line(payload).unwrap();
            assert_eq!(client.read_line().unwrap().unwrap(), payload);
        }
        worker.join().unwrap();
    }

    #[test]
    fn accept_can_stop_without_a_client() {
        let name = format!("jarvis-pipe-cancel-{}", std::process::id());
        let pipe = PipeServer::bind(&name).unwrap();
        let start = Instant::now();
        assert!(pipe
            .accept(|| start.elapsed() >= Duration::from_millis(20))
            .unwrap()
            .is_none());
    }
}
