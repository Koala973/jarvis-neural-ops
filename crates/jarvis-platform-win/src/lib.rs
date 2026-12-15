//! Platform primitives used by the Jarvis daemon and desktop client.

#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod instance;
#[cfg_attr(not(windows), path = "named_pipe_unix.rs")]
pub mod named_pipe;
#[cfg(windows)]
mod nvml;
#[cfg(windows)]
pub mod privilege;
pub mod telemetry;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod user_launch;

#[cfg(windows)]
use std::{
    ffi::{c_void, OsStr},
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};

use thiserror::Error;
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT},
};

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("{0}: {1}")]
    Win32(&'static str, #[source] io::Error),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[cfg(windows)]
fn win32(operation: &'static str) -> PlatformError {
    PlatformError::Win32(operation, io::Error::last_os_error())
}

#[cfg(windows)]
fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
struct Handle(HANDLE);

#[cfg(windows)]
impl Handle {
    fn new(raw: HANDLE, operation: &'static str) -> Result<Self, PlatformError> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return Err(win32(operation));
        }
        Ok(Self(raw))
    }
}

// An owned Windows kernel handle has no thread affinity. No raw handle is exposed.
#[cfg(windows)]
unsafe impl Send for Handle {}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[cfg(windows)]
pub fn random_bytes<const N: usize>() -> Result<[u8; N], PlatformError> {
    let mut bytes = [0; N];
    let count = u32::try_from(N)
        .map_err(|_| PlatformError::Invalid("random buffer is too large".into()))?;
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            count,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(PlatformError::Invalid(format!(
            "BCryptGenRandom: NTSTATUS {status:#010x}"
        )));
    }
    Ok(bytes)
}

/// Renames a flushed file on the same volume. With replace off, an existing target wins.
#[cfg(windows)]
pub fn atomic_rename(source: &Path, target: &Path, replace: bool) -> io::Result<()> {
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    if unsafe { MoveFileExW(wide(source).as_ptr(), wide(target).as_ptr(), flags) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

static CONSOLE_STOP: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
unsafe extern "system" fn on_console_control(event: u32) -> i32 {
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        CONSOLE_STOP.store(true, Ordering::Relaxed);
        1
    } else {
        0
    }
}

#[cfg(windows)]
pub fn install_console_stop_handler() -> Result<(), PlatformError> {
    if unsafe { SetConsoleCtrlHandler(Some(on_console_control), 1) } == 0 {
        return Err(win32("SetConsoleCtrlHandler"));
    }
    Ok(())
}

pub fn console_stop_requested() -> bool {
    CONSOLE_STOP.load(Ordering::Relaxed)
}

#[cfg(windows)]
struct LocalAllocation(*mut c_void);

#[cfg(windows)]
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::LocalFree(self.0) };
    }
}

#[cfg(windows)]
struct UserSecurity(LocalAllocation);

#[cfg(windows)]
impl UserSecurity {
    fn new(owner: bool) -> Result<Self, PlatformError> {
        let sid = privilege::current_user_sid()?;
        let ownership = if owner {
            format!("O:{sid}")
        } else {
            String::new()
        };
        let sddl = wide(format!(
            "{ownership}D:P(A;;GA;;;SY)(A;;GA;;;{sid})S:(ML;;NW;;;ME)"
        ));
        Self::from_sddl(&sddl)
    }

    fn from_sddl(sddl: &[u16]) -> Result<Self, PlatformError> {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        let mut descriptor = null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(win32(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW",
            ));
        }
        Ok(Self(LocalAllocation(descriptor)))
    }

    fn attributes(&self) -> windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0 .0,
            bInheritHandle: 0,
        }
    }
}

/// Replace inherited and explicit access with a protected, user-specific DACL.
#[cfg(windows)]
pub fn protect_user_path(path: &Path) -> Result<(), PlatformError> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::{
        Security::{
            Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT},
            GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION,
        },
        Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let metadata = path.symlink_metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(PlatformError::Invalid(
            "refusing to change ACL on a reparse point".into(),
        ));
    }
    let sid = privilege::current_user_sid()?;
    let flags = if metadata.is_dir() { "OICI" } else { "" };
    let security = UserSecurity::from_sddl(&wide(format!(
        "D:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)(A;{flags};FA;;;{sid})"
    )))?;
    let (mut present, mut dacl, mut defaulted) = (0, null_mut(), 0);
    if unsafe { GetSecurityDescriptorDacl(security.0 .0, &mut present, &mut dacl, &mut defaulted) }
        == 0
    {
        return Err(win32("GetSecurityDescriptorDacl"));
    }
    if present == 0 || dacl.is_null() {
        return Err(PlatformError::Invalid("missing user DACL".into()));
    }
    let result = unsafe {
        SetNamedSecurityInfoW(
            wide(path).as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null_mut(),
        )
    };
    if result != 0 {
        return Err(PlatformError::Win32(
            "SetNamedSecurityInfoW",
            io::Error::from_raw_os_error(result as i32),
        ));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
#[cfg(windows)]
fn protected_paths_have_only_three_explicit_full_access_entries() {
    use windows_sys::Win32::Security::{
        Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT},
        GetAce, GetSecurityDescriptorControl, ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION,
        SE_DACL_PROTECTED,
    };
    let dir = std::env::temp_dir().join(format!("jarvis-acl-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("ipc.token");
    std::fs::write(&file, []).unwrap();
    for path in [&dir, &file] {
        protect_user_path(path).unwrap();
        let (mut descriptor, mut acl) = (null_mut(), null_mut());
        assert_eq!(
            unsafe {
                GetNamedSecurityInfoW(
                    wide(path).as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    &mut acl,
                    null_mut(),
                    &mut descriptor,
                )
            },
            0
        );
        let _allocation = LocalAllocation(descriptor);
        let (mut control, mut revision) = (0, 0);
        assert_ne!(
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
            0
        );
        assert_ne!(control & SE_DACL_PROTECTED, 0);
        assert_eq!(unsafe { (*acl).AceCount }, 3);
        let mut sids = Vec::new();
        for i in 0..3 {
            let mut ptr = null_mut();
            assert_ne!(unsafe { GetAce(acl, i, &mut ptr) }, 0);
            let ace = ptr.cast::<ACCESS_ALLOWED_ACE>();
            assert_eq!(unsafe { (*ace).Header.AceType }, 0);
            assert_eq!(
                unsafe { (*ace).Mask },
                windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS
            );
            sids.push(
                privilege::sid_string(unsafe { std::ptr::addr_of_mut!((*ace).SidStart).cast() })
                    .unwrap(),
            );
        }
        for expected in [
            "S-1-5-18".into(),
            "S-1-5-32-544".into(),
            privilege::current_user_sid().unwrap(),
        ] {
            assert!(sids.contains(&expected));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(not(windows))]
pub use unix::*;
