use crate::{
    registry::{
        Setting, Value, ACCESSIBILITY, CAPTURE, DELIVERY, DELIVERY_POLICY, DVR, FTH, THROTTLE,
    },
    system, AuditError,
};
use jarvis_ledger::{LedgerStore, NewLedgerRecord};
use jarvis_protocol::{AuditFixResult, LedgerCategory, LedgerEntry};
use std::sync::Mutex;

const MAX_REGISTRY_JSON: usize = 4096;
static REPAIR: Mutex<()> = Mutex::new(());
type Result<T> = std::result::Result<T, AuditError>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    DeliveryOpt,
    AccessibilityHotkeys,
    Dvr,
    Network,
    Fth,
    Power,
    Dns,
    Memory,
}
impl Action {
    pub fn id(self) -> &'static str {
        match self {
            Self::DeliveryOpt => "fix_delivery_opt_local",
            Self::AccessibilityHotkeys => "fix_accessibility_hotkeys_off",
            Self::Dvr => "fix_game_dvr_off",
            Self::Network => "fix_network_throttling",
            Self::Fth => "fix_fth_disable",
            Self::Power => "fix_high_perf_power",
            Self::Dns => "fix_dns_flush",
            Self::Memory => "fix_memory_trim",
        }
    }
    fn parse(id: &str) -> Result<Self> {
        [
            Self::DeliveryOpt,
            Self::AccessibilityHotkeys,
            Self::Dvr,
            Self::Network,
            Self::Fth,
            Self::Power,
            Self::Dns,
            Self::Memory,
        ]
        .into_iter()
        .find(|a| a.id() == id)
        .ok_or_else(|| AuditError::UnknownAction(id.into()))
    }
    pub fn admin(self) -> bool {
        matches!(self, Self::Network | Self::Fth | Self::DeliveryOpt)
    }
    pub fn reboot(self) -> bool {
        matches!(self, Self::Network | Self::Fth)
    }
    fn authorize(self) -> Result<()> {
        if self.admin() && unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } == 0 {
            return Err(AuditError::RequiresAdmin(self.id().into()));
        }
        Ok(())
    }
    fn title(self) -> &'static str {
        match self {
            Self::DeliveryOpt => "将传递优化限制在局域网",
            Self::AccessibilityHotkeys => "关闭粘滞键、筛选键、切换键及其热键",
            Self::Dvr => "关闭 Game DVR 录制",
            Self::Network => "取消多媒体网络限流",
            Self::Fth => "禁用容错堆",
            Self::Power => "切换高性能电源计划",
            Self::Dns => "刷新 DNS 缓存",
            Self::Memory => "清理进程工作集",
        }
    }
    fn settings(self) -> Result<&'static [Setting]> {
        match self {
            Self::DeliveryOpt => Ok(&[DELIVERY]),
            Self::AccessibilityHotkeys => Ok(&ACCESSIBILITY),
            Self::Dvr => Ok(&[DVR, CAPTURE]),
            Self::Network => Ok(&[THROTTLE]),
            Self::Fth => Ok(&[FTH]),
            _ => Err(AuditError::System("非注册表修复".into())),
        }
    }
    fn desired(self, old: &Value) -> Result<Value> {
        match self {
            Self::AccessibilityHotkeys => old.clear_hotkeys(),
            Self::DeliveryOpt => match old {
                Value::Dword(1..=3) | Value::Absent | Value::MissingKey => Ok(Value::Dword(1)),
                _ => Err(AuditError::System(
                    "当前传递优化模式不适合切换为局域网共享".into(),
                )),
            },
            Self::Network => Ok(Value::Dword(u32::MAX)),
            Self::Dvr | Self::Fth => Ok(Value::Dword(0)),
            _ => Err(AuditError::System("非注册表修复".into())),
        }
    }
    fn targets(self, old: &[Value]) -> Result<Vec<Value>> {
        old.iter().map(|v| self.desired(v)).collect()
    }
    fn record(
        self,
        category: LedgerCategory,
        previous_value: Option<String>,
        applied_value: String,
    ) -> NewLedgerRecord {
        NewLedgerRecord {
            checkpoint_id: None,
            category,
            title: self.title().into(),
            // The daemon routes PowerPlan entries through jarvis-tuner.
            target: if self == Self::Power {
                "powercfg"
            } else {
                self.id()
            }
            .into(),
            reversible: previous_value.is_some(),
            previous_value,
            applied_value,
            auto_restore_on_crash: false,
        }
    }
}

// Target IDs select fixed paths. Never accept arbitrary registry paths from the ledger.
fn decode(action: Action, json: &str) -> Result<Vec<Value>> {
    if json.len() > MAX_REGISTRY_JSON {
        return Err(AuditError::System("注册表记录超过 4096 字节".into()));
    }
    let values: Vec<Value> =
        serde_json::from_str(json).map_err(|e| AuditError::System(e.to_string()))?;
    if values.len() != action.settings()?.len() {
        return Err(AuditError::System("注册表原值数量与修复目标不符".into()));
    }
    validate_types(action, &values)?;
    Ok(values)
}

fn validate_types(action: Action, values: &[Value]) -> Result<()> {
    for value in values {
        if action == Action::AccessibilityHotkeys {
            value.flags()?;
        } else if !matches!(value, Value::Dword(_) | Value::Absent | Value::MissingKey) {
            return Err(AuditError::System("注册表值类型与修复目标不符".into()));
        }
    }
    Ok(())
}

fn matches_target(current: &Value, target: &Value) -> bool {
    current == target || matches!((current, target), (Value::Absent, Value::MissingKey))
}

// Check all fields before the first write. A retry may find some fields already restored.
fn change_with(
    action: Action,
    from: &[Value],
    to: &[Value],
    mut read: impl FnMut(Setting) -> Result<Value>,
    mut write: impl FnMut(Setting, &Value) -> Result<()>,
) -> Result<()> {
    let settings = action.settings()?;
    if settings.len() != from.len() || settings.len() != to.len() {
        return Err(AuditError::System("修复目标数量错误".into()));
    }
    let check = |i: usize, v: &Value| {
        if v != &from[i] && !matches_target(v, &to[i]) {
            return Err(AuditError::System(format!(
                "{} 已被其他操作修改，停止覆盖",
                settings[i].1
            )));
        }
        Ok(())
    };
    for (i, &s) in settings.iter().enumerate() {
        check(i, &read(s)?)?;
    }
    for (i, &s) in settings.iter().enumerate() {
        let current = read(s)?;
        check(i, &current)?;
        if current != to[i] {
            write(s, &to[i])?;
            if !matches_target(&read(s)?, &to[i]) {
                return Err(AuditError::System(format!("{} 写入校验失败", s.1)));
            }
        }
    }
    Ok(())
}

fn encode(values: &[Value]) -> Result<String> {
    serde_json::to_string(values).map_err(|e| AuditError::System(e.to_string()))
}

fn apply_registry(
    action: Action,
    ledger: &LedgerStore,
    mut read: impl FnMut(Setting) -> Result<Value>,
    mut write: impl FnMut(Setting, &Value) -> Result<()>,
) -> Result<String> {
    if action == Action::DeliveryOpt
        && !matches!(read(DELIVERY_POLICY)?, Value::Absent | Value::MissingKey)
    {
        return Err(AuditError::System("传递优化由策略管理".into()));
    }
    let old = action
        .settings()?
        .iter()
        .copied()
        .map(&mut read)
        .collect::<Result<Vec<_>>>()?;
    // Never apply a change whose original value would be refused on rollback.
    validate_types(action, &old)?;
    let new = action.targets(&old)?;
    if old == new {
        return Err(AuditError::System("注册表已是目标状态".into()));
    }
    let previous = encode(&old)?;
    let applied = encode(&new)?;
    if previous.len() > MAX_REGISTRY_JSON || applied.len() > MAX_REGISTRY_JSON {
        return Err(AuditError::System("注册表记录超过 4096 字节".into()));
    }
    let record = action.record(LedgerCategory::Registry, Some(previous), applied);
    // Persist all original bytes before the first write.
    let entry = ledger.record_applied(record)?;
    if let Err(error) = change_with(action, &old, &new, &mut read, &mut write) {
        change_with(action, &new, &old, read, write)
            .and_then(|_| Ok(ledger.mark_rolled_back(&entry.id)?))
            .map_err(|e| {
                AuditError::System(format!("{error}，恢复失败 ({e})，请检查账本 {}", entry.id))
            })?;
        return Err(error);
    }
    Ok(entry.id)
}

fn apply_power(ledger: &LedgerStore) -> Result<String> {
    let old = system::active()?;
    if matches!(old.as_str(), system::HIGH | system::ULTIMATE) {
        return Err(AuditError::System("已在使用高性能或卓越性能计划".into()));
    }
    let new = system::performance()?;
    let record = Action::Power.record(LedgerCategory::PowerPlan, Some(old.clone()), new.into());
    let result = system::activate(new).and_then(|_| Ok(ledger.record_applied(record)?.id));
    if let Err(error) = &result {
        restore_power(&old, new)
            .map_err(|e| AuditError::System(format!("{error}，恢复电源计划 {old} 失败 ({e})")))?;
    }
    result
}

fn restore_power(old: &str, new: &str) -> Result<()> {
    if !system::guid(old) || !matches!(new, system::HIGH | system::ULTIMATE) {
        return Err(AuditError::System("电源计划记录无效".into()));
    }
    let current = system::active()?;
    if current == old {
        return Ok(());
    }
    if current != new {
        return Err(AuditError::System("电源计划已发生变化，停止覆盖".into()));
    }
    system::activate(old)
}

pub fn apply(id: &str, ledger: &LedgerStore) -> Result<AuditFixResult> {
    let action = Action::parse(id)?;
    let _guard = REPAIR
        .lock()
        .map_err(|_| AuditError::System("修复引擎异常".into()))?;
    action.authorize()?;
    let mut message = format!("已完成{}", action.title());
    let entry = match action {
        Action::Dvr
        | Action::Network
        | Action::Fth
        | Action::DeliveryOpt
        | Action::AccessibilityHotkeys => {
            apply_registry(action, ledger, Setting::read, Setting::write)?
        }
        Action::Power => apply_power(ledger)?,
        Action::Dns | Action::Memory => {
            let category = if action == Action::Dns {
                message = system::flush()?;
                LedgerCategory::Service
            } else {
                message = system::trim()?;
                LedgerCategory::Memory
            };
            ledger
                .record_applied(action.record(category, None, message.clone()))
                .map_err(|e| AuditError::System(format!("{message}，但审计记录写入失败 ({e})")))?
                .id
        }
    };
    Ok(AuditFixResult {
        action_id: id.into(),
        applied: true,
        ledger_entry_id: Some(entry),
        requires_reboot: action.reboot(),
        message,
    })
}

fn restore_registry(
    action: Action,
    old: &str,
    applied: &str,
    read: impl FnMut(Setting) -> Result<Value>,
    write: impl FnMut(Setting, &Value) -> Result<()>,
) -> Result<()> {
    let previous = decode(action, old)?;
    let expected = decode(action, applied)?;
    if expected != action.targets(&previous)? {
        return Err(AuditError::System("注册表记录与修复目标不符".into()));
    }
    change_with(action, &expected, &previous, read, write)
}

pub fn rollback(entry: &LedgerEntry) -> Result<String> {
    let _guard = REPAIR
        .lock()
        .map_err(|_| AuditError::System("修复引擎异常".into()))?;
    let old = entry
        .previous_value
        .as_deref()
        .filter(|_| entry.reversible)
        .ok_or_else(|| AuditError::System("此操作不可回滚".into()))?;
    match entry.category {
        LedgerCategory::Registry => {
            let action = Action::parse(&entry.target)?;
            action.settings()?;
            action.authorize()?;
            restore_registry(
                action,
                old,
                &entry.applied_value,
                Setting::read,
                Setting::write,
            )?;
        }
        LedgerCategory::PowerPlan if entry.target == "powercfg" => {
            restore_power(old, &entry.applied_value)?
        }
        _ => return Err(AuditError::System("回滚类型与目标不符".into())),
    }
    Ok(format!("已撤销{}", entry.title))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_repairs_compensate_failures_and_restore_exact_ledger_bytes() {
        use jarvis_protocol::LedgerStatus;
        use std::cell::{Cell, RefCell};
        let dir = std::env::temp_dir().join(format!(
            "jarvis-mock-registry-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ledger = LedgerStore::open(&dir).unwrap();
        let sz = |s: &str| Value::Sz(s.encode_utf16().flat_map(u16::to_le_bytes).collect());
        for (id, action, admin, old, new) in [
            (
                "fix_delivery_opt_local",
                Action::DeliveryOpt,
                true,
                vec![Value::MissingKey],
                vec![Value::Dword(1)],
            ),
            (
                "fix_delivery_opt_local",
                Action::DeliveryOpt,
                true,
                vec![Value::Dword(3)],
                vec![Value::Dword(1)],
            ),
            (
                "fix_accessibility_hotkeys_off",
                Action::AccessibilityHotkeys,
                false,
                vec![sz("0510\0\0"), sz("127"), sz("62\0")],
                vec![sz("506\0"), sz("122\0"), sz("58\0")],
            ),
        ] {
            assert_eq!(Action::parse(id).unwrap(), action);
            assert_eq!(action.admin(), admin);
            assert!(!action.reboot());
            let settings = action.settings().unwrap();
            let index = |s: Setting| {
                settings
                    .iter()
                    .position(|t| t.0 == s.0 && t.1 == s.1)
                    .unwrap()
            };
            let state = RefCell::new(old.clone());
            let read = |s: Setting| {
                if s.0 == DELIVERY_POLICY.0 {
                    Ok(Value::Absent)
                } else {
                    Ok(state.borrow()[index(s)].clone())
                }
            };
            let write = |s, v: &Value| {
                state.borrow_mut()[index(s)] = v.clone();
                Ok(())
            };

            // Fail the last write (after earlier Flags have already changed).
            let fail_write = |s, v: &Value| {
                if index(s) == settings.len() - 1 {
                    return Err(AuditError::System("写入失败".into()));
                }
                write(s, v)
            };
            assert!(apply_registry(action, &ledger, read, fail_write).is_err());
            assert_eq!(*state.borrow(), old);
            assert_eq!(
                ledger.snapshot().entries[0].status,
                LedgerStatus::RolledBack
            );

            // Fail the first read-back once, including the single-value DWORD case.
            let pending = Cell::new(true);
            let fail_read = |s| {
                if state.borrow()[0] == new[0] && pending.replace(false) {
                    return Err(AuditError::System("回读失败".into()));
                }
                read(s)
            };
            assert!(apply_registry(action, &ledger, fail_read, write).is_err());
            assert!(!pending.get());
            assert_eq!(*state.borrow(), old);
            assert_eq!(
                ledger.snapshot().entries[0].status,
                LedgerStatus::RolledBack
            );

            let key = apply_registry(action, &ledger, read, write).unwrap();
            let entry = ledger.get_entry(&key).unwrap();
            assert_eq!(entry.category, LedgerCategory::Registry);
            assert_eq!(entry.target, id);
            assert!(entry.reversible);
            let previous = entry.previous_value.as_deref().unwrap();
            assert_eq!(decode(action, previous).unwrap(), old);
            assert_eq!(decode(action, &entry.applied_value).unwrap(), new);
            assert_eq!(*state.borrow(), new);
            assert!(restore_registry(action, previous, previous, read, write).is_err());
            let restore = || restore_registry(action, previous, &entry.applied_value, read, write);
            *state.borrow_mut().last_mut().unwrap() = Value::Dword(9);
            let conflict = state.borrow().clone();
            assert!(restore().is_err());
            assert_eq!(*state.borrow(), conflict);
            state.replace(new);
            restore().unwrap();
            assert_eq!(*state.borrow(), old);
        }
        assert!(apply_registry(
            Action::DeliveryOpt,
            &ledger,
            |s| {
                assert_eq!(s.0, DELIVERY_POLICY.0);
                Ok(Value::Dword(2))
            },
            |_, _| panic!("策略管理时禁止写入")
        )
        .is_err());
        ledger.mark_clean_shutdown().unwrap();
        drop(ledger);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn registry_plans_and_payloads() {
        for (a, count, value, admin) in [
            (Action::Dvr, 2, 0, false),
            (Action::Fth, 1, 0, true),
            (Action::Network, 1, u32::MAX, true),
            (Action::DeliveryOpt, 1, 1, true),
        ] {
            assert_eq!(Action::parse(a.id()).unwrap(), a);
            assert_eq!(a.settings().unwrap().len(), count);
            assert_eq!(a.desired(&Value::MissingKey).unwrap(), Value::Dword(value));
            assert_eq!(a.admin(), admin);
        }
        let old = [Value::MissingKey, Value::Sz(vec![65, 0, 0, 0])];
        let json = encode(&old).unwrap();
        assert!(decode(Action::Dvr, &json).is_err());
        let valid = [Value::MissingKey, Value::Dword(1)];
        let encoded = encode(&valid).unwrap();
        assert_eq!(decode(Action::Dvr, &encoded).unwrap(), valid);
        assert!(decode(Action::Dvr, &format!("{}{encoded}", " ".repeat(4096))).is_err());
        for bad in [
            Value::Dword(1),
            Value::Sz(vec![49]),
            Value::Sz(vec![49, 0, 0, 0, 50, 0]),
            Value::ExpandSz(vec![49, 0]),
        ] {
            assert!(decode(
                Action::AccessibilityHotkeys,
                &encode(&[bad, Value::Absent, Value::MissingKey]).unwrap()
            )
            .is_err());
        }
        assert!(decode(Action::Network, &json).is_err());
        assert!(decode(Action::Dvr, "{}").is_err());
        assert!(decode(Action::Power, &json).is_err());
        assert!(Action::parse(r"HKLM\Software").is_err());
    }
    #[test]
    fn partial_dvr_write_is_recoverable_and_conflicts_are_preserved() {
        use std::cell::RefCell;
        let old = [Value::Sz(vec![49, 0, 0, 0]), Value::MissingKey];
        let new = [Value::Dword(0), Value::Dword(0)];
        let state = RefCell::new(old.clone());
        let index = |s: Setting| usize::from(s.1 == CAPTURE.1);
        let read = |s| Ok(state.borrow()[index(s)].clone());
        let write = |s, v: &Value| {
            state.borrow_mut()[index(s)] = v.clone();
            Ok(())
        };
        let fail_second = |s: Setting, v: &Value| {
            if s.1 == CAPTURE.1 {
                return Err(AuditError::System("模拟写入拒绝".into()));
            }
            write(s, v)
        };
        assert!(change_with(Action::Dvr, &old, &new, read, fail_second).is_err());
        assert_eq!(state.borrow()[0], new[0]);
        change_with(Action::Dvr, &new, &old, read, write).unwrap();
        assert_eq!(*state.borrow(), old);
        change_with(Action::Dvr, &old, &new, read, write).unwrap();
        change_with(Action::Dvr, &new, &old, read, write).unwrap();
        assert_eq!(*state.borrow(), old);
        state.borrow_mut()[1] = Value::Dword(7);
        assert!(change_with(Action::Dvr, &old, &new, read, write).is_err());
        assert_eq!(*state.borrow(), [old[0].clone(), Value::Dword(7)]);
    }
    #[test]
    fn power_record_uses_tuner_format() {
        let entry = Action::Power.record(
            LedgerCategory::PowerPlan,
            Some(system::BALANCED.into()),
            system::HIGH.into(),
        );
        assert_eq!(entry.target, "powercfg");
        assert_eq!(entry.previous_value.as_deref(), Some(system::BALANCED));
        assert!(entry.reversible);
    }
    #[test]
    fn transient_repairs_are_not_reversible() {
        for a in [Action::Memory, Action::Dns] {
            assert!(
                !a.record(LedgerCategory::Memory, None, "ok".into())
                    .reversible
            );
            assert!(a.settings().is_err());
        }
    }
}
