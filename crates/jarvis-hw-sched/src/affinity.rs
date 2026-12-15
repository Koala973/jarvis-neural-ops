use crate::{HwSchedError, ProcessBoostLease};
use jarvis_protocol::{CpuAffinityPolicy, CpuCoreKind, CpuTopologyInfo};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::*;

pub fn compute_affinity_mask(
    topology: &CpuTopologyInfo,
    policy: CpuAffinityPolicy,
    custom_mask: Option<u64>,
) -> Result<u64, HwSchedError> {
    let (mut all, mut physical, mut performance, mut primary) = (0, 0, 0, 0);
    for core in &topology.cores {
        let Some(bit) = 1_u64.checked_shl(core.logical_id) else {
            continue;
        };
        all |= bit;
        if !core.is_smt_sibling {
            physical |= bit;
        }
        if core.kind == CpuCoreKind::Performance {
            performance |= bit;
        }
        if core.ccd_index == 0 {
            primary |= bit;
        }
    }
    let mask = match policy {
        CpuAffinityPolicy::AllCores => all,
        CpuAffinityPolicy::PhysicalNoSmt => physical,
        CpuAffinityPolicy::PCoresOnly if performance == 0 => all,
        CpuAffinityPolicy::PCoresOnly => performance,
        CpuAffinityPolicy::PrimaryCcdOnly => primary,
        CpuAffinityPolicy::CustomMask => all & custom_mask.unwrap_or_default(),
    };
    if mask == 0 {
        return Err(HwSchedError::InvalidMask(format!(
            "所选核心与本机可用核心没有交集，请重新选择（可用掩码 0x{all:X}）"
        )));
    }
    Ok(mask)
}

fn win32(op: &str) -> HwSchedError {
    HwSchedError::Win32(format!("{op}: {}", io::Error::last_os_error()))
}

fn protected(image: &str) -> bool {
    let name = image
        .rsplit('\\')
        .next()
        .unwrap_or(image)
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "vgc.exe" | "vgtray.exe" | "ace.exe" | "vgk.exe"
    ) || [
        "sguard",
        "easyanticheat",
        "battleye",
        "beservice",
        "belauncher",
        "vanguard",
        "ace-",
        "ace_",
        "anticheatexpert",
        "eaanticheat",
        "anticheat",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

// Check the image using the very handle that will receive the changes.
fn open(pid: u32) -> Result<Option<OwnedHandle>, HwSchedError> {
    if matches!(pid, 0 | 4) || pid == std::process::id() {
        return Err(HwSchedError::Win32(format!("protected PID {pid}")));
    }
    let raw = unsafe {
        OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if raw.is_null() {
        let err = io::Error::last_os_error();
        return if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            Ok(None)
        } else {
            Err(HwSchedError::Win32(format!("OpenProcess({pid}): {err}")))
        };
    }
    // OpenProcess returns an owned handle, closed on every exit path.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if exited(raw) {
        return Ok(None);
    }
    let mut image = vec![0u16; 32768];
    let mut len = image.len() as u32;
    if unsafe { QueryFullProcessImageNameW(raw, 0, image.as_mut_ptr(), &mut len) } == 0 {
        let err = win32("QueryFullProcessImageNameW");
        return if exited(raw) { Ok(None) } else { Err(err) };
    }
    if protected(&String::from_utf16_lossy(&image[..len as usize])) {
        return Err(HwSchedError::Win32(format!(
            "protected anti-cheat process {pid}"
        )));
    }
    Ok(Some(handle))
}

fn exited(handle: HANDLE) -> bool {
    let mut code = 0;
    unsafe { GetExitCodeProcess(handle, &mut code) != 0 && code != STILL_ACTIVE as u32 }
}

fn set_affinity(handle: HANDLE, mask: usize) -> Result<(), HwSchedError> {
    if unsafe { SetProcessAffinityMask(handle, mask) } == 0 {
        return Err(win32("SetProcessAffinityMask"));
    }
    Ok(())
}

fn set_priority(handle: HANDLE, priority: u32) -> Result<(), HwSchedError> {
    if unsafe { SetPriorityClass(handle, priority) } == 0 {
        return Err(win32("SetPriorityClass"));
    }
    Ok(())
}

pub(crate) fn read_qos(handle: HANDLE) -> Result<(u32, u32), HwSchedError> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    if unsafe {
        GetProcessInformation(
            handle,
            ProcessPowerThrottling,
            std::ptr::from_mut(&mut state).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    } == 0
    {
        return Err(win32("GetProcessInformation(ProcessPowerThrottling)"));
    }
    Ok((state.ControlMask, state.StateMask))
}

fn boosted_qos((control, state): (u32, u32)) -> (u32, u32) {
    (
        control | PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        state & !PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    )
}

pub(crate) fn set_qos(handle: HANDLE, (control, state): (u32, u32)) -> Result<(), HwSchedError> {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: control,
        StateMask: state,
    };
    if unsafe {
        SetProcessInformation(
            handle,
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    } == 0
    {
        return Err(win32("SetProcessInformation(ProcessPowerThrottling)"));
    }
    Ok(())
}

/// Hold the checked process handle while the caller durably records the undo data.
pub struct PreparedBoost {
    process: OwnedHandle,
    lease: ProcessBoostLease,
}

impl ProcessBoostLease {
    pub fn changed(&self) -> bool {
        self.applied_affinity != self.previous_affinity
            || self.priority_changed
            || self.previous_qos.is_some()
    }
}

impl PreparedBoost {
    pub fn lease(&self) -> &ProcessBoostLease {
        &self.lease
    }

    pub fn apply(self) -> Result<ProcessBoostLease, HwSchedError> {
        let handle = self.process.as_raw_handle();
        let mut applied = self.lease.clone();
        applied.applied_affinity = applied.previous_affinity;
        applied.priority_changed = false;
        applied.previous_qos = None;
        let result = (|| {
            if self.lease.applied_affinity != self.lease.previous_affinity {
                set_affinity(handle, self.lease.applied_affinity as usize)?;
                applied.applied_affinity = self.lease.applied_affinity;
            }
            if self.lease.priority_changed {
                set_priority(handle, HIGH_PRIORITY_CLASS)?;
                applied.priority_changed = true;
            }
            if let Some(old) = self.lease.previous_qos {
                set_qos(handle, boosted_qos(old))?;
                applied.previous_qos = Some(old);
            }
            Ok(applied.clone())
        })();
        if let Err(err) = &result {
            if let Err(undo) = restore_fields(handle, &applied) {
                return Err(HwSchedError::Win32(format!("{err}; rollback: {undo}")));
            }
        }
        result
    }
}

pub fn apply_process_game_boost(
    pid: u32,
    affinity_mask: u64,
    priority_boost: bool,
) -> Result<ProcessBoostLease, HwSchedError> {
    prepare_process_game_boost(pid, affinity_mask, priority_boost)?.apply()
}

pub fn prepare_process_game_boost(
    pid: u32,
    affinity_mask: u64,
    priority_boost: bool,
) -> Result<PreparedBoost, HwSchedError> {
    let process = open(pid)?.ok_or_else(|| HwSchedError::Win32(format!("PID {pid} exited")))?;
    let handle = process.as_raw_handle();
    let (mut original, mut system) = (0, 0);
    if unsafe { GetProcessAffinityMask(handle, &mut original, &mut system) } == 0 {
        return Err(win32("GetProcessAffinityMask"));
    }
    let previous_priority = unsafe { GetPriorityClass(handle) };
    if previous_priority == 0 {
        return Err(win32("GetPriorityClass"));
    }
    let mask = affinity_mask as usize & system;
    if mask == 0 || original == 0 {
        return Err(HwSchedError::InvalidMask(
            "empty system or process mask".into(),
        ));
    }
    let previous_qos = if priority_boost {
        let old = read_qos(handle)?;
        (old != boosted_qos(old)).then_some(old)
    } else {
        None
    };
    Ok(PreparedBoost {
        process,
        lease: ProcessBoostLease {
            pid,
            previous_affinity: original as u64,
            previous_priority,
            applied_affinity: mask as u64,
            priority_changed: priority_boost && previous_priority != HIGH_PRIORITY_CLASS,
            previous_qos,
        },
    })
}

pub fn restore_process_game_boost(lease: &ProcessBoostLease) -> Result<(), HwSchedError> {
    if !lease.changed() {
        return Ok(());
    }
    let Some(process) = open(lease.pid)? else {
        return Ok(());
    };
    restore_fields(process.as_raw_handle(), lease)
}

fn restore_fields(handle: HANDLE, lease: &ProcessBoostLease) -> Result<(), HwSchedError> {
    // A replay after a partial failure must not undo a later, unrelated change.
    let qos = if let Some(old) = lease.previous_qos {
        read_qos(handle).and_then(|now| {
            let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            if now == boosted_qos(now) {
                set_qos(
                    handle,
                    (
                        (now.0 & !speed) | (old.0 & speed),
                        (now.1 & !speed) | (old.1 & speed),
                    ),
                )
            } else {
                Ok(())
            }
        })
    } else {
        Ok(())
    };
    let priority = if lease.priority_changed {
        match unsafe { GetPriorityClass(handle) } {
            0 => Err(win32("GetPriorityClass")),
            HIGH_PRIORITY_CLASS => set_priority(handle, lease.previous_priority),
            _ => Ok(()),
        }
    } else {
        Ok(())
    };
    let affinity = if lease.previous_affinity != lease.applied_affinity {
        let (mut current, mut system) = (0, 0);
        if unsafe { GetProcessAffinityMask(handle, &mut current, &mut system) } == 0 {
            Err(win32("GetProcessAffinityMask"))
        } else if current as u64 == lease.applied_affinity {
            set_affinity(handle, lease.previous_affinity as usize)
        } else {
            Ok(())
        }
    } else {
        Ok(())
    };
    if exited(handle) {
        return Ok(());
    }
    affinity.and(priority).and(qos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_protocol::LogicalCpuInfo;
    use CpuAffinityPolicy::*;

    fn mock(n: u32, hybrid: bool) -> CpuTopologyInfo {
        let cores = (0..n)
            .map(|id| LogicalCpuInfo {
                logical_id: id,
                physical_core_id: id / 2,
                ccd_index: u32::from(id >= n / 2),
                is_smt_sibling: id % 2 == 1,
                efficiency_class: u8::from(hybrid && id < 8),
                kind: if !hybrid {
                    CpuCoreKind::Unified
                } else if id < 8 {
                    CpuCoreKind::Performance
                } else {
                    CpuCoreKind::Efficiency
                },
            })
            .collect();
        CpuTopologyInfo {
            brand: "mock".into(),
            logical_count: n as usize,
            physical_count: n as usize / 2,
            ccd_count: 2,
            has_hybrid_cores: hybrid,
            cores,
        }
    }

    #[test]
    fn policies() {
        for (t, all, physical, p, primary) in [
            (mock(16, false), 0xffff, 0x5555, 0xffff, 0xff),
            (mock(12, true), 0xfff, 0x555, 0xff, 0x3f),
        ] {
            for (policy, expected) in [
                (AllCores, all),
                (PhysicalNoSmt, physical),
                (PCoresOnly, p),
                (PrimaryCcdOnly, primary),
                (CustomMask, 0x85),
            ] {
                assert_eq!(
                    compute_affinity_mask(&t, policy, Some(0x10085)).unwrap(),
                    expected
                );
            }
            for mask in [None, Some(0), Some(1 << 63)] {
                assert!(matches!(
                    compute_affinity_mask(&t, CustomMask, mask),
                    Err(HwSchedError::InvalidMask(_))
                ));
            }
        }
    }

    #[test]
    fn custom_mask_requires_hardware_intersection() {
        let t = mock(8, false);
        for mask in [0, 0x100] {
            assert!(compute_affinity_mask(&t, CustomMask, Some(mask))
                .unwrap_err()
                .to_string()
                .contains("交集"));
        }
        assert_eq!(
            compute_affinity_mask(&t, CustomMask, Some(0x101)).unwrap(),
            1
        );
    }

    #[test]
    fn sparse_masks() {
        let mut t = mock(66, false);
        t.cores.retain(|c| c.logical_id >= 63);
        assert_eq!(compute_affinity_mask(&t, AllCores, None).unwrap(), 1 << 63);
        assert!(compute_affinity_mask(&t, PhysicalNoSmt, None).is_err());
        assert!(compute_affinity_mask(&t, PrimaryCcdOnly, None).is_err());
        t.cores.clear();
        assert!(compute_affinity_mask(&t, AllCores, None).is_err());
    }

    #[test]
    fn restores_disposable_child_and_accepts_exit() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        // The shell waits for EOF on its pipe and exits when wait() closes stdin.
        let mut child = Command::new("cmd.exe")
            .args(["/D", "/Q"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let handle = child.as_raw_handle();
        let read = || {
            let (mut mask, mut system) = (0, 0);
            assert_ne!(
                unsafe { GetProcessAffinityMask(handle, &mut mask, &mut system) },
                0
            );
            (mask as u64, unsafe { GetPriorityClass(handle) })
        };
        let original = read();
        let first = original.0 & original.0.wrapping_neg();
        let old_qos = read_qos(handle).unwrap();
        let unchanged = apply_process_game_boost(child.id(), original.0, false).unwrap();
        assert!(!unchanged.changed());
        let only_affinity = apply_process_game_boost(child.id(), first, false).unwrap();
        assert!(!only_affinity.priority_changed && only_affinity.previous_qos.is_none());
        set_priority(handle, BELOW_NORMAL_PRIORITY_CLASS).unwrap();
        set_qos(handle, boosted_qos(old_qos)).unwrap();
        restore_process_game_boost(&only_affinity).unwrap();
        assert_eq!(read(), (original.0, BELOW_NORMAL_PRIORITY_CLASS));
        assert_eq!(read_qos(handle).unwrap(), boosted_qos(old_qos));
        set_priority(handle, original.1).unwrap();
        set_qos(handle, old_qos).unwrap();
        let lease = apply_process_game_boost(child.id(), first, true).unwrap();
        assert_eq!(read(), (first, HIGH_PRIORITY_CLASS));
        assert_eq!((lease.previous_affinity, lease.previous_priority), original);
        restore_process_game_boost(&lease).unwrap();
        assert_eq!(read(), original);
        assert_eq!(read_qos(handle).unwrap(), old_qos);
        child.wait().unwrap();
        restore_process_game_boost(&lease).unwrap();
    }

    #[test]
    fn protects_system_self_and_anticheat() {
        for pid in [0, 4, std::process::id()] {
            assert!(apply_process_game_boost(pid, 1, true).is_err());
        }
        for name in [
            "SGuardSvc64.exe",
            "EasyAntiCheat_EOS.exe",
            "BEService.exe",
            "vgc.exe",
        ] {
            assert!(protected(name));
        }
    }
}
