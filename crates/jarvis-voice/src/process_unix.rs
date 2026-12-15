use crate::VoiceError;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub fn run(cmd: &mut Command, timeout: Duration) -> Result<Vec<u8>, VoiceError> {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("PYTHON") || name == "VIRTUAL_ENV" || name.starts_with("CONDA_") {
            cmd.env_remove(key);
        }
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        out.take(1048577).read_to_end(&mut v).map(|_| v)
    });
    let start = Instant::now();
    loop {
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VoiceError::Audio("语音命令超时".into()));
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(VoiceError::Audio("语音命令失败".into()));
            }
            if reader.is_finished() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(15))
    }
    let v = reader
        .join()
        .map_err(|_| VoiceError::Audio("读取失败".into()))??;
    if v.len() > 1048576 {
        return Err(VoiceError::Audio("输出过长".into()));
    }
    Ok(v)
}
