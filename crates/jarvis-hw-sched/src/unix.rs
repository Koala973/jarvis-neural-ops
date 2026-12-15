use super::*;
use jarvis_ledger::LedgerStore;
use jarvis_protocol::*;
use std::{
    path::Path,
    process::{Child, Command},
};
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

impl ProcessBoostLease {
    pub fn changed(&self) -> bool {
        self.applied_affinity != self.previous_affinity
            || self.priority_changed
            || self.previous_qos.is_some()
    }
}

pub fn probe_cpu_topology() -> CpuTopologyInfo {
    let mut s = sysinfo::System::new();
    s.refresh_cpu_all();
    let logical_count = s.cpus().len();
    let physical_count = s.physical_core_count().unwrap_or(logical_count).max(1);
    let brand = s
        .cpus()
        .first()
        .map(|c| c.brand().to_owned())
        .unwrap_or_default();
    let cores = (0..logical_count)
        .map(|i| LogicalCpuInfo {
            logical_id: i as u32,
            physical_core_id: (i % physical_count) as u32,
            ccd_index: 0,
            is_smt_sibling: i >= physical_count,
            efficiency_class: 0,
            kind: CpuCoreKind::Unified,
        })
        .collect();
    CpuTopologyInfo {
        brand,
        logical_count,
        physical_count,
        ccd_count: 1,
        has_hybrid_cores: false,
        cores,
    }
}
pub fn probe_gpu_summary() -> GpuPolicySummary {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let adapter_name = NAME
        .get_or_init(|| {
            Command::new("/usr/sbin/system_profiler")
                .env("LC_ALL", "C")
                .arg("SPDisplaysDataType")
                .output()
                .ok()
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .find_map(|l| l.trim().strip_prefix("Chipset Model: ").map(String::from))
                })
                .unwrap_or_default()
        })
        .clone();
    GpuPolicySummary {
        vendor: adapter_name
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .into(),
        adapter_name,
        driver_version: String::new(),
        hags_enabled: None,
        mpo_disabled: None,
        game_dvr_disabled: None,
        shader_cache_dirs: vec![],
    }
}
pub fn query_timer_resolution_100ns() -> Option<u32> {
    None
}
#[derive(Default)]
pub struct SessionRuntimeLease(Option<Child>);
impl SessionRuntimeLease {
    pub fn acquire(_: bool, display: bool) -> Self {
        if !display {
            return Self(None);
        }
        let mut child = Command::new("/usr/bin/caffeinate")
            .args(["-di", "-w", &std::process::id().to_string()])
            .spawn()
            .ok();
        if child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
        {
            Self(child)
        } else {
            Self(None)
        }
    }
    pub fn timer_actual_100ns(&self) -> Option<u32> {
        None
    }
    pub fn display_awake_active(&self) -> bool {
        self.0.is_some()
    }
    pub fn release(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for SessionRuntimeLease {
    fn drop(&mut self) {
        self.release()
    }
}
fn unsupported() -> HwSchedError {
    HwSchedError::InvalidMask("macOS 由系统管理 CPU 亲和性和 GPU 策略".into())
}
pub struct PreparedBoost(ProcessBoostLease);
impl PreparedBoost {
    pub fn lease(&self) -> &ProcessBoostLease {
        &self.0
    }
    pub fn apply(self) -> Result<ProcessBoostLease, HwSchedError> {
        Err(unsupported())
    }
}
pub fn prepare_process_game_boost(_: u32, _: u64, _: bool) -> Result<PreparedBoost, HwSchedError> {
    Err(unsupported())
}
pub fn apply_process_game_boost(
    _: u32,
    _: u64,
    _: bool,
) -> Result<ProcessBoostLease, HwSchedError> {
    Err(unsupported())
}
pub fn restore_process_game_boost(_: &ProcessBoostLease) -> Result<(), HwSchedError> {
    Err(unsupported())
}
pub fn validate_gpu_executable(p: &Path) -> Result<(), HwSchedError> {
    if p.is_absolute() && p.symlink_metadata().is_ok_and(|m| m.is_file()) {
        Ok(())
    } else {
        Err(unsupported())
    }
}
pub fn apply_per_app_gpu_policy(
    _: &Path,
    _: bool,
    _: bool,
    _: &LedgerStore,
) -> Result<(Option<String>, String), HwSchedError> {
    Err(unsupported())
}
pub fn rollback_hw_entry(_: &LedgerEntry) -> Result<String, HwSchedError> {
    Err(unsupported())
}
#[test]
fn native_cores() {
    let t = probe_cpu_topology();
    assert_eq!(t.logical_count, t.cores.len());
    assert_ne!(
        compute_affinity_mask(&t, CpuAffinityPolicy::AllCores, None).unwrap(),
        0
    );
}
