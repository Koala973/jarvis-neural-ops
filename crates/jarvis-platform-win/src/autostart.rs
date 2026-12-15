use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

use jarvis_protocol::AUTOSTART_TASK_NAME;
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

use crate::{privilege::current_user_sid, random_bytes, win32, PlatformError};

pub fn query_args() -> [&'static str; 3] {
    ["/Query", "/TN", AUTOSTART_TASK_NAME]
}

pub fn install_args(xml: &Path) -> Vec<OsString> {
    ["/Create", "/TN", AUTOSTART_TASK_NAME, "/XML"]
        .into_iter()
        .map(OsString::from)
        .chain([xml.as_os_str().to_owned(), "/F".into()])
        .collect()
}

pub fn uninstall_args() -> [&'static str; 4] {
    ["/Delete", "/TN", AUTOSTART_TASK_NAME, "/F"]
}

pub fn trigger_args() -> [&'static str; 3] {
    ["/Run", "/TN", AUTOSTART_TASK_NAME]
}

pub fn task_xml(exe_path: &Path, user_sid: &str) -> Result<String, PlatformError> {
    let path = exe_path
        .to_str()
        .filter(|_| exe_path.is_absolute())
        .ok_or_else(|| {
            PlatformError::Invalid("task executable must be an absolute Unicode path".into())
        })?;
    let command = xml_escape(path);
    let sid = xml_escape(user_sid);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="JarvisUser">
      <UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="JarvisUser">
    <Exec><Command>{command}</Command><Arguments>--autostart</Arguments></Exec>
  </Actions>
</Task>"#
    ))
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn schtasks() -> Result<Command, PlatformError> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = [0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if length == 0 || length >= path.len() {
        return Err(win32("GetSystemDirectoryW"));
    }
    let mut command =
        Command::new(PathBuf::from(OsString::from_wide(&path[..length])).join("schtasks.exe"));
    command.creation_flags(CREATE_NO_WINDOW);
    Ok(command)
}

fn run(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Result<(), PlatformError> {
    let output = schtasks()?.args(args).output()?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(PlatformError::Invalid(format!(
            "schtasks {}: {}",
            output.status,
            detail.trim()
        )));
    }
    Ok(())
}

pub fn is_autostart_task_installed() -> bool {
    run(query_args()).is_ok()
}

pub fn install_autostart_task(exe_path: &Path) -> Result<(), PlatformError> {
    let path = fs::canonicalize(exe_path)?;
    // Task Scheduler expects an ordinary Win32 path rather than std's verbatim prefix.
    let display = path
        .to_str()
        .ok_or_else(|| PlatformError::Invalid("invalid task executable path".into()))?;
    let path = if let Some(unc) = display.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(display.strip_prefix(r"\\?\").unwrap_or(display))
    };
    let xml = task_xml(&path, &current_user_sid()?)?;
    let suffix = u128::from_le_bytes(random_bytes()?);
    let path = std::env::temp_dir().join(format!("jarvis-autostart-{suffix:032x}.xml"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(1)
        .open(&path)?;
    let result = (|| {
        let bytes: Vec<_> = [0xFEFF]
            .into_iter()
            .chain(xml.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        let mut read_lock = OpenOptions::new().read(true).share_mode(1).open(&path)?;
        let mut published = Vec::new();
        (&mut read_lock)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut published)?;
        if published != bytes {
            return Err(PlatformError::Invalid(
                "autostart task XML changed before registration".into(),
            ));
        }
        // Use the locked file's resolved path, so swapping a reparse point in
        // the temporary path cannot redirect the scheduled task import.
        let resolved = locked_xml_path(&read_lock)?;
        let result = run(install_args(&resolved));
        drop(read_lock);
        result
    })();
    let _ = fs::remove_file(&path);
    result
}

fn locked_xml_path(file: &fs::File) -> Result<PathBuf, PlatformError> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED,
    };
    let mut buffer = [0u16; 32768];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(win32("GetFinalPathNameByHandleW(task XML)"));
    }
    let path = OsString::from_wide(&buffer[..length]);
    let path = path
        .to_str()
        .ok_or_else(|| PlatformError::Invalid("invalid task XML path".into()))?;
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        Ok(PathBuf::from(format!(r"\\{unc}")))
    } else {
        Ok(PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path)))
    }
}
pub fn uninstall_autostart_task() -> Result<(), PlatformError> {
    run(uninstall_args())
}

pub fn trigger_autostart_task() -> Result<(), PlatformError> {
    run(trigger_args())
}

pub(crate) fn windows_explorer() -> Result<PathBuf, PlatformError> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
    let mut path = [0u16; 32768];
    let length = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if length == 0 || length >= path.len() {
        return Err(io::Error::last_os_error().into());
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..length])).join("explorer.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_parameters_and_interactive_task_xml() {
        assert_eq!(query_args(), ["/Query", "/TN", "JarvisAuto"]);
        assert_eq!(uninstall_args(), ["/Delete", "/TN", "JarvisAuto", "/F"]);
        assert_eq!(trigger_args(), ["/Run", "/TN", "JarvisAuto"]);
        let executable = Path::new(r"C:\Jarvis & tools\jarvis-daemon.exe");
        let xml = task_xml(executable, "S-1-5-21-123").unwrap();
        for expected in [
            "Jarvis &amp; tools",
            "<LogonTrigger>",
            "<RunLevel>HighestAvailable</RunLevel>",
            "<LogonType>InteractiveToken</LogonType>",
            "<Arguments>--autostart</Arguments>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
        ] {
            assert!(xml.contains(expected), "missing {expected}");
        }
        assert_eq!(
            install_args(Path::new("task with spaces.xml")),
            [
                "/Create",
                "/TN",
                "JarvisAuto",
                "/XML",
                "task with spaces.xml",
                "/F",
            ]
            .map(OsString::from)
        );
    }
}
