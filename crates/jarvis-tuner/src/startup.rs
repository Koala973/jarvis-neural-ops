use crate::{system, Journal, TunerError};
use jarvis_protocol::{LedgerCategory, StartupItemEntry, TunerActionResult};
use serde::{Deserialize, Serialize};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const BACKUP: &str = r"Software\Jarvis\DisabledStartup";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    User,
    Machine,
    Backup,
    MachineCopy,
}
impl Key {
    fn path(self) -> (HKEY, &'static str) {
        match self {
            Self::User => (HKEY_CURRENT_USER, RUN),
            Self::Machine => (HKEY_LOCAL_MACHINE, RUN),
            Self::Backup => (HKEY_CURRENT_USER, BACKUP),
            Self::MachineCopy => (HKEY_LOCAL_MACHINE, BACKUP),
        }
    }
    fn scope(self) -> &'static str {
        if self == Self::Machine {
            "HKLM"
        } else {
            "HKCU"
        }
    }
}

fn parse_id(id: &str) -> Result<(Key, &str), TunerError> {
    let (scope, name) = id.split_once(':').ok_or_else(|| system("启动项 ID 无效"))?;
    if name.is_empty() || name.contains('\0') {
        return Err(system("启动项名称无效"));
    }
    match scope {
        "HKCU" => Ok((Key::User, name)),
        "HKLM" => Ok((Key::Machine, name)),
        _ => Err(system("启动项位置无效")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Command {
    kind: u32,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    enabled: bool,
    command: Command,
}

impl State {
    fn parse(value: &str) -> Result<Self, TunerError> {
        let state: Self = serde_json::from_str(value).map_err(system)?;
        if !matches!(state.command.kind, REG_SZ | REG_EXPAND_SZ)
            || state.command.text.contains('\0')
        {
            return Err(system("启动项回滚数据无效"));
        }
        Ok(state)
    }
}

trait Registry {
    fn read(&self, key: Key, name: &str) -> Result<Option<Command>, TunerError>;
    fn write(&self, key: Key, name: &str, value: &Command) -> Result<(), TunerError>;
    fn delete(&self, key: Key, name: &str) -> Result<(), TunerError>;
}

struct Windows;
struct Handle(HKEY);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn check(code: u32) -> Result<(), TunerError> {
    match code {
        ERROR_SUCCESS => Ok(()),
        ERROR_ACCESS_DENIED => Err(TunerError::RequiresAdmin("注册表访问被拒绝".into())),
        _ => Err(system(std::io::Error::from_raw_os_error(code as i32))),
    }
}

fn open(key: Key, write: bool) -> Result<Option<Handle>, TunerError> {
    let (root, path) = key.path();
    let mut h = null_mut();
    let code = unsafe {
        if write {
            RegCreateKeyExW(
                root,
                wide(path).as_ptr(),
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut h,
                null_mut(),
            )
        } else {
            RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_QUERY_VALUE, &mut h)
        }
    };
    if code == ERROR_FILE_NOT_FOUND && !write {
        return Ok(None);
    }
    check(code)?;
    Ok(Some(Handle(h)))
}

impl Registry for Windows {
    fn read(&self, key: Key, name: &str) -> Result<Option<Command>, TunerError> {
        let Some(h) = open(key, false)? else {
            return Ok(None);
        };
        let name = wide(name);
        let mut size = 0;
        let mut kind = 0;
        let code = unsafe {
            RegQueryValueExW(h.0, name.as_ptr(), null(), &mut kind, null_mut(), &mut size)
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(code)?;
        if size > 1024 * 1024 {
            return Err(system("启动命令过长"));
        }
        let mut data = vec![0u16; size as usize / 2 + 1];
        check(unsafe {
            RegQueryValueExW(
                h.0,
                name.as_ptr(),
                null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut size,
            )
        })?;
        if !matches!(kind, REG_SZ | REG_EXPAND_SZ) || size % 2 != 0 {
            return Err(system("不支持的启动项类型"));
        }
        let units = &data[..size as usize / 2];
        let text = String::from_utf16(units.strip_suffix(&[0]).unwrap_or(units)).map_err(system)?;
        if text.contains('\0') {
            return Err(system("启动命令含内嵌空字符"));
        }
        Ok(Some(Command { kind, text }))
    }
    fn write(&self, key: Key, name: &str, value: &Command) -> Result<(), TunerError> {
        let h = open(key, true)?.ok_or_else(|| system("无法写入注册表"))?;
        let data = wide(&value.text);
        check(unsafe {
            RegSetValueExW(
                h.0,
                wide(name).as_ptr(),
                0,
                value.kind,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        })
    }
    fn delete(&self, key: Key, name: &str) -> Result<(), TunerError> {
        let h = open(key, true)?.ok_or_else(|| system("无法打开注册表"))?;
        check(unsafe { RegDeleteValueW(h.0, wide(name).as_ptr()) })
    }
}

fn names(key: Key) -> Vec<String> {
    let Ok(Some(h)) = open(key, false) else {
        return Vec::new();
    };
    let mut buf = vec![0u16; 16384];
    let mut names = Vec::new();
    for i in 0..u32::MAX {
        let mut n = buf.len() as u32;
        let code = unsafe {
            RegEnumValueW(
                h.0,
                i,
                buf.as_mut_ptr(),
                &mut n,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if code != ERROR_SUCCESS {
            break;
        }
        if let Ok(name) = String::from_utf16(&buf[..n as usize]) {
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

pub fn list() -> Vec<StartupItemEntry> {
    let mut items = Vec::new();
    for key in [Key::User, Key::Machine, Key::Backup] {
        for value in names(key) {
            let enabled = key != Key::Backup;
            let id = if enabled {
                format!("{}:{value}", key.scope())
            } else {
                value.clone()
            };
            let Ok((scope, name)) = parse_id(&id) else {
                continue;
            };
            let Ok(Some(command)) = Windows.read(key, &value) else {
                continue;
            };
            if !enabled && !matches!(Windows.read(scope, name), Ok(None)) {
                continue;
            }
            items.push(StartupItemEntry {
                name: name.into(),
                id,
                command: command.text,
                enabled,
                location: format!(r"{}\{}", scope.scope(), RUN),
                requires_admin: scope == Key::Machine,
            });
        }
    }
    items
}

fn ensure(reg: &impl Registry, key: Key, name: &str, command: &Command) -> Result<(), TunerError> {
    match reg.read(key, name)? {
        Some(existing) if existing != *command => {
            return Err(system("已有不同启动命令，已阻止覆盖"))
        }
        Some(_) => return Ok(()),
        None => reg.write(key, name, command)?,
    }
    if reg.read(key, name)?.as_ref() != Some(command) {
        return Err(system("启动命令写入校验失败，已保留原值"));
    }
    Ok(())
}

fn protected_startup(name: &str, command: &str) -> bool {
    fn protected(value: &str) -> bool {
        let base = value
            .trim()
            .trim_matches('"')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        matches!(
            base.strip_suffix(".exe").unwrap_or(&base),
            "securityhealth"
                | "securityhealthsystray"
                | "windowsdefender"
                | "windows defender"
                | "msmpeng"
                | "rtkauduservice"
                | "rtkauduservice64"
                | "explorer"
                | "ctfmon"
                | "cindy"
                | "jarvis"
                | "jarvis-daemon"
                | "jarvis-ui"
                | "jarvis-gateway"
                | "agy"
                | "antigravity"
                | "orca"
                | "codex"
                | "claude"
        )
    }
    let command = command.trim_start();
    let exe = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split('"').next().unwrap_or_default()
    } else {
        // Run also contains unquoted paths with spaces.
        let lower = command.to_ascii_lowercase();
        lower
            .match_indices(".exe")
            .map(|(i, _)| i + 4)
            .find(|&end| lower[end..].is_empty() || lower[end..].starts_with(char::is_whitespace))
            .map_or_else(
                || command.split_whitespace().next().unwrap_or_default(),
                |end| &command[..end],
            )
    };
    protected(name) || protected(exe)
}

// Always verify the destination before deleting the source. A partial copy
// can be retried. Machine Run values may never be sourced solely from HKCU.
fn transition(reg: &impl Registry, id: &str, desired: &State) -> Result<(), TunerError> {
    let (scope, name) = parse_id(id)?;
    let command = &desired.command;
    if !desired.enabled && protected_startup(name, &command.text) {
        return Err(system("禁止禁用安全软件、系统组件或宿主代理"));
    }
    let disabling_machine = scope == Key::Machine && !desired.enabled;
    if disabling_machine
        && reg
            .read(Key::MachineCopy, id)?
            .is_some_and(|copy| copy != *command)
    {
        return Err(system("已有不同系统启动项备份，已阻止覆盖"));
    }
    let ((src, from), (dst, to)) = if desired.enabled {
        ((Key::Backup, id), (scope, name))
    } else {
        ((scope, name), (Key::Backup, id))
    };
    match reg.read(src, from)? {
        Some(current) if current == *command => (),
        None if reg.read(dst, to)?.as_ref() == Some(command) => return Ok(()),
        _ => return Err(system("原启动命令已更改，取消操作")),
    }
    if scope == Key::Machine
        && desired.enabled
        && reg.read(Key::MachineCopy, id)?.as_ref() != Some(command)
    {
        return Err(system("系统启动项备份未经验证，已阻止还原"));
    }
    ensure(reg, dst, to, command)?;
    if disabling_machine {
        ensure(reg, Key::MachineCopy, id, command)?;
    }
    if reg.read(src, from)?.as_ref() != Some(command) {
        return Err(system("原启动命令已更改，已保留两份数据"));
    }
    if disabling_machine && reg.read(Key::MachineCopy, id)?.as_ref() != Some(command) {
        return Err(system("系统启动项备份校验失败，已保留原值"));
    }
    reg.delete(src, from)?;
    if desired.enabled && scope == Key::Machine {
        reg.delete(Key::MachineCopy, id)?;
    }
    Ok(())
}

pub fn set(id: &str, enabled: bool, journal: &Journal) -> Result<TunerActionResult, TunerError> {
    let (scope, name) = parse_id(id)?;
    let run = Windows.read(scope, name)?;
    let backup = Windows.read(Key::Backup, id)?;
    let before = run.is_some();
    let command = run
        .or(backup.clone())
        .ok_or_else(|| TunerError::NotFound(id.into()))?;
    if before == enabled && !(before && backup.is_some()) {
        return Ok(journal.result("启动项状态无需更改", None));
    }
    let previous = State {
        enabled: before,
        command: command.clone(),
    };
    let next = State { enabled, command };
    transition(&Windows, id, &next)?;
    if before == enabled {
        return Ok(journal.result("已清理重复备份", None));
    }
    let title = if enabled {
        "启用启动项"
    } else {
        "禁用启动项"
    };
    let entry = journal
        .record(
            LedgerCategory::StartupItem,
            title,
            id,
            Some(serde_json::to_string(&previous).map_err(system)?),
            serde_json::to_string(&next).map_err(system)?,
        )
        .or_else(|err| crate::compensate(err, transition(&Windows, id, &previous)))?;
    Ok(journal.result(&format!("已{title} {name}"), entry))
}

pub fn restore(id: &str, previous: &str, applied: &str) -> Result<(), TunerError> {
    let prev = State::parse(previous)?;
    let next = State::parse(applied)?;
    if prev.enabled == next.enabled || prev.command != next.command {
        return Err(system("启动项回滚记录不一致"));
    }
    transition(&Windows, id, &prev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
    };

    #[derive(Default)]
    struct Fake {
        values: RefCell<HashMap<(Key, String), Command>>,
        fail_write: Cell<Option<Key>>,
        fail_delete: Cell<bool>,
        lose_machine_copy: Cell<bool>,
    }
    impl Registry for Fake {
        fn read(&self, key: Key, name: &str) -> Result<Option<Command>, TunerError> {
            if key == Key::Machine
                && self.lose_machine_copy.get()
                && self
                    .values
                    .borrow()
                    .contains_key(&(Key::Backup, format!("HKLM:{name}")))
            {
                self.values
                    .borrow_mut()
                    .remove(&(Key::MachineCopy, format!("HKLM:{name}")));
            }
            Ok(self.values.borrow().get(&(key, name.into())).cloned())
        }
        fn write(&self, key: Key, name: &str, value: &Command) -> Result<(), TunerError> {
            if self.fail_write.get() == Some(key) {
                return Err(system("write"));
            }
            self.values
                .borrow_mut()
                .insert((key, name.into()), value.clone());
            Ok(())
        }
        fn delete(&self, key: Key, name: &str) -> Result<(), TunerError> {
            if self.fail_delete.get() {
                return Err(system("delete"));
            }
            self.values.borrow_mut().remove(&(key, name.into()));
            Ok(())
        }
    }
    fn state(enabled: bool) -> State {
        State {
            enabled,
            command: Command {
                kind: REG_EXPAND_SZ,
                text: r#""%ProgramFiles%\程序\App.exe" --arg="a b""#.into(),
            },
        }
    }
    #[test]
    fn rollback_preserves_scope_type_and_command() {
        let reg = Fake::default();
        for key in [Key::User, Key::Machine] {
            reg.write(key, "应用:1", &state(true).command).unwrap();
        }
        for id in ["HKLM:应用:1", "HKCU:应用:1"] {
            let (key, name) = parse_id(id).unwrap();
            let original = State::parse(&serde_json::to_string(&state(true)).unwrap()).unwrap();
            transition(&reg, id, &state(false)).unwrap();
            assert_eq!(reg.read(key, name).unwrap(), None);
            assert_eq!(
                reg.read(Key::Backup, id).unwrap(),
                Some(original.command.clone())
            );
            transition(&reg, id, &original).unwrap();
            transition(&reg, id, &original).unwrap();
            assert_eq!(reg.read(key, name).unwrap(), Some(original.command));
            assert_eq!(reg.read(Key::Backup, id).unwrap(), None);
            assert_eq!(reg.read(Key::MachineCopy, id).unwrap(), None);
        }
        assert_eq!(reg.values.borrow().len(), 2);
        assert!(parse_id("HKCU:app\0x").is_err());
        assert!(parse_id("OTHER:app").is_err());
        assert!(State::parse(r#"{"enabled":true,"command":{"kind":3,"text":"X"}}"#).is_err());
    }
    #[test]
    fn partial_copy_is_retryable_and_does_not_drop_source() {
        let reg = Fake::default();
        let id = "HKCU:app";
        let cmd = state(true).command;
        reg.write(Key::User, "app", &cmd).unwrap();
        reg.fail_write.set(Some(Key::Backup));
        assert!(transition(&reg, id, &state(false)).is_err());
        assert_eq!(reg.read(Key::User, "app").unwrap(), Some(cmd.clone()));
        reg.fail_write.set(None);
        reg.fail_delete.set(true);
        assert!(transition(&reg, id, &state(false)).is_err());
        assert_eq!(reg.values.borrow().len(), 2);
        reg.fail_delete.set(false);
        transition(&reg, id, &state(false)).unwrap();
        reg.fail_write.set(Some(Key::User));
        assert!(transition(&reg, id, &state(true)).is_err());
        assert_eq!(reg.read(Key::Backup, id).unwrap(), Some(cmd));
    }
    #[test]
    fn changed_run_value_and_untrusted_machine_backup_are_blocked() {
        let reg = Fake::default();
        let id = "HKLM:app";
        reg.write(Key::Backup, id, &state(false).command).unwrap();
        assert!(transition(&reg, id, &state(true)).is_err());
        assert_eq!(reg.read(Key::Machine, "app").unwrap(), None);
        let other = Command {
            kind: REG_SZ,
            text: "new".into(),
        };
        reg.write(Key::User, "app", &other).unwrap();
        reg.write(Key::Backup, "HKCU:app", &state(false).command)
            .unwrap();
        assert!(transition(&reg, "HKCU:app", &state(true)).is_err());
        assert_eq!(reg.read(Key::User, "app").unwrap(), Some(other));
    }

    #[test]
    fn protected_names_and_executables_cannot_be_disabled() {
        for (name, text) in [
            ("SecurityHealth", "other.exe"),
            ("Cindy", "other.exe"),
            ("alias", r#""C:\Program Files\Agent\CINDY.EXE" --start"#),
            ("alias", r"C:\Program Files\Agent\jarvis-daemon.exe /run"),
            ("alias", r"%windir%\System32\SecurityHealthSystray.exe"),
            ("alias", "codex --start"),
        ] {
            for scope in [Key::Machine, Key::User] {
                let reg = Fake::default();
                let mut next = state(false);
                next.command.text = text.into();
                reg.write(scope, name, &next.command).unwrap();
                assert!(transition(&reg, &format!("{}:{name}", scope.scope()), &next).is_err());
                assert_eq!(reg.read(scope, name).unwrap(), Some(next.command));
                assert_eq!(reg.values.borrow().len(), 1);
            }
        }
    }

    #[test]
    fn machine_disable_requires_matching_backup_until_delete() {
        let reg = Fake::default();
        let id = "HKLM:app";
        let cmd = state(false).command;
        reg.write(Key::Machine, "app", &cmd).unwrap();
        let other = Command {
            kind: REG_SZ,
            text: cmd.text.clone(),
        };
        reg.write(Key::MachineCopy, id, &other).unwrap();
        assert!(transition(&reg, id, &state(false)).is_err());
        assert_eq!(reg.read(Key::MachineCopy, id).unwrap(), Some(other));
        assert_eq!(reg.read(Key::Backup, id).unwrap(), None);
        reg.delete(Key::MachineCopy, id).unwrap();
        reg.fail_write.set(Some(Key::MachineCopy));
        assert!(transition(&reg, id, &state(false)).is_err());
        reg.fail_write.set(None);
        reg.lose_machine_copy.set(true);
        assert!(transition(&reg, id, &state(false)).is_err());
        assert_eq!(reg.read(Key::Machine, "app").unwrap(), Some(cmd.clone()));
        reg.lose_machine_copy.set(false);
        transition(&reg, id, &state(false)).unwrap();
        assert_eq!(reg.read(Key::MachineCopy, id).unwrap(), Some(cmd));
        assert_eq!(reg.read(Key::Machine, "app").unwrap(), None);
    }
}
