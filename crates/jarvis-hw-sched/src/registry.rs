use crate::HwSchedError;
use std::{io, ptr::null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn check(code: u32, path: &str) -> Result<(), HwSchedError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(HwSchedError::Win32(format!(
            "{path}: {}",
            io::Error::from_raw_os_error(code as i32)
        )))
    }
}

pub(super) fn dword(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut len = 4;
    let code = unsafe {
        RegGetValueW(
            root,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            std::ptr::from_mut(&mut value).cast(),
            &mut len,
        )
    };
    (code == ERROR_SUCCESS && len == 4).then_some(value)
}

pub(super) fn string(root: HKEY, path: &str, name: &str) -> Result<Option<String>, HwSchedError> {
    let (key, value) = (wide(path), wide(name));
    let mut len = 0;
    let code = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut len,
        )
    };
    if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    check(code, path)?;
    if len > 16 * 1024 * 1024 {
        return Err(HwSchedError::Win32("registry value too large".into()));
    }
    let mut data = vec![0u16; len as usize / 2 + 1];
    len = (data.len() * 2) as u32;
    let code = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut len,
        )
    };
    check(code, path)?;
    data.truncate(len as usize / 2);
    if data.last() == Some(&0) {
        data.pop();
    }
    String::from_utf16(&data)
        .map(Some)
        .map_err(|e| HwSchedError::Win32(e.to_string()))
}

// Only HKCU is writable. Missing values are distinct from empty REG_SZ strings.
pub(super) fn write(path: &str, name: &str, value: Option<&str>) -> Result<(), HwSchedError> {
    let (key, name) = (wide(path), wide(name));
    let code = if let Some(s) = value {
        let data = wide(s);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(());
        }
        result
    };
    check(code, path)
}

pub(super) fn adapter_keys() -> Vec<String> {
    const CLASS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut handle = null_mut();
    if unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(CLASS).as_ptr(),
            0,
            KEY_ENUMERATE_SUB_KEYS,
            &mut handle,
        )
    } != ERROR_SUCCESS
    {
        return Vec::new();
    }
    let mut paths = Vec::new();
    let mut buffer = [0u16; 256];
    for i in 0.. {
        let mut len = buffer.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                handle,
                i,
                buffer.as_mut_ptr(),
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        } != ERROR_SUCCESS
        {
            break;
        }
        let name = String::from_utf16_lossy(&buffer[..len as usize]);
        if name.len() == 4 && name.bytes().all(|b| b.is_ascii_digit()) {
            paths.push(format!(r"{CLASS}\{name}"));
        }
    }
    unsafe { RegCloseKey(handle) };
    paths.sort();
    paths
}
