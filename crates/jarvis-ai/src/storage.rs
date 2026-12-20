use super::*;
use jarvis_protocol::AiApprovalStatus::{self, *};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{ErrorKind, Write},
    sync::{LazyLock, Mutex},
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    FILE_READ_ATTRIBUTES, READ_CONTROL, WRITE_DAC,
};

const CONFIG: &str = "ai_config.json";
const HISTORY: &str = "ai_history.json";
// Serialize read-modify-replace transactions even when the daemon reopens a directory.
// Network and runtime calls always run outside this lock.
static WRITER: Mutex<()> = Mutex::new(());
static IN_FLIGHT_APPROVALS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct InFlightGuard(String);
impl InFlightGuard {
    fn acquire(id: &str) -> Result<Self, AiError> {
        let mut set = IN_FLIGHT_APPROVALS.lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(id.to_owned()) {
            return Err(AiError::Invalid("审批正在执行中，不可重复提交".into()));
        }
        Ok(Self(id.to_owned()))
    }
}
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        IN_FLIGHT_APPROVALS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

fn is_in_flight(id: &str) -> bool {
    IN_FLIGHT_APPROVALS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(id)
}

const KEY: &str = "ai_hmac.key";
const SIGNATURE: &str = "ai_history.sig";

fn read(path: &Path) -> Result<Option<Vec<u8>>, AiError> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn secure_existing(path: &Path) -> Result<(), AiError> {
    let file = match fs::OpenOptions::new()
        .access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(AiError::Invalid("AI 存储不允许使用链接".into()));
    }
    dpapi::restrict(&file)?;
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedHistory {
    // Verify the exact signed bytes before parsing messages or approvals.
    payload: String,
    signature: [u8; 32],
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn stage(path: &Path, data: &[u8]) -> Result<Staged, AiError> {
    let tmp = path.with_added_extension("tmp");
    // A crashed writer may have left a partial file. Do not open or truncate it.
    let tmp = if tmp.symlink_metadata().is_ok_and(|m| m.is_file()) {
        path.with_added_extension(format!("{}.tmp", agent::id()?))
    } else {
        tmp
    };
    #[cfg(not(windows))]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?
    };
    #[cfg(windows)]
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .access_mode(FILE_GENERIC_WRITE | WRITE_DAC)
        .open(&tmp)?;
    let staged = Staged(tmp);
    let result = (|| {
        dpapi::restrict(&file)?;
        file.write_all(data)?;
        file.sync_all()
    })();
    drop(file);
    result?;
    Ok(staged)
}
fn write(path: &Path, data: &[u8]) -> Result<(), AiError> {
    fs::rename(&stage(path, data)?.0, path)?;
    Ok(())
}

fn keys(c: &mut AiConfig) -> [&mut String; 3] {
    [&mut c.api_key, &mut c.stt_api_key, &mut c.tts_api_key]
}
fn save_config(path: &Path, cfg: &AiConfig) -> Result<(), AiError> {
    if cfg.stt_mode == jarvis_protocol::VoiceSttMode::LocalCommand
        || !cfg.local_stt_command.is_empty()
    {
        local_stt::parse(&cfg.local_stt_command).map_err(|e| AiError::Invalid(e.into()))?;
    }
    write_encrypted(path, cfg)
}

fn write_encrypted(path: &Path, cfg: &AiConfig) -> Result<(), AiError> {
    let mut disk = cfg.clone();
    for key in keys(&mut disk) {
        if key.trim().starts_with("dpapi:") || (cfg!(unix) && key.trim().starts_with("unix:")) {
            return Err(AiError::Invalid("不接受 DPAPI 密文作为 API Key".into()));
        }
        if !key.is_empty() {
            *key = dpapi::seal(key.as_bytes(), false)?;
        }
    }
    write(path, &serde_json::to_vec(&disk)?)
}

fn load_config(path: &Path) -> Result<AiConfig, AiError> {
    let Some(data) = read(path)? else {
        return Ok(AiConfig::default());
    };
    let mut cfg: AiConfig = serde_json::from_slice(&data)?;
    let mut legacy = false;
    for key in keys(&mut cfg) {
        if key.trim().starts_with("dpapi:") || (cfg!(unix) && key.trim().starts_with("unix:")) {
            *key = String::from_utf8(dpapi::unseal(key, false)?)
                .map_err(|_| AiError::Invalid("DPAPI 解密内容无效".into()))?;
            if key.trim().starts_with("dpapi:") || (cfg!(unix) && key.trim().starts_with("unix:")) {
                return Err(AiError::Invalid("DPAPI 密钥嵌套无效".into()));
            }
        } else if !key.is_empty() {
            legacy = true;
        }
    }
    if legacy {
        // Never let a legacy, unsafe command prevent encryption of old keys.
        if !cfg.local_stt_command.is_empty() && local_stt::parse(&cfg.local_stt_command).is_err() {
            cfg.local_stt_command.clear();
        }
        // Keep LocalCommand selected but disabled until the user supplies a
        // valid path. Migration must never switch to a network speech service.
        write_encrypted(path, &cfg)?;
    }
    Ok(cfg)
}

fn history_key(dir: &Path) -> Result<[u8; 32], AiError> {
    let path = dir.join(KEY);
    if let Some(buf) = read(&path)? {
        let invalid = || AiError::Invalid("DPAPI 历史签名密钥无效".into());
        return dpapi::unseal(std::str::from_utf8(&buf).map_err(|_| invalid())?, true)?
            .try_into()
            .map_err(|_| invalid());
    }
    let key = dpapi::random()?;
    write(&path, dpapi::seal(&key, true)?.as_bytes())?;
    Ok(key)
}

fn outstanding(a: &AiPendingApproval) -> bool {
    matches!(a.status, Pending | Approved)
}

fn public_config(mut cfg: AiConfig) -> AiConfig {
    for key in [&mut cfg.api_key, &mut cfg.stt_api_key, &mut cfg.tts_api_key] {
        if !key.is_empty() {
            *key = MASKED_SECRET_SENTINEL.into();
        }
    }
    cfg
}

impl AiEngine {
    pub fn open(data_dir: &Path) -> Result<Self, AiError> {
        fs::create_dir_all(data_dir)?;
        let engine = Self {
            data_dir: data_dir.to_owned(),
            progress: Default::default(),
            observations: Default::default(),
        };
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        for name in [CONFIG, HISTORY, SIGNATURE, KEY] {
            secure_existing(&data_dir.join(name))?;
        }
        load_config(&data_dir.join(CONFIG))?;
        engine.history()?;
        Ok(engine)
    }
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub(crate) fn config(&self) -> Result<AiConfig, AiError> {
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        load_config(&self.data_dir.join(CONFIG))
    }
    pub fn get_config(&self) -> AiConfig {
        self.config().unwrap_or_default()
    }
    pub fn update_config(&self, config: AiConfig) -> Result<AiConfig, AiError> {
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        save_config(&self.data_dir.join(CONFIG), &config)?;
        Ok(config)
    }
    pub fn get_public_config(&self) -> AiConfig {
        public_config(self.get_config())
    }
    /// The sentinel keeps the latest on-disk value only for the same origin. An empty string clears it.
    pub fn update_config_preserving_secrets(
        &self,
        mut config: AiConfig,
    ) -> Result<AiConfig, AiError> {
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        let old = load_config(&self.data_dir.join(CONFIG))?;
        for (key, previous, url, previous_url) in [
            (
                &mut config.api_key,
                old.api_key,
                &config.base_url,
                &old.base_url,
            ),
            (
                &mut config.stt_api_key,
                old.stt_api_key,
                &config.stt_base_url,
                &old.stt_base_url,
            ),
            (
                &mut config.tts_api_key,
                old.tts_api_key,
                &config.tts_base_url,
                &old.tts_base_url,
            ),
        ] {
            if key == MASKED_SECRET_SENTINEL {
                *key = if origin::same_origin(url, previous_url) {
                    previous
                } else {
                    String::new()
                };
            }
        }
        save_config(&self.data_dir.join(CONFIG), &config)?;
        Ok(public_config(config))
    }
    fn history(&self) -> Result<Vec<AiChatMessage>, AiError> {
        let path = self.data_dir.join(HISTORY);
        let Some(data) = read(&path)? else {
            return Ok(vec![]);
        };
        let key = history_key(&self.data_dir)?;
        if let Ok(envelope) = serde_json::from_slice::<SignedHistory>(&data) {
            if integrity::verify(&key, envelope.payload.as_bytes(), &envelope.signature) {
                return Ok(serde_json::from_str(&envelope.payload)?);
            }
        } else if data.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
            // Legacy signatures cover the original file, including whitespace.
            if let Some(sig) = read(&self.data_dir.join(SIGNATURE))? {
                if integrity::verify(&key, &data, &sig) {
                    return Ok(serde_json::from_slice(&data)?);
                }
            }
        }
        fs::rename(
            path,
            self.data_dir
                .join(format!("{HISTORY}.untrusted-{}", agent::id()?)),
        )?;
        Ok(vec![])
    }
    pub fn get_history(&self) -> Vec<AiChatMessage> {
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        self.history().unwrap_or_default()
    }

    fn change<T>(
        &self,
        mutate: impl FnOnce(&mut Vec<AiChatMessage>) -> Result<T, AiError>,
    ) -> Result<T, AiError> {
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        let mut history = self.history()?;
        let result = mutate(&mut history)?;
        let mut excess = history.len().saturating_sub(100);
        history.retain(|m| {
            if excess == 0 || m.approvals.iter().any(outstanding) {
                return true;
            }
            excess -= 1;
            false
        });
        let payload = serde_json::to_string(&history)?;
        let signature = integrity::sign(&history_key(&self.data_dir)?, payload.as_bytes());
        let envelope = SignedHistory { payload, signature };
        write(
            &self.data_dir.join(HISTORY),
            &serde_json::to_vec(&envelope)?,
        )?;
        // Already committed. A stale sidecar cannot override the envelope.
        let _ = fs::remove_file(self.data_dir.join(SIGNATURE));
        Ok(result)
    }

    // Keep each pair adjacent even if another turn finishes concurrently.
    pub(crate) fn append_turn(
        &self,
        user: AiChatMessage,
        answer: AiChatMessage,
    ) -> Result<(), AiError> {
        self.change(|history| {
            history.extend([user, answer]);
            Ok(())
        })
    }
    pub fn clear_history(&self) -> Result<(), AiError> {
        self.clear_observations();
        self.change(|history| {
            history.retain_mut(|m| {
                m.approvals.retain(outstanding);
                m.content = "保留尚未完成的审批".into();
                m.tool_traces.clear();
                !m.approvals.is_empty()
            });
            Ok(())
        })
    }

    fn pending_expiry_reason(
        a: &AiPendingApproval,
        msg_timestamp_ms: u64,
        now_ms: u64,
        runtime: &dyn AiToolRuntime,
    ) -> Option<String> {
        let ttl_expired = if let Some(exp) = a.expires_at_ms {
            now_ms > exp
        } else if msg_timestamp_ms > 0 {
            let ttl = if a.tool_name.starts_with("cu_") {
                tools::CU_APPROVAL_TTL_MS
            } else {
                tools::SYSTEM_APPROVAL_TTL_MS
            };
            now_ms.saturating_sub(msg_timestamp_ms) > ttl
        } else {
            false
        };
        if ttl_expired {
            return Some("审批卡已超过有效期，请重新探测当前状态并发起新审批。".into());
        }
        runtime
            .validate_pending_target(&a.tool_name, &a.arguments_json)
            .err()
    }

    /// Expire stale `Pending` approvals (TTL elapsed or target window/process drifted)
    /// without touching disk when all pending approvals remain valid.
    pub fn expire_stale_pending(&self, runtime: &dyn AiToolRuntime) -> Result<usize, AiError> {
        let now = tools::now_ms();
        let snapshot = self.get_history();
        let mut expired_reasons: HashMap<String, String> = HashMap::new();
        for m in &snapshot {
            for a in &m.approvals {
                if a.status == Pending && !is_in_flight(&a.id) {
                    if let Some(reason) = Self::pending_expiry_reason(a, m.timestamp_ms, now, runtime)
                    {
                        expired_reasons.insert(a.id.clone(), reason);
                    }
                }
            }
        }
        if expired_reasons.is_empty() {
            return Ok(0);
        }
        let cfg = self.config()?;
        self.change(|history| {
            let mut count = 0;
            for a in history.iter_mut().flat_map(|m| &mut m.approvals) {
                if a.status == Pending && !is_in_flight(&a.id) {
                    if let Some(reason) = expired_reasons.get(&a.id) {
                        a.status = Expired;
                        a.result_message = Some(soul::scrub_secrets(reason, &cfg));
                        count += 1;
                    }
                }
            }
            Ok(count)
        })
    }

    /// Called once on daemon startup:
    /// 1) Reconciles any orphaned `Approved` items left over from an interrupted/crashed run
    ///    into `Uncertain` (never blindly replaying non-idempotent operations).
    /// 2) Invalidates any leftover `Pending` approvals from the previous daemon lifecycle (`Expired`).
    pub fn reconcile_after_restart(&self, runtime: &dyn AiToolRuntime) -> Result<usize, AiError> {
        self.clear_observations();
        let snapshot = self.get_history();
        let mut pending_ids = HashSet::new();
        let mut orphaned_approved = Vec::new();
        for a in snapshot.iter().flat_map(|m| &m.approvals) {
            if is_in_flight(&a.id) {
                continue;
            }
            match a.status {
                Pending => {
                    pending_ids.insert(a.id.clone());
                }
                Approved => {
                    orphaned_approved.push((
                        a.id.clone(),
                        a.tool_name.clone(),
                        a.arguments_json.clone(),
                    ));
                }
                _ => {}
            }
        }
        if pending_ids.is_empty() && orphaned_approved.is_empty() {
            return Ok(0);
        }
        let mut reconciled_notes: HashMap<String, String> = HashMap::new();
        for (id, tool, args) in orphaned_approved {
            let rec = runtime.reconcile_uncertain(&tool, &args);
            reconciled_notes.insert(
                id,
                format!("守护进程上次执行中途中断，禁止自动重放（对账核查：{}）", rec.detail),
            );
        }
        let cfg = self.config()?;
        self.change(|history| {
            let mut changed = 0;
            for a in history.iter_mut().flat_map(|m| &mut m.approvals) {
                if is_in_flight(&a.id) {
                    continue;
                }
                if a.status == Pending && pending_ids.contains(&a.id) {
                    a.status = Expired;
                    a.result_message = Some(
                        "守护进程已重启，历史待确认审批已自动作废，请重新探测并发起。".into(),
                    );
                    changed += 1;
                } else if a.status == Approved {
                    if let Some(note) = reconciled_notes.get(&a.id) {
                        a.status = Uncertain;
                        a.result_message = Some(soul::scrub_secrets(note, &cfg));
                        changed += 1;
                    }
                }
            }
            Ok(changed)
        })
    }

    fn transition(
        &self,
        id: &str,
        expected: AiApprovalStatus,
        status: AiApprovalStatus,
        message: Option<String>,
        ledger: Option<String>,
    ) -> Result<AiPendingApproval, AiError> {
        self.change(|history| {
            let a = history
                .iter_mut()
                .flat_map(|m| &mut m.approvals)
                .find(|a| a.id == id)
                .ok_or_else(|| AiError::ApprovalNotFound(id.into()))?;
            if a.status != expected {
                return Err(AiError::Invalid("审批已处理，不可重复执行".into()));
            }
            if status == Approved {
                tools::validate(&a.tool_name, &serde_json::from_str(&a.arguments_json)?)?;
            }
            a.status = status;
            a.result_message = message;
            a.ledger_entry_id = ledger;
            Ok(a.clone())
        })
    }

    pub fn resolve_approval(
        &self,
        approval_id: &str,
        approve: bool,
        runtime: &dyn AiToolRuntime,
    ) -> Result<AiPendingApproval, AiError> {
        if !approve {
            return self.transition(
                approval_id,
                Pending,
                Rejected,
                Some("用户已拒绝".into()),
                None,
            );
        }
        let cfg = self.config()?;
        let now = tools::now_ms();
        let (candidate, msg_ts) = self
            .get_history()
            .into_iter()
            .find_map(|m| {
                let ts = m.timestamp_ms;
                m.approvals
                    .into_iter()
                    .find(|a| a.id == approval_id)
                    .map(|a| (a, ts))
            })
            .ok_or_else(|| AiError::ApprovalNotFound(approval_id.into()))?;
        if candidate.status != Pending {
            return Err(AiError::Invalid("审批已处理，不可重复执行".into()));
        }
        if let Some(reason) = Self::pending_expiry_reason(&candidate, msg_ts, now, runtime) {
            return self.transition(
                approval_id,
                Pending,
                Expired,
                Some(soul::scrub_secrets(&reason, &cfg)),
                None,
            );
        }
        // Persist the claim before invoking the daemon. Even a crash or a failed
        // final write cannot make a potentially completed operation replayable.
        let _in_flight = InFlightGuard::acquire(approval_id)?;
        let a = self.transition(approval_id, Pending, Approved, None, None)?;
        let (status, message, ledger) =
            match runtime.execute_approved(&a.tool_name, &a.arguments_json) {
                Ok(result) => (Executed, result.message, result.ledger_entry_id),
                Err(err) => {
                    if let Some(raw) = err.strip_prefix(UNCERTAIN_OUTCOME_PREFIX) {
                        let rec = runtime.reconcile_uncertain(&a.tool_name, &a.arguments_json);
                        let combined = format!("{}（对账核查：{}）", raw.trim(), rec.detail);
                        (Uncertain, combined, None)
                    } else {
                        (Failed, err, None)
                    }
                }
            };
        self.transition(
            approval_id,
            Approved,
            status,
            Some(soul::scrub_secrets(&message, &cfg)),
            ledger.map(|id| soul::scrub_secrets(&id, &cfg)),
        )
    }
}

#[cfg(not(windows))]
fn secure_existing(path: &Path) -> Result<(), AiError> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => dpapi::restrict(&fs::File::open(path)?)?,
        Ok(_) => return Err(AiError::Invalid("AI 存储不允许使用链接".into())),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
