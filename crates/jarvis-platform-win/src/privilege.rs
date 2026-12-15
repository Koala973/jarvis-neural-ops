use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::HANDLE,
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenElevation, TokenUser,
        TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    },
    System::{
        JobObjects::{
            IsProcessInJob, JobObjectExtendedLimitInformation, QueryInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

use crate::{win32, Handle, LocalAllocation, PlatformError};

pub(crate) fn process_token(process: HANDLE, access: u32) -> Result<Handle, PlatformError> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, access, &mut token) } == 0 {
        return Err(win32("OpenProcessToken"));
    }
    Handle::new(token, "OpenProcessToken")
}

pub(crate) fn token_is_elevated(token: HANDLE) -> Result<bool, PlatformError> {
    let mut elevation: TOKEN_ELEVATION = unsafe { zeroed() };
    let mut returned = 0;
    if unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(win32("GetTokenInformation(TokenElevation)"));
    }
    Ok(elevation.TokenIsElevated != 0)
}

pub fn try_is_elevated() -> Result<bool, PlatformError> {
    process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)
        .and_then(|token| token_is_elevated(token.0))
}

pub fn is_elevated() -> bool {
    try_is_elevated().unwrap_or(false)
}

pub fn current_user_sid() -> Result<String, PlatformError> {
    let token = process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)?;
    user_sid(token.0)
}

pub(crate) fn user_sid(token: HANDLE) -> Result<String, PlatformError> {
    let storage = token_info(token, TokenUser)?;
    let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
    sid_string(user.User.Sid)
}

pub(crate) fn integrity_rid(token: HANDLE) -> Result<u32, PlatformError> {
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL,
    };
    let storage = token_info(token, TokenIntegrityLevel)?;
    let sid = unsafe {
        (*storage.as_ptr().cast::<TOKEN_MANDATORY_LABEL>())
            .Label
            .Sid
    };
    let count = unsafe { *GetSidSubAuthorityCount(sid) };
    if count == 0 {
        return Err(PlatformError::Invalid("missing integrity RID".into()));
    }
    Ok(unsafe { *GetSidSubAuthority(sid, u32::from(count) - 1) })
}

fn token_info(
    token: HANDLE,
    class: windows_sys::Win32::Security::TOKEN_INFORMATION_CLASS,
) -> Result<Vec<usize>, PlatformError> {
    let mut length = 0;
    unsafe { GetTokenInformation(token, class, null_mut(), 0, &mut length) };
    if length == 0 {
        return Err(win32("GetTokenInformation"));
    }
    let mut storage = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token,
            class,
            storage.as_mut_ptr().cast(),
            length,
            &mut length,
        )
    } == 0
    {
        return Err(win32("GetTokenInformation"));
    }
    Ok(storage)
}

pub(crate) fn sid_string(sid: *mut c_void) -> Result<String, PlatformError> {
    let mut value = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut value) } == 0 {
        return Err(win32("ConvertSidToStringSidW"));
    }
    let _allocation = LocalAllocation(value.cast());
    let len = unsafe { (0..).take_while(|offset| *value.add(*offset) != 0).count() };
    Ok(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(value, len)
    }))
}

pub fn is_in_blocking_job() -> bool {
    let mut in_job = 0;
    if unsafe { IsProcessInJob(GetCurrentProcess(), null_mut(), &mut in_job) } == 0 || in_job == 0 {
        return false;
    }
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    let ok = unsafe {
        QueryInformationJobObject(
            null_mut(),
            JobObjectExtendedLimitInformation,
            (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            null_mut(),
        )
    };
    ok == 0
        || limits.BasicLimitInformation.LimitFlags
            & (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)
            == 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn process_token_and_sid_are_readable() {
        let token = super::process_token(unsafe { super::GetCurrentProcess() }, super::TOKEN_QUERY)
            .unwrap();
        assert_eq!(
            super::is_elevated(),
            super::token_is_elevated(token.0).unwrap()
        );
        assert!(super::current_user_sid().unwrap().starts_with("S-1-"));
        let _ = super::is_in_blocking_job();
    }
}
