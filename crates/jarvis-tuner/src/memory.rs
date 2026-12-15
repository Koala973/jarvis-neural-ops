use crate::{
    process_gov::{writable, Processes},
    rules::Rules,
    system, Journal, TunerError,
};
use jarvis_protocol::{LedgerCategory, MemoryPurgeResult};
use std::{
    mem::{size_of, zeroed},
    os::windows::io::AsRawHandle,
};
use windows_sys::{
    core::{s, w},
    Win32::{
        Foundation::{STATUS_ACCESS_DENIED, STATUS_PRIVILEGE_NOT_HELD},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            ProcessStatus::EmptyWorkingSet,
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::PROCESS_SET_QUOTA,
        },
    },
};

pub fn sample() -> Result<(u64, u64), TunerError> {
    let mut status: MEMORYSTATUSEX = unsafe { zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(system(std::io::Error::last_os_error()));
    }
    Ok((status.ullAvailPhys, status.ullTotalPhys))
}

fn purge_standby() -> Option<i32> {
    type NtSetSystemInformation = unsafe extern "system" fn(i32, *mut u32, u32) -> i32;
    const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;
    const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
    // ntdll is loaded for the lifetime of the process. Do not free its borrowed handle.
    unsafe {
        let module = GetModuleHandleW(w!("ntdll.dll"));
        if module.is_null() {
            return None;
        }
        let address = GetProcAddress(module, s!("NtSetSystemInformation"))?;
        let set: NtSetSystemInformation = std::mem::transmute(address);
        let mut command = MEMORY_PURGE_STANDBY_LIST;
        Some(set(
            SYSTEM_MEMORY_LIST_INFORMATION,
            &mut command,
            size_of::<u32>() as u32,
        ))
    }
}

fn note(trimmed: usize, standby: bool, status: Option<i32>) -> String {
    let mut text = if trimmed > 0 {
        "已释放进程工作集"
    } else {
        "无可释放的进程工作集"
    }
    .to_owned();
    if standby {
        text.push_str(&match status {
            Some(0) => "；已释放系统 Standby 缓存".into(),
            Some(STATUS_PRIVILEGE_NOT_HELD | STATUS_ACCESS_DENIED) => {
                "；释放系统 Standby 缓存需管理员权限".into()
            }
            Some(code) => format!("；系统未释放 Standby 缓存 (NTSTATUS {code:#010X})"),
            None => "；系统不支持释放 Standby 缓存".into(),
        });
    }
    text
}

pub fn purge(
    processes: &Processes,
    rules: &Rules,
    include_standby: bool,
    journal: &Journal,
) -> Result<MemoryPurgeResult, TunerError> {
    let (list, _) = processes.all(rules);
    let before = sample()?.0;
    let trimmed = list
        .into_iter()
        .filter(|p| !p.protected)
        .filter_map(|p| writable(rules, p.pid, PROCESS_SET_QUOTA).ok())
        .filter(|(h, _)| unsafe { EmptyWorkingSet(h.as_raw_handle()) != 0 })
        .count();
    let status = if include_standby {
        purge_standby()
    } else {
        None
    };
    let after = sample()?.0;
    let mut result = MemoryPurgeResult {
        before_available_bytes: before,
        after_available_bytes: after,
        reclaimed_bytes: after.saturating_sub(before),
        trimmed_processes: trimmed,
        standby_purged: status == Some(0),
        note: note(trimmed, include_standby, status),
        ledger_entry_id: None,
    };
    match journal.record(
        LedgerCategory::Memory,
        "释放内存",
        "memory",
        None,
        serde_json::to_string(&result).map_err(system)?,
    ) {
        Ok(Some(id)) => result.ledger_entry_id = Some(id),
        Ok(None) => result.note.push_str("；账本尚未接入，未记录审计"),
        Err(err) => result.note.push_str(&format!("；审计记录失败 ({err})")),
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standby_denied_is_not_an_error() {
        assert_eq!(
            note(3, true, Some(STATUS_PRIVILEGE_NOT_HELD)),
            "已释放进程工作集；释放系统 Standby 缓存需管理员权限"
        );
        assert!(!note(0, false, None).contains("Standby"));
        assert!(note(2, true, Some(0)).contains("已释放系统"));
    }
}
