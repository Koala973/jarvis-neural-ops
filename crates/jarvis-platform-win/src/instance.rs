use std::io;

use jarvis_protocol::{DAEMON_MUTEX_NAME, DAEMON_SHOW_EVENT_NAME};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_PRIVILEGE_NOT_HELD,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::SYNCHRONIZE,
    System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, SetEvent, WaitForSingleObject,
        EVENT_MODIFY_STATE,
    },
};

use crate::{wide, win32, Handle, PlatformError, UserSecurity};

const LOCAL_MUTEX: &str = r"Local\Jarvis_Daemon_Mutex";
const LOCAL_SHOW: &str = r"Local\Jarvis_ShowPanel";

fn denied(error: &PlatformError) -> bool {
    matches!(error, PlatformError::Win32(_, err) if matches!(
        err.raw_os_error(), Some(code) if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_PRIVILEGE_NOT_HELD as i32
    ))
}

pub struct SingleInstanceGuard {
    _handle: Handle,
    local: bool,
}

impl SingleInstanceGuard {
    /// Returns None when another process already owns the instance name.
    pub fn acquire() -> Result<Option<Self>, PlatformError> {
        let security = UserSecurity::new(false)?;
        match Self::create(DAEMON_MUTEX_NAME, false, &security) {
            Err(error) if denied(&error) => Self::create(LOCAL_MUTEX, true, &security),
            result => result,
        }
    }

    fn create(
        name: &str,
        local: bool,
        security: &UserSecurity,
    ) -> Result<Option<Self>, PlatformError> {
        let name = wide(name);
        let raw = unsafe { CreateMutexW(&security.attributes(), 0, name.as_ptr()) };
        let code = unsafe { GetLastError() };
        if raw.is_null()
            && code == ERROR_ACCESS_DENIED
            && Handle::new(
                unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) },
                "OpenMutexW",
            )
            .is_ok()
        {
            return Ok(None);
        }
        if raw.is_null() {
            return Err(PlatformError::Win32(
                "CreateMutexW",
                io::Error::from_raw_os_error(code as i32),
            ));
        }
        let handle = Handle::new(raw, "CreateMutexW")?;
        Ok((code != ERROR_ALREADY_EXISTS).then_some(Self {
            _handle: handle,
            local,
        }))
    }

    pub fn show_panel_signal(&self) -> Result<ShowPanelSignal, PlatformError> {
        let security = UserSecurity::new(false)?;
        let name = if self.local {
            LOCAL_SHOW
        } else {
            DAEMON_SHOW_EVENT_NAME
        };
        match ShowPanelSignal::create(name, &security) {
            Err(error) if !self.local && denied(&error) => {
                ShowPanelSignal::create(LOCAL_SHOW, &security)
            }
            result => result,
        }
    }
}

pub struct ShowPanelSignal(Handle);

impl ShowPanelSignal {
    fn create(name: &str, security: &UserSecurity) -> Result<Self, PlatformError> {
        let raw = unsafe { CreateEventW(&security.attributes(), 0, 0, wide(name).as_ptr()) };
        Ok(Self(Handle::new(raw, "CreateEventW")?))
    }

    pub fn notify() -> Result<(), PlatformError> {
        for name in [DAEMON_SHOW_EVENT_NAME, LOCAL_SHOW] {
            let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wide(name).as_ptr()) };
            if let Ok(handle) = Handle::new(raw, "OpenEventW") {
                if unsafe { SetEvent(handle.0) } != 0 {
                    return Ok(());
                }
            }
        }
        Err(win32("notify Jarvis ShowPanel event"))
    }

    pub fn poll(&self) -> Result<bool, PlatformError> {
        match unsafe { WaitForSingleObject(self.0 .0, 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(win32("WaitForSingleObject(ShowPanel)")),
        }
    }
}
