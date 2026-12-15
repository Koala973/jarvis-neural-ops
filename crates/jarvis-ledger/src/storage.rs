use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use jarvis_protocol::{CrashRecoveryReport, LedgerCheckpoint, LedgerEntry, LedgerStatus};
use serde::{Deserialize, Serialize};

use crate::{integrity, key, LedgerError};

const HISTORY_LIMIT: usize = 500;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct PersistedState {
    pub entries: Vec<LedgerEntry>,
    pub checkpoints: Vec<LedgerCheckpoint>,
    pub last_crash_recovery: Option<CrashRecoveryReport>,
    #[serde(default)]
    last_timestamp_ms: u64,
    #[serde(default)]
    sequence: u64,
    pub active_session: Option<Session>,
}

#[derive(Deserialize)]
struct LegacyState {
    #[serde(default)]
    active_session: String,
    #[serde(flatten)]
    state: PersistedState,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

impl Envelope {
    fn encode(state: &PersistedState, key: &[u8; 32]) -> Result<Vec<u8>, LedgerError> {
        let payload = serde_json::to_string(state)?;
        let signature = String::from_utf8(integrity::sign(key, payload.as_bytes()).to_vec())
            .expect("HMAC is hexadecimal ASCII");
        Ok(serde_json::to_vec(&Self { payload, signature })?)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Session {
    pub session_id: String,
    pid: u32,
    started_at_ms: u64,
    // Carry pending work across a crash during recovery itself.
    #[serde(default)]
    interrupted: BTreeSet<String>,
}

impl Session {
    pub fn includes(&self, id: &str) -> bool {
        self.session_id == id || self.interrupted.contains(id)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) struct Opened {
    pub writer: File,
    pub state: PersistedState,
    pub session_id: String,
    pub previous: Option<Session>,
    pub key: [u8; 32],
}

pub(super) fn open(root: &Path) -> Result<Opened, LedgerError> {
    fs::create_dir_all(root)?;
    // Keep writer.lock stable while state.json is replaced, including during migration.
    let writer = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("writer.lock"))?;
    writer.try_lock().map_err(std::io::Error::from)?;
    let key = load_key(root)?;
    let mut state = PersistedState::load(root, &key)?;
    let previous = state.active_session.take();
    let (session_id, _) = state.allocate("session")?;
    let interrupted = state
        .entries
        .iter()
        .filter(|e| {
            e.status == LedgerStatus::Applied
                && e.reversible
                && e.auto_restore_on_crash
                && previous.as_ref().is_some_and(|p| p.includes(&e.session_id))
        })
        .map(|e| e.session_id.clone())
        .collect();
    let session = Session {
        session_id: session_id.clone(),
        pid: std::process::id(),
        started_at_ms: now_ms(),
        interrupted,
    };
    // One commit publishes the new session and all unfinished sessions together.
    state.active_session = Some(session);
    state.save(root, &key)?;
    // After publication these files are never consulted. A failed cleanup must
    // not turn a successful commit into an apparent failure. Retry on next open.
    for name in [
        "state.sig",
        "session.lock",
        "session.sig",
        "ledger.sig",
        "ledger.json.sig",
    ] {
        let _ = fs::remove_file(root.join(name));
    }
    Ok(Opened {
        writer,
        state,
        session_id,
        previous,
        key,
    })
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, LedgerError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn quarantine(root: &Path, name: &str, reason: &str) -> Result<(), LedgerError> {
    let mut ts = now_ms();
    while root.join(format!("{name}.{reason}-{ts}")).try_exists()? {
        ts += 1;
    }
    fs::rename(root.join(name), root.join(format!("{name}.{reason}-{ts}")))?;
    Ok(())
}

fn load_key(root: &Path) -> Result<[u8; 32], LedgerError> {
    let path = root.join("ledger.key");
    #[cfg(not(windows))]
    if let Ok(m) = path.symlink_metadata() {
        use std::os::unix::fs::MetadataExt;
        if !m.is_file() || m.nlink() != 1 {
            return Err(std::io::Error::other("invalid ledger key path").into());
        }
        key::restrict(&path)?;
    }
    if let Some(mut bytes) = read_optional(&path)? {
        if let Ok(key) = key::unseal(&mut bytes) {
            return Ok(key);
        }
        quarantine(root, "ledger.key", "unreadable")?;
    }
    let (key, sealed) = key::generate()?;
    let tmp = stage(root, "ledger.key", &sealed)?;
    fs::rename(tmp, path)?;
    Ok(key)
}

fn read_signed(
    root: &Path,
    name: &str,
    sig: &str,
    key: &[u8; 32],
) -> Result<Option<Vec<u8>>, LedgerError> {
    let Some(bytes) = read_optional(&root.join(name))? else {
        return Ok(None);
    };
    if read_optional(&root.join(sig))?.is_some_and(|mac| integrity::verify(key, &bytes, &mac)) {
        return Ok(Some(bytes));
    }
    quarantine(root, name, "tampered")?;
    Ok(None)
}

fn stage(root: &Path, name: &str, bytes: &[u8]) -> Result<std::path::PathBuf, LedgerError> {
    let tmp = root.join(format!("{name}.tmp"));
    // A prior interrupted replace may have left a stale temporary file.
    match fs::remove_file(&tmp) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    #[cfg(not(windows))]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?
    };
    #[cfg(windows)]
    let mut file = File::create_new(&tmp)?;
    let write = || -> std::io::Result<()> {
        if name == "ledger.key" {
            key::restrict(&tmp)?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(tmp)
}

impl PersistedState {
    fn load(root: &Path, key: &[u8; 32]) -> Result<Self, LedgerError> {
        let path = root.join("state.json");
        if !path.try_exists()? && root.join("ledger.json").try_exists()? {
            // Accept the alternate legacy basename without ever leaving two
            // competing state files. Keep the original sidecar until commit.
            fs::rename(root.join("ledger.json"), &path)?;
        }
        let Some(bytes) = read_optional(&path)? else {
            return Ok(Self::default());
        };
        let state = if let Ok(envelope) = serde_json::from_slice::<Envelope>(&bytes) {
            if !integrity::verify(
                key,
                envelope.payload.as_bytes(),
                envelope.signature.as_bytes(),
            ) {
                quarantine(root, "state.json", "tampered")?;
                return Ok(Self::default());
            }
            serde_json::from_str::<Self>(&envelope.payload)
        } else {
            let mut verified = false;
            for name in ["state.sig", "ledger.sig", "ledger.json.sig"] {
                if read_optional(&root.join(name))?
                    .is_some_and(|sig| integrity::verify(key, &bytes, &sig))
                {
                    verified = true;
                    break;
                }
            }
            if !verified {
                quarantine(root, "state.json", "tampered")?;
                return Ok(Self::default());
            }
            match serde_json::from_slice::<LegacyState>(&bytes) {
                Ok(mut legacy) => {
                    legacy.state.active_session =
                        read_signed(root, "session.lock", "session.sig", key)?
                            .and_then(|bytes| serde_json::from_slice::<Session>(&bytes).ok())
                            .filter(|session| session.session_id == legacy.active_session);
                    Ok(legacy.state)
                }
                Err(err) => Err(err),
            }
        };
        match state {
            Ok(state) if state.valid_membership() => Ok(state),
            _ => {
                quarantine(root, "state.json", "corrupt")?;
                Ok(Self::default())
            }
        }
    }

    // Never dispatch an engine callback for a duplicate ID, an unrelated entry, or
    // a checkpoint whose recorded order no longer agrees with the append order.
    fn valid_membership(&self) -> bool {
        let mut groups = HashMap::new();
        for cp in &self.checkpoints {
            if groups.insert(&cp.id, cp.entry_ids.iter()).is_some() {
                return false;
            }
        }
        let mut ids = HashSet::new();
        for entry in &self.entries {
            if !ids.insert(&entry.id) {
                return false;
            }
            if let Some(id) = &entry.checkpoint_id {
                if groups.get_mut(id).and_then(Iterator::next) != Some(&entry.id) {
                    return false;
                }
            }
        }
        groups.values().all(|ids| ids.len() == 0)
    }

    pub fn outstanding(&self, id: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.checkpoint_id.as_deref() == Some(id) && e.status != LedgerStatus::RolledBack)
    }

    pub fn save(&self, root: &Path, key: &[u8; 32]) -> Result<(), LedgerError> {
        let bytes = Envelope::encode(self, key)?;
        let tmp = stage(root, "state.json", &bytes)?;
        fs::rename(tmp, root.join("state.json"))?;
        Ok(())
    }

    pub fn verify_current(&self, root: &Path, key: &[u8; 32]) -> Result<(), LedgerError> {
        let bytes = Envelope::encode(self, key)?;
        let mut sealed = fs::read(root.join("ledger.key"))?;
        if key::unseal(&mut sealed)? != *key
            || read_optional(&root.join("state.json"))?.as_deref() != Some(bytes.as_slice())
        {
            return Err(LedgerError::Invalid("ledger integrity check failed".into()));
        }
        Ok(())
    }

    pub fn allocate(&mut self, prefix: &str) -> Result<(String, u64), LedgerError> {
        self.last_timestamp_ms = self.last_timestamp_ms.max(now_ms());
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| LedgerError::Invalid("sequence exhausted".into()))?;
        Ok((
            format!(
                "{prefix}-{:013}-{:020}",
                self.last_timestamp_ms, self.sequence
            ),
            self.last_timestamp_ms,
        ))
    }

    pub fn checkpoint_mut(&mut self, id: &str) -> Result<&mut LedgerCheckpoint, LedgerError> {
        self.checkpoints
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| LedgerError::NotFound(id.into()))
    }

    pub fn prune(&mut self) {
        if self.entries.len() <= HISTORY_LIMIT {
            return;
        }
        let inactive =
            |e: &LedgerEntry| matches!(e.status, LedgerStatus::RolledBack | LedgerStatus::Failed);
        let removed: HashSet<_> = self
            .entries
            .iter()
            .rev()
            .filter(|e| inactive(e))
            .skip(HISTORY_LIMIT)
            .map(|e| e.id.clone())
            .collect();
        if !removed.is_empty() {
            self.entries.retain(|e| !removed.contains(&e.id));
            for cp in &mut self.checkpoints {
                cp.entry_ids.retain(|id| !removed.contains(id));
            }
        }
    }
}
