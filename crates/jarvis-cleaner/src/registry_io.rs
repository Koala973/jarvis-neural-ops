//! Registry access for the cleaner. Treat unreadable data as unknown and never
//! delete an incomplete snapshot. Keep arbitrary value types as opaque bytes.
use crate::CleanerError;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS},
    System::Registry::*,
};

// Rollback holds the ledger writer lock. Never wait on it in reverse order.
static MUTATION: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn status(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}
fn invalid() -> io::Error {
    io::Error::other("注册表项不可安全读取或已变化")
}
fn valid_part(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\\', '\0']) && s != "." && s != ".."
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RawValue {
    kind: u32,
    bytes: Vec<u8>,
}
impl RawValue {
    pub fn text(&self) -> Option<String> {
        if !matches!(self.kind, REG_SZ | REG_EXPAND_SZ) || !self.bytes.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<_> = self
            .bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let s = String::from_utf16(&units).ok()?;
        let s = s.trim_end_matches('\0');
        (!s.contains('\0')).then(|| s.to_owned())
    }
}

pub(crate) struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl Key {
    fn child(parent: HKEY, name: &str, access: u32) -> io::Result<Self> {
        if !valid_part(name) {
            return Err(invalid());
        }
        let mut key = null_mut();
        // Open the link itself at every level, never its destination.
        status(unsafe {
            RegOpenKeyExW(
                parent,
                wide(name).as_ptr(),
                REG_OPTION_OPEN_LINK,
                access | KEY_READ,
                &mut key,
            )
        })?;
        let key = Self(key);
        if key.raw("SymbolicLinkValue")?.is_some() {
            return Err(invalid());
        }
        Ok(key)
    }
    fn access(hive: &str, path: &str, access: u32) -> io::Result<Self> {
        let root = match hive {
            "HKCU" => HKEY_CURRENT_USER,
            "HKLM" => HKEY_LOCAL_MACHINE,
            _ => return Err(invalid()),
        };
        let mut key = None;
        let mut parts = path.split('\\').peekable();
        while let Some(part) = parts.next() {
            key = Some(Self::child(
                key.as_ref().map_or(root, |k: &Key| k.0),
                part,
                if parts.peek().is_none() { access } else { 0 },
            )?);
        }
        key.ok_or_else(invalid)
    }
    pub fn open(hive: &str, path: &str) -> io::Result<Self> {
        Self::access(hive, path, 0)
    }
    pub fn sub(&self, name: &str) -> io::Result<Self> {
        Self::child(self.0, name, 0)
    }
    pub fn names(&self, values: bool) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        let mut buf = vec![0u16; if values { 16384 } else { 256 }];
        for index in 0..=32768 {
            let mut len = buf.len() as u32;
            let code = unsafe {
                if values {
                    RegEnumValueW(
                        self.0,
                        index,
                        buf.as_mut_ptr(),
                        &mut len,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                } else {
                    RegEnumKeyExW(
                        self.0,
                        index,
                        buf.as_mut_ptr(),
                        &mut len,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                }
            };
            if code == ERROR_NO_MORE_ITEMS {
                return Ok(names);
            }
            status(code)?;
            names.push(String::from_utf16(&buf[..len as usize]).map_err(|_| invalid())?);
        }
        Err(invalid())
    }
    pub fn raw(&self, name: &str) -> io::Result<Option<RawValue>> {
        if name.contains('\0') {
            return Err(invalid());
        }
        let name = wide(name);
        let mut len = 0;
        let mut kind = 0;
        let code = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                null_mut(),
                &mut len,
            )
        };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status(code)?;
        if len > 1024 * 1024 {
            return Err(invalid());
        }
        let mut bytes = vec![0; len as usize];
        status(unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            )
        })?;
        bytes.truncate(len as usize);
        Ok(Some(RawValue { kind, bytes }))
    }
    pub fn string(&self, name: &str) -> io::Result<String> {
        match self.raw(name)? {
            None => Ok(String::new()),
            Some(v) => v.text().ok_or_else(invalid),
        }
    }
    pub fn number(&self, name: &str) -> io::Result<u32> {
        match self.raw(name)? {
            None => Ok(0),
            Some(v) if v.kind == REG_DWORD => Ok(u32::from_le_bytes(
                v.bytes.try_into().map_err(|_| invalid())?,
            )),
            _ => Err(invalid()),
        }
    }
}

// Only the OS operations vary. Backup, validation, delete and rollback use
// exactly the same implementation against Windows and the in-memory test hive.
trait RegistryKey: Sized {
    fn access(hive: &str, path: &str, access: u32) -> io::Result<Self>;
    fn child(&self, name: &str, access: u32) -> io::Result<Self>;
    fn names(&self, values: bool) -> io::Result<Vec<String>>;
    fn raw(&self, name: &str) -> io::Result<Option<RawValue>>;
    fn create(&self, name: &str) -> io::Result<Self>;
    fn set(&self, name: &str, v: &RawValue) -> io::Result<()>;
    fn delete_value(&self, name: &str) -> io::Result<()>;
    fn delete_leaf(&self, name: &str) -> io::Result<()>;

    fn open(hive: &str, path: &str) -> io::Result<Self> {
        Self::access(hive, path, 0)
    }
    fn writable_child(&self, name: &str) -> io::Result<Self> {
        match self.child(name, KEY_WRITE) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.create(name),
            result => result,
        }
    }
    fn put(&self, name: &str, v: &RawValue) -> io::Result<()> {
        if let Some(current) = self.raw(name)? {
            return if current == *v {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        self.set(name, v)
    }
}

impl RegistryKey for Key {
    fn access(hive: &str, path: &str, access: u32) -> io::Result<Self> {
        Key::access(hive, path, access)
    }
    fn child(&self, name: &str, access: u32) -> io::Result<Self> {
        Key::child(self.0, name, access)
    }
    fn names(&self, values: bool) -> io::Result<Vec<String>> {
        Key::names(self, values)
    }
    fn raw(&self, name: &str) -> io::Result<Option<RawValue>> {
        Key::raw(self, name)
    }
    fn delete_value(&self, name: &str) -> io::Result<()> {
        status(unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) })
    }
    fn delete_leaf(&self, name: &str) -> io::Result<()> {
        status(unsafe { RegDeleteKeyExW(self.0, wide(name).as_ptr(), 0, 0) })
    }
    fn create(&self, name: &str) -> io::Result<Self> {
        if !valid_part(name) {
            return Err(invalid());
        }
        let mut key = null_mut();
        let mut disposition = 0;
        status(unsafe {
            RegCreateKeyExW(
                self.0,
                wide(name).as_ptr(),
                0,
                null(),
                0,
                KEY_READ | KEY_WRITE,
                null(),
                &mut key,
                &mut disposition,
            )
        })?;
        let key = Self(key);
        if disposition != REG_CREATED_NEW_KEY {
            return Err(invalid());
        }
        Ok(key)
    }
    fn set(&self, name: &str, v: &RawValue) -> io::Result<()> {
        status(unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                v.kind,
                v.bytes.as_ptr(),
                v.bytes.len() as u32,
            )
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Tree {
    values: BTreeMap<String, RawValue>,
    children: BTreeMap<String, Tree>,
}
impl Tree {
    fn read(
        key: &impl RegistryKey,
        only: Option<&str>,
        depth: usize,
        budget: &mut usize,
    ) -> io::Result<Self> {
        if depth > 32 {
            return Err(invalid());
        }
        *budget = budget.checked_sub(512).ok_or_else(invalid)?;
        let mut tree = Self::default();
        let names = match only {
            Some(n) => vec![n.to_owned()],
            None => key.names(true)?,
        };
        for name in names {
            let v = key.raw(&name)?.ok_or_else(invalid)?;
            *budget = budget
                .checked_sub(name.len() + v.bytes.len() + 64)
                .ok_or_else(invalid)?;
            if tree.values.insert(name, v).is_some() {
                return Err(invalid());
            }
        }
        if only.is_none() {
            for name in key.names(false)? {
                if crate::uninstaller::protected(&name)
                    || matches!(
                        name.to_ascii_lowercase().as_str(),
                        "clsid" | "classes" | "policies" | "microsoft" | "windows"
                    )
                {
                    return Err(invalid());
                }
                let child = Self::read(&key.child(&name, 0)?, None, depth + 1, budget)?;
                if tree.children.insert(name, child).is_some() {
                    return Err(invalid());
                }
            }
        }
        Ok(tree)
    }
    fn snapshot(key: &impl RegistryKey, only: Option<&str>) -> io::Result<Self> {
        let mut budget = 2 * 1024 * 1024;
        Self::read(key, only, 0, &mut budget)
    }
    fn remove(&self, parent: &impl RegistryKey, name: &str) -> io::Result<()> {
        let key = parent.child(name, 0)?;
        for (n, child) in &self.children {
            child.remove(&key, n)?
        }
        // Delete only leaf keys. Never recurse through newly appeared children.
        let now = Self::snapshot(&key, None)?;
        if !now.children.is_empty() || now.values != self.values {
            return Err(invalid());
        }
        parent.delete_leaf(name)
    }
    fn restore(&self, key: &impl RegistryKey) -> io::Result<()> {
        for (name, v) in &self.values {
            key.put(name, v)?
        }
        for (name, tree) in &self.children {
            tree.restore(&key.writable_child(name)?)?
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryBackup {
    hive: String,
    path: String,
    value_name: Option<String>,
    tree: Tree,
}
impl RegistryBackup {
    pub fn target(&self) -> String {
        format!("cleaner_reg:{}:{}", self.hive, self.path)
    }
    pub(crate) fn capture(hive: &str, path: &str, value: Option<&str>) -> io::Result<Self> {
        Self::capture_with::<Key>(hive, path, value)
    }
    fn capture_with<K: RegistryKey>(
        hive: &str,
        path: &str,
        value: Option<&str>,
    ) -> io::Result<Self> {
        let tree = Tree::snapshot(&K::open(hive, path)?, value)?;
        Ok(Self {
            hive: hive.into(),
            path: path.into(),
            value_name: value.map(String::from),
            tree,
        })
    }
    pub(crate) fn delete(
        &self,
        record: &mut impl FnMut(&RegistryBackup) -> Result<String, String>,
        ids: &mut Vec<String>,
    ) -> Result<(), CleanerError> {
        self.delete_with::<Key>(record, ids)
    }
    fn delete_with<K: RegistryKey>(
        &self,
        record: &mut impl FnMut(&RegistryBackup) -> Result<String, String>,
        ids: &mut Vec<String>,
    ) -> Result<(), CleanerError> {
        let _guard = MUTATION.try_lock().map_err(|_| invalid())?;
        if *self != Self::capture_with::<K>(&self.hive, &self.path, self.value_name.as_deref())? {
            return Err(invalid().into());
        }
        ids.push(record(self).map_err(io::Error::other)?);
        if *self != Self::capture_with::<K>(&self.hive, &self.path, self.value_name.as_deref())? {
            return Err(invalid().into());
        }
        if let Some(name) = &self.value_name {
            let key = K::access(&self.hive, &self.path, KEY_SET_VALUE)?;
            if Tree::snapshot(&key, Some(name))? != self.tree {
                return Err(invalid().into());
            }
            key.delete_value(name)?;
        } else {
            let (parent, name) = self.path.rsplit_once('\\').ok_or_else(invalid)?;
            self.tree.remove(&K::open(&self.hive, parent)?, name)?;
        }
        Ok(())
    }
}

pub fn rollback_registry_hygiene_backup(
    target: &str,
    backup: &RegistryBackup,
) -> Result<String, CleanerError> {
    rollback_with::<Key>(target, backup)
}
fn rollback_with<K: RegistryKey>(
    target: &str,
    backup: &RegistryBackup,
) -> Result<String, CleanerError> {
    let _guard = MUTATION.try_lock().map_err(|_| invalid())?;
    if target != backup.target() {
        return Err(invalid().into());
    }
    let key = if backup.value_name.is_some() {
        K::access(&backup.hive, &backup.path, KEY_SET_VALUE)?
    } else {
        let (parent, name) = backup.path.rsplit_once('\\').ok_or_else(invalid)?;
        K::access(&backup.hive, parent, KEY_CREATE_SUB_KEY)?.writable_child(name)?
    };
    backup.tree.restore(&key)?;
    if Tree::snapshot(&key, backup.value_name.as_deref())? != backup.tree {
        return Err(invalid().into());
    }
    Ok(format!("已还原 {target}"))
}

#[test]
#[ignore = "requires live HKCU registry opt-in"]
fn isolated_hkcu_full_backup_and_value_roundtrip() {
    roundtrip::<Key>();
}

#[cfg(test)]
fn roundtrip<K: RegistryKey>() {
    let root = K::access("HKCU", "Software", KEY_CREATE_SUB_KEY).unwrap();
    let name = format!(
        "CleanerRoundtrip-{}-{}",
        std::process::id(),
        crate::registry_clean::now_ms()
    );
    let path = format!(r"Software\{name}");
    // create() refuses any existing key. Never write outside this new subtree.
    let key = root.create(&name).unwrap();
    key.put(
        "",
        &RawValue {
            kind: REG_BINARY,
            bytes: vec![255, 0, 1, 0, 0],
        },
    )
    .unwrap();
    key.put(
        "测试",
        &RawValue {
            kind: REG_EXPAND_SZ,
            bytes: wide("%HOME%")
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        },
    )
    .unwrap();
    key.create("Nested")
        .unwrap()
        .put(
            "QWORD",
            &RawValue {
                kind: REG_QWORD,
                bytes: u64::MAX.to_le_bytes().into(),
            },
        )
        .unwrap();
    drop(key);
    let original = RegistryBackup::capture_with::<K>("HKCU", &path, None).unwrap();
    let value = RegistryBackup::capture_with::<K>("HKCU", &path, Some("测试")).unwrap();
    let mut ids = vec![];
    assert!(original
        .delete_with::<K>(&mut |_| Err("write failed".into()), &mut ids)
        .is_err());
    assert_eq!(
        RegistryBackup::capture_with::<K>("HKCU", &path, None).unwrap(),
        original
    );
    assert!(ids.is_empty());
    value
        .delete_with::<K>(&mut |_| Ok("value".into()), &mut ids)
        .unwrap();
    let key = K::open("HKCU", &path).unwrap();
    assert!(key.raw("测试").unwrap().is_none());
    assert!(key.raw("").unwrap().is_some());
    drop(key);
    rollback_with::<K>(&value.target(), &value).unwrap();
    let mut serialized = String::new();
    original
        .delete_with::<K>(
            &mut |backup| {
                serialized = toml::to_string(backup).unwrap();
                Ok("tree".into())
            },
            &mut ids,
        )
        .unwrap();
    assert!(K::open("HKCU", &path).is_err());
    let saved: RegistryBackup = toml::from_str(&serialized).unwrap();
    assert!(rollback_with::<K>("other", &saved).is_err());
    rollback_with::<K>(&saved.target(), &saved).unwrap();
    rollback_with::<K>(&saved.target(), &saved).unwrap();
    assert_eq!(
        RegistryBackup::capture_with::<K>("HKCU", &path, None).unwrap(),
        original
    );
    assert_eq!(ids, ["value", "tree"]);
    original.tree.remove(&root, &name).unwrap();
}

#[cfg(test)]
mod memory {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct MemoryKey(Rc<RefCell<Node>>);
    #[derive(Default)]
    struct Node {
        children: BTreeMap<String, MemoryKey>,
        values: BTreeMap<String, RawValue>,
    }
    thread_local! { static SOFTWARE: MemoryKey = MemoryKey::default(); }
    impl RegistryKey for MemoryKey {
        fn access(hive: &str, path: &str, _: u32) -> io::Result<Self> {
            let mut parts = path.split('\\');
            if hive != "HKCU" || parts.next() != Some("Software") {
                return Err(invalid());
            }
            parts.try_fold(SOFTWARE.with(Clone::clone), |key, part| key.child(part, 0))
        }
        fn child(&self, name: &str, _: u32) -> io::Result<Self> {
            self.0
                .borrow()
                .children
                .get(name)
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }
        fn names(&self, values: bool) -> io::Result<Vec<String>> {
            let node = self.0.borrow();
            Ok(if values {
                node.values.keys().cloned().collect()
            } else {
                node.children.keys().cloned().collect()
            })
        }
        fn raw(&self, name: &str) -> io::Result<Option<RawValue>> {
            Ok(self.0.borrow().values.get(name).cloned())
        }
        fn create(&self, name: &str) -> io::Result<Self> {
            let mut node = self.0.borrow_mut();
            if !valid_part(name) || node.children.contains_key(name) {
                return Err(invalid());
            }
            let child = Self::default();
            node.children.insert(name.into(), child.clone());
            Ok(child)
        }
        fn set(&self, name: &str, v: &RawValue) -> io::Result<()> {
            self.0.borrow_mut().values.insert(name.into(), v.clone());
            Ok(())
        }
        fn delete_value(&self, name: &str) -> io::Result<()> {
            self.0
                .borrow_mut()
                .values
                .remove(name)
                .ok_or_else(invalid)?;
            Ok(())
        }
        fn delete_leaf(&self, name: &str) -> io::Result<()> {
            if !self.child(name, 0)?.0.borrow().children.is_empty() {
                return Err(invalid());
            }
            self.0.borrow_mut().children.remove(name);
            Ok(())
        }
    }

    #[test]
    fn in_memory_full_backup_and_value_roundtrip() {
        roundtrip::<MemoryKey>();

        // A concurrent change after recording must survive both delete and rollback.
        let key = MemoryKey::open("HKCU", "Software")
            .unwrap()
            .create("Conflict")
            .unwrap();
        let original = RawValue {
            kind: REG_BINARY,
            bytes: vec![1],
        };
        let changed = RawValue {
            kind: REG_BINARY,
            bytes: vec![2],
        };
        key.put("value", &original).unwrap();
        let backup =
            RegistryBackup::capture_with::<MemoryKey>("HKCU", r"Software\Conflict", Some("value"))
                .unwrap();
        let mut ids = vec![];
        assert!(backup
            .delete_with::<MemoryKey>(
                &mut |_| {
                    key.set("value", &changed).unwrap();
                    Ok("recorded".into())
                },
                &mut ids
            )
            .is_err());
        assert_eq!(ids, ["recorded"]);
        assert!(rollback_with::<MemoryKey>(&backup.target(), &backup).is_err());
        assert_eq!(key.raw("value").unwrap(), Some(changed));
    }
}
