use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::Command,
    ptr::{null, null_mut},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

use windows_sys::Win32::{
    Security::{
        DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DUPLICATE, TOKEN_QUERY,
    },
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
        Threading::{
            CreateProcessAsUserW, CreateProcessWithTokenW, GetCurrentProcess, OpenProcess,
            CREATE_UNICODE_ENVIRONMENT, LOGON_WITH_PROFILE, PROCESS_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
        },
    },
    UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_HIDE},
    },
};

use crate::{
    autostart::windows_explorer,
    privilege::{process_token, token_is_elevated},
    wide, win32, Handle, PlatformError,
};

struct Environment(*mut c_void);

impl Environment {
    fn new(token: &Handle) -> Result<Self, PlatformError> {
        let mut address = null_mut();
        if unsafe { CreateEnvironmentBlock(&mut address, token.0, 0) } == 0 {
            return Err(win32("CreateEnvironmentBlock"));
        }
        Ok(Self(address))
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        unsafe { DestroyEnvironmentBlock(self.0) };
    }
}

pub fn launch_unelevated(exe: &Path) -> Result<(), PlatformError> {
    let exe = exe.canonicalize()?;
    let current = process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)?;
    if !token_is_elevated(current.0)? {
        Command::new(&exe).creation_flags(CREATE_NO_WINDOW).spawn()?;
        return Ok(());
    }

    let token = shell_token()?;
    let environment = Environment::new(&token)?;
    if launch(&token, &environment, &exe, None).is_ok() {
        return Ok(());
    }
    // Explorer must itself use the verified desktop token, even when no shell process
    // can handle delegation. Never spawn Explorer with the daemon's elevated token.
    launch(&token, &environment, &windows_explorer()?, Some(&exe))
}

pub fn launch_elevated_self(exe: &Path, args: Option<&str>) -> Result<(), PlatformError> {
    let exe = exe.canonicalize()?;
    let verb = wide("runas");
    let file = wide(&exe);
    let params = args.map(wide);
    let dir = exe.parent().map(wide);
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ref().map_or(null(), |v| v.as_ptr()),
            dir.as_ref().map_or(null(), |v| v.as_ptr()),
            SW_HIDE,
        )
    } as isize;
    if res <= 32 {
        return Err(PlatformError::Invalid(format!(
            "UAC 提权启动未完成（状态码 {res}，用户可能取消了授权提示）"
        )));
    }
    Ok(())
}

fn shell_token() -> Result<Handle, PlatformError> {
    let window = unsafe { GetShellWindow() };
    if window.is_null() {
        return Err(PlatformError::Invalid(
            "no interactive Windows shell is available".into(),
        ));
    }
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0 || pid == 0 {
        return Err(win32("GetWindowThreadProcessId"));
    }
    let shell = Handle::new(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
        "OpenProcess(shell)",
    )?;
    let source = process_token(shell.0, TOKEN_QUERY | TOKEN_DUPLICATE)?;
    if token_is_elevated(source.0)? {
        return Err(PlatformError::Invalid(
            "the Windows desktop shell is elevated".into(),
        ));
    }
    let mut token = null_mut();
    if unsafe {
        DuplicateTokenEx(
            source.0,
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut token,
        )
    } == 0
    {
        return Err(win32("DuplicateTokenEx"));
    }
    Handle::new(token, "DuplicateTokenEx")
}

fn launch(
    token: &Handle,
    environment: &Environment,
    application: &Path,
    explorer_target: Option<&Path>,
) -> Result<(), PlatformError> {
    // Win32's argv parser requires quoting each pathname. Windows filenames cannot
    // include a double quote, and executable paths never end in a separator.
    let mut command = Vec::new();
    for argument in [Some(application), explorer_target].into_iter().flatten() {
        if !command.is_empty() {
            command.push(b' ' as u16);
        }
        command.push(b'"' as u16);
        command.extend(argument.as_os_str().encode_wide());
        command.push(b'"' as u16);
    }
    command.push(0);
    let mut desktop = wide(r"winsta0\default");
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
        ..unsafe { zeroed() }
    };
    let mut child: PROCESS_INFORMATION = unsafe { zeroed() };
    let application = wide(application);
    let success = unsafe {
        if explorer_target.is_some() {
            CreateProcessAsUserW(
                token.0,
                application.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT,
                environment.0,
                null(),
                &startup,
                &mut child,
            )
        } else {
            CreateProcessWithTokenW(
                token.0,
                LOGON_WITH_PROFILE,
                application.as_ptr(),
                command.as_mut_ptr(),
                CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                environment.0,
                null(),
                &startup,
                &mut child,
            )
        }
    };
    if success == 0 {
        return Err(win32(if explorer_target.is_some() {
            "CreateProcessAsUserW(explorer)"
        } else {
            "CreateProcessWithTokenW"
        }));
    }
    let _process = Handle::new(child.hProcess, "launched process");
    let _thread = Handle::new(child.hThread, "launched process thread");
    Ok(())
}
