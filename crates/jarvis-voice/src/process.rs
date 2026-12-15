use crate::VoiceError;
use std::{
    io::Read,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Command, Stdio},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    JobObjects::*, Pipes::PeekNamedPipe, Threading::CREATE_NO_WINDOW,
};

pub fn run(cmd: &mut Command, timeout: Duration) -> Result<Vec<u8>, VoiceError> {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("PYTHON") || name == "VIRTUAL_ENV" || name.starts_with("CONDA_") {
            cmd.env_remove(key);
        }
    }
    // Group descendants for timeout cleanup. Never wait for EOF from an inherited pipe.
    let job = unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        OwnedHandle::from_raw_handle(raw)
    };
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            // A short command may already have exited. Still drain its pipe.
            let error = std::io::Error::last_os_error();
            if child.try_wait()?.is_none() {
                return Err(error.into());
            }
        }
        let start = Instant::now();
        let mut stdout = child.stdout.take().unwrap();
        let mut output = Vec::new();
        let mut buf = [0; 8192];
        loop {
            if start.elapsed() >= timeout {
                return Err(VoiceError::Audio("本地语音命令执行超时".into()));
            }
            let status = child.try_wait()?;
            let mut ready = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    stdout.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut ready,
                    null_mut(),
                )
            };
            if ok != 0 && ready != 0 {
                let len = buf.len().min(ready as usize);
                let n = stdout.read(&mut buf[..len])?;
                output.extend_from_slice(&buf[..n]);
                if output.len() > 1024 * 1024 {
                    return Err(VoiceError::Audio("本地语音命令输出过大".into()));
                }
            } else if let Some(status) = status {
                if !status.success() {
                    return Err(VoiceError::Audio(format!(
                        "本地语音命令失败（{status}），请检查命令或系统语音包"
                    )));
                }
                return Ok(output);
            } else {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    })();
    if result.is_err() {
        unsafe {
            TerminateJobObject(job.as_raw_handle(), 1);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
