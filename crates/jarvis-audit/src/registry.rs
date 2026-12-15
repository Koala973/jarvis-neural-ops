//! Only this module touches the registry. Preserve string bytes (including terminators).
use crate::AuditError;
use serde::{Deserialize, Serialize};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::Registry::*,
};

#[derive(Clone, Copy)]
pub(super) struct Setting(pub &'static str, pub &'static str);

pub(super) const DVR: Setting = Setting(r"HKCU\System\GameConfigStore", "GameDVR_Enabled");
pub(super) const CAPTURE: Setting = Setting(
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR",
    "AppCaptureEnabled",
);
pub(super) const THROTTLE: Setting = Setting(
    r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile",
    "NetworkThrottlingIndex",
);
pub(super) const FTH: Setting = Setting(r"HKLM\SOFTWARE\Microsoft\FTH", "Enabled");
pub(super) const DELIVERY: Setting = Setting(
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\DeliveryOptimization\Config",
    "DODownloadMode",
);
pub(super) const DELIVERY_POLICY: Setting = Setting(
    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
    "DODownloadMode",
);
pub(super) const ACCESSIBILITY: [Setting; 3] = [
    Setting(r"HKCU\Control Panel\Accessibility\StickyKeys", "Flags"),
    Setting(
        r"HKCU\Control Panel\Accessibility\Keyboard Response",
        "Flags",
    ),
    Setting(r"HKCU\Control Panel\Accessibility\ToggleKeys", "Flags"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", deny_unknown_fields)]
pub(super) enum Value {
    MissingKey,
    Absent,
    Dword(u32),
    Sz(Vec<u8>),
    ExpandSz(Vec<u8>),
}

impl Value {
    pub fn flags(&self) -> Result<Option<u32>, AuditError> {
        match self {
            Self::Absent | Self::MissingKey => return Ok(None),
            Self::Sz(bytes) if bytes.len() % 2 == 0 => {
                let digits = self.display();
                if digits.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(n) = digits.parse() {
                        return Ok(Some(n));
                    }
                }
            }
            _ => {}
        }
        Err(AuditError::System(
            "辅助功能 Flags 不是有效的 REG_SZ 十进制整数".into(),
        ))
    }

    pub fn clear_hotkeys(&self) -> Result<Self, AuditError> {
        // ACCESSIBILITY flags share bit 0 (feature) and bit 2 (shortcut).
        const MASK: u32 = 0x5;
        match self.flags()? {
            Some(n) if n & MASK != 0 => Ok(Self::Sz(
                wide(&(n & !MASK).to_string())
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            )),
            _ => Ok(self.clone()),
        }
    }

    pub fn display(&self) -> String {
        match self {
            Self::MissingKey | Self::Absent => "未设置".into(),
            Self::Dword(x) => format!("{x} ({x:#010x})"),
            Self::Sz(bytes) | Self::ExpandSz(bytes) => {
                let units: Vec<_> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .into()
            }
        }
    }

    fn encoded(&self) -> Option<(u32, Vec<u8>)> {
        match self {
            Self::MissingKey | Self::Absent => None,
            Self::Dword(x) => Some((REG_DWORD, x.to_le_bytes().to_vec())),
            Self::Sz(bytes) => Some((REG_SZ, bytes.clone())),
            Self::ExpandSz(bytes) => Some((REG_EXPAND_SZ, bytes.clone())),
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn split(path: &str) -> (HKEY, Vec<u16>) {
    // Paths use internal keys, enumerated subkeys or validated plan GUIDs.
    let (hive, key) = path.split_once('\\').expect("registry path");
    let root = match hive {
        "HKLM" => HKEY_LOCAL_MACHINE,
        "HKCU" => HKEY_CURRENT_USER,
        _ => unreachable!(),
    };
    (root, wide(key))
}

fn check(code: u32, path: &str) -> Result<(), AuditError> {
    match code {
        ERROR_SUCCESS => Ok(()),
        ERROR_ACCESS_DENIED if path.starts_with("HKLM\\") => {
            Err(AuditError::RequiresAdmin(path.into()))
        }
        _ => Err(AuditError::System(format!(
            "{path}: {}",
            std::io::Error::from_raw_os_error(code as i32)
        ))),
    }
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn open(path: &str, access: u32) -> Result<Option<Key>, AuditError> {
    let (root, sub) = split(path);
    let mut h = null_mut();
    let code = unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, access, &mut h) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(code, path)?;
    Ok(Some(Key(h)))
}

pub(super) fn read(path: &str, name: &str) -> Result<Value, AuditError> {
    let Some(key) = open(path, KEY_QUERY_VALUE)? else {
        return Ok(Value::MissingKey);
    };
    let Some((kind, bytes)) = read_raw(&key, path, name)? else {
        return Ok(Value::Absent);
    };
    let len = bytes.len();
    match kind {
        REG_DWORD if len == 4 => Ok(Value::Dword(u32::from_le_bytes(bytes.try_into().unwrap()))),
        REG_SZ => Ok(Value::Sz(bytes)),
        REG_EXPAND_SZ => Ok(Value::ExpandSz(bytes)),
        _ => Err(AuditError::System(format!(
            "{path}\\{name} 类型或长度不支持 ({kind}, {len})"
        ))),
    }
}

fn read_raw(key: &Key, path: &str, name: &str) -> Result<Option<(u32, Vec<u8>)>, AuditError> {
    let n = wide(name);
    let mut kind = 0;
    let mut len = 0;
    let code =
        unsafe { RegQueryValueExW(key.0, n.as_ptr(), null(), &mut kind, null_mut(), &mut len) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(code, path)?;
    if len > 65536 {
        return Err(AuditError::System(format!("{path}\\{name} 数据过长")));
    }
    let mut bytes = vec![0; len.max(1) as usize];
    check(
        unsafe {
            RegQueryValueExW(
                key.0,
                n.as_ptr(),
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            )
        },
        path,
    )?;
    bytes.truncate(len as usize);
    Ok(Some((kind, bytes)))
}

pub(super) fn run_names(path: &str) -> Result<Vec<String>, AuditError> {
    let Some(key) = open(path, KEY_QUERY_VALUE)? else {
        return Ok(vec![]);
    };
    let mut result = vec![];
    let mut buf = vec![0u16; 16_384]; // Maximum value name plus a terminating NUL.
    for index in 0.. {
        let mut len = buf.len() as u32;
        let mut kind = 0;
        let mut size = 0;
        let code = unsafe {
            RegEnumValueW(
                key.0,
                index,
                buf.as_mut_ptr(),
                &mut len,
                null(),
                &mut kind,
                null_mut(),
                &mut size,
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            break;
        }
        check(code, path)?;
        if len > 0 && size > 2 && matches!(kind, REG_SZ | REG_EXPAND_SZ) {
            result.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    Ok(result)
}

fn startup_enabled(value: Option<(u32, Vec<u8>)>) -> bool {
    match value {
        None => true,
        Some((REG_BINARY, data)) => matches!(data.first(), Some(0x02 | 0x06)),
        _ => false,
    }
}

pub(super) fn startup_counts(path: &str, names: &[String]) -> Result<(usize, usize), AuditError> {
    if names.is_empty() {
        return Ok((0, 0));
    }
    let Some(key) = open(path, KEY_QUERY_VALUE)? else {
        return Ok((names.len(), 0));
    };
    // Look up only existing entries. StartupApproved can retain deleted programs.
    let mut enabled = 0;
    for name in names {
        if startup_enabled(read_raw(&key, path, name)?) {
            enabled += 1;
        }
    }
    Ok((enabled, names.len() - enabled))
}

pub(super) fn count(path: &str) -> Result<u32, AuditError> {
    let Some(key) = open(path, KEY_QUERY_VALUE)? else {
        return Ok(0);
    };
    let mut count = 0;
    check(
        unsafe {
            RegQueryInfoKeyW(
                key.0,
                null_mut(),
                null_mut(),
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut count,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        },
        path,
    )?;
    Ok(count)
}

pub(super) fn subkeys(path: &str) -> Result<Vec<String>, AuditError> {
    let Some(key) = open(path, KEY_ENUMERATE_SUB_KEYS)? else {
        return Ok(vec![]);
    };
    let mut result = vec![];
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let code = unsafe {
            RegEnumKeyExW(
                key.0,
                result.len() as u32,
                buf.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            return Ok(result);
        }
        check(code, path)?;
        result.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
}

impl Setting {
    pub fn read(self) -> Result<Value, AuditError> {
        read(self.0, self.1)
    }

    pub fn write(self, value: &Value) -> Result<(), AuditError> {
        let (root, sub) = split(self.0);
        let name = wide(self.1);
        if let Some((kind, bytes)) = value.encoded() {
            let mut h = null_mut();
            check(
                unsafe {
                    RegCreateKeyExW(
                        root,
                        sub.as_ptr(),
                        0,
                        null(),
                        0,
                        KEY_SET_VALUE,
                        null(),
                        &mut h,
                        null_mut(),
                    )
                },
                self.0,
            )?;
            let key = Key(h);
            check(
                unsafe {
                    RegSetValueExW(
                        key.0,
                        name.as_ptr(),
                        0,
                        kind,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                    )
                },
                self.0,
            )?;
        } else if let Some(key) = open(self.0, KEY_SET_VALUE)? {
            let code = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
            if code != ERROR_FILE_NOT_FOUND {
                check(code, self.0)?
            }
            drop(key);
            // Never remove a key with unrelated data.
            if *value == Value::MissingKey && count(self.0)? == 0 && subkeys(self.0)?.is_empty() {
                let code =
                    unsafe { windows_sys::Win32::UI::Shell::SHDeleteEmptyKeyW(root, sub.as_ptr()) };
                if code != ERROR_FILE_NOT_FOUND {
                    check(code, self.0)?
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_approved_only_allows_enabled_or_unlisted_entries() {
        assert!(startup_enabled(None));
        for state in [0x02, 0x06] {
            assert!(startup_enabled(Some((REG_BINARY, vec![state, 0, 0, 0]))));
        }
        for state in [0x00, 0x01, 0x03, 0x04, 0x07, 0xff] {
            assert!(!startup_enabled(Some((REG_BINARY, vec![state, 2, 6, 0]))));
        }
        assert!(!startup_enabled(Some((REG_BINARY, vec![]))));
        assert!(!startup_enabled(Some((REG_DWORD, vec![2, 0, 0, 0]))));
    }

    #[test]
    fn flags_keep_unrelated_bits_and_require_decimal_strings() {
        for (before, after) in [("510", "506"), ("127", "122"), ("5", "0"), ("62", "58")] {
            let sz = |s: &str| Value::Sz(wide(s).into_iter().flat_map(u16::to_le_bytes).collect());
            let v = sz(before);
            assert_eq!(v.flags().unwrap(), Some(before.parse().unwrap()));
            assert_eq!(v.clear_hotkeys().unwrap(), sz(after));
            assert_eq!(sz(after).clear_hotkeys().unwrap(), sz(after));
        }
        for bad in [
            Value::Dword(1),
            Value::Sz(vec![49]),
            Value::Sz(vec![65, 0]),
            Value::ExpandSz(vec![49, 0]),
        ] {
            assert!(bad.clear_hotkeys().is_err());
        }
        assert_eq!(Value::Absent.clear_hotkeys().unwrap(), Value::Absent);
    }
    #[test]
    fn missing_values_delete_and_existing_values_retain_type_and_bytes() {
        for v in [
            Value::MissingKey,
            Value::Absent,
            Value::Dword(u32::MAX),
            Value::Sz(vec![65, 0, 0, 0]),
            Value::ExpandSz(vec![88, 0]),
        ] {
            let restored: Value =
                serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
            assert_eq!(restored, v);
            assert_eq!(
                restored.encoded().is_none(),
                matches!(v, Value::MissingKey | Value::Absent)
            );
        }
        assert_eq!(
            Value::Dword(256).encoded(),
            Some((REG_DWORD, vec![0, 1, 0, 0]))
        );
        assert_eq!(Value::Sz(vec![65, 0, 0, 0]).display(), "A");
    }
}
