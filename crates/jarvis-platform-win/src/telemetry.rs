#[cfg(windows)]
use std::ptr::null_mut;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvis_protocol::{DiskTelemetry, ProcessBrief, TelemetrySnapshot};
use sysinfo::{
    Components, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System,
    MINIMUM_CPU_UPDATE_INTERVAL,
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, RRF_RT_REG_SZ,
    },
};

#[cfg(windows)]
use crate::{nvml::NvmlSensor, wide};

#[derive(Default)]
pub(crate) struct Readings {
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub fan_pct: Option<u32>,
    pub util_pct: Option<u32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
}

impl Readings {
    pub fn available(&self) -> bool {
        self.temp_c.is_some()
            || self.power_w.is_some()
            || self.power_limit_w.is_some()
            || self.fan_pct.is_some()
            || self.util_pct.is_some()
            || self.vram_used_bytes.is_some()
            || self.vram_total_bytes.is_some()
    }
}

pub struct TelemetryCollector {
    system: System,
    disks: Disks,
    networks: Networks,
    last_sample: Instant,
    primed: bool,
    gpu_name: String,
    #[cfg(windows)]
    nvml: Option<NvmlSensor>,
    components: Components,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_all();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        let disks = Disks::new_with_refreshed_list();
        let networks = Networks::new_with_refreshed_list();
        #[cfg(windows)]
        let nvml = NvmlSensor::new();
        #[cfg(not(windows))]
        let gpu_name = gpu_name().unwrap_or_else(|| {
            if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                "Apple Silicon GPU".into()
            } else {
                "系统未提供 GPU 型号".into()
            }
        });
        #[cfg(windows)]
        let gpu_name = nvml
            .as_ref()
            .and_then(NvmlSensor::name)
            .or_else(gpu_name)
            .unwrap_or_else(|| "Windows Display Adapter".into());
        Self {
            system,
            disks,
            networks,
            last_sample: Instant::now(),
            primed: false,
            gpu_name,
            #[cfg(windows)]
            nvml,
            components: Components::new_with_refreshed_list(),
        }
    }

    pub fn sample(&mut self) -> TelemetrySnapshot {
        if !self.primed {
            if let Some(remaining) =
                MINIMUM_CPU_UPDATE_INTERVAL.checked_sub(self.last_sample.elapsed())
            {
                std::thread::sleep(remaining);
            }
            self.primed = true;
        }
        self.system.refresh_cpu_all();
        self.system.refresh_memory();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        self.disks.refresh(true);
        self.components.refresh(true);
        let cpu_temp_c = cpu_temperature(
            self.components
                .iter()
                .filter_map(|c| Some((c.label(), c.temperature()?))),
        );
        #[cfg(windows)]
        let gpu = self
            .nvml
            .as_ref()
            .map(NvmlSensor::sample)
            .unwrap_or_default();
        self.networks.refresh(true);
        let elapsed = self.last_sample.elapsed().as_secs_f64();
        self.last_sample = Instant::now();

        let mut rx = 0u64;
        let mut tx = 0u64;
        for (_, interface) in &self.networks {
            rx = rx.saturating_add(interface.received());
            tx = tx.saturating_add(interface.transmitted());
        }
        let mut processes: Vec<_> = self.system.processes().values().collect();
        // Reserve half the list for memory leaders, then fill the remaining
        // slots with distinct CPU leaders.
        processes.sort_unstable_by(|a, b| {
            b.memory()
                .cmp(&a.memory())
                .then_with(|| b.cpu_usage().total_cmp(&a.cpu_usage()))
                .then_with(|| a.pid().cmp(&b.pid()))
        });

        let mut top: Vec<_> = processes.iter().take(4).copied().collect();
        processes.sort_unstable_by(|a, b| {
            b.cpu_usage()
                .total_cmp(&a.cpu_usage())
                .then_with(|| b.memory().cmp(&a.memory()))
                .then_with(|| a.pid().cmp(&b.pid()))
        });
        for process in &processes {
            if top.len() == 8 {
                break;
            }
            if !top.iter().any(|selected| selected.pid() == process.pid()) {
                top.push(process);
            }
        }

        let logical_cpus = self.system.cpus().len();
        let mut top_processes: Vec<_> = top
            .into_iter()
            .map(|process| ProcessBrief {
                pid: process.pid().as_u32(),
                name: process.name().to_string_lossy().into_owned(),
                cpu_usage_pct: machine_cpu_pct(process.cpu_usage(), logical_cpus),
                memory_bytes: process.memory(),
            })
            .collect();
        top_processes.sort_unstable_by(|a, b| {
            b.cpu_usage_pct
                .total_cmp(&a.cpu_usage_pct)
                .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
                .then_with(|| a.pid.cmp(&b.pid))
        });

        #[cfg(not(windows))]
        let gpu = {
            let mut r = Readings::default();
            r.temp_c = gpu_temperature(
                self.components
                    .iter()
                    .filter_map(|c| Some((c.label(), c.temperature()?))),
            );
            r
        };
        let mut disks = Vec::new();
        for disk in self.disks.iter() {
            let mount = disk.mount_point().to_string_lossy().into_owned();
            #[cfg(not(windows))]
            if !include_unix_disk(&mount) {
                continue;
            }
            let raw_name = disk.name().to_string_lossy().into_owned();
            #[cfg(target_os = "macos")]
            let name = if mount == "/" && (raw_name.is_empty() || raw_name.starts_with("/dev/")) {
                "Macintosh HD".to_owned()
            } else {
                raw_name
            };
            #[cfg(not(target_os = "macos"))]
            let name = raw_name;
            disks.push(DiskTelemetry {
                mount_point: mount,
                name,
                file_system: disk.file_system().to_string_lossy().into_owned(),
                total_bytes: disk.total_space(),
                available_bytes: disk.available_space(),
                used_bytes: disk.total_space().saturating_sub(disk.available_space()),
            });
        }
        TelemetrySnapshot {
            timestamp_ms: timestamp_ms(),
            cpu_brand: self
                .system
                .cpus()
                .first()
                .map(|cpu| cpu.brand().trim().to_owned())
                .unwrap_or_default(),
            cpu_usage_pct: self.system.global_cpu_usage(),
            cpu_per_core_pct: self
                .system
                .cpus()
                .iter()
                .map(|core| core.cpu_usage())
                .collect(),
            memory_total_bytes: self.system.total_memory(),
            memory_used_bytes: self.system.used_memory(),
            memory_available_bytes: self.system.available_memory(),
            disks,
            net_rx_bytes_per_sec: bytes_per_second(rx, elapsed),
            net_tx_bytes_per_sec: bytes_per_second(tx, elapsed),
            gpu_name: self.gpu_name.clone(),
            gpu_temp_c: gpu.temp_c,
            gpu_power_w: gpu.power_w,
            gpu_power_limit_w: gpu.power_limit_w,
            gpu_fan_pct: gpu.fan_pct,
            gpu_util_pct: gpu.util_pct,
            gpu_vram_used_bytes: gpu.vram_used_bytes,
            gpu_vram_total_bytes: gpu.vram_total_bytes,
            cpu_temp_c,
            sensor_source: sensor_source(gpu.available(), cpu_temp_c.is_some()).map(str::to_owned),
            uptime_secs: System::uptime(),
            process_count: processes.len(),
            top_processes,
        }
    }
}

fn sensor_source(gpu: bool, cpu: bool) -> Option<&'static str> {
    #[cfg(windows)]
    {
        match (gpu, cpu) {
            (true, true) => Some("NVML + 传感器"),
            (true, false) => Some("NVML"),
            (false, true) => Some("系统传感器"),
            (false, false) => None,
        }
    }
    #[cfg(not(windows))]
    {
        if gpu || cpu {
            Some("系统传感器")
        } else {
            None
        }
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn include_unix_disk(mount: &str) -> bool {
    if mount == "/" {
        return true;
    }
    if mount.starts_with("/System/Volumes/")
        || mount.starts_with("/private/")
        || mount.starts_with("/dev")
        || mount.starts_with("/Library/Developer/CoreSimulator")
        || mount == "/Volumes/Recovery"
    {
        return false;
    }
    mount.starts_with("/Volumes/") || !mount.starts_with("/System")
}

#[cfg_attr(windows, allow(dead_code))]
fn gpu_temperature<'a>(readings: impl Iterator<Item = (&'a str, f32)>) -> Option<f32> {
    for (label, temp) in readings {
        if !(1.0..=125.0).contains(&temp) {
            continue;
        }
        let label = label.to_ascii_lowercase();
        if ["gpu", "agx"].iter().any(|s| label.contains(s)) {
            return Some(temp);
        }
    }
    None
}

fn cpu_temperature<'a>(readings: impl Iterator<Item = (&'a str, f32)>) -> Option<f32> {
    for (label, temp) in readings {
        if !(1.0..=125.0).contains(&temp) {
            continue;
        }
        let label = label.to_ascii_lowercase();
        if ["gpu", "nvme", "ssd", "disk", "battery", "nand", "wifi"]
            .iter()
            .any(|s| label.contains(s))
        {
            continue;
        }
        if [
            "cpu",
            "package",
            "tctl",
            "tdie",
            "core",
            "processor",
            "pacc",
            "eacc",
            "soc mtr",
            "tc0",
        ]
        .iter()
        .any(|s| label.contains(s))
        {
            return Some(temp);
        }
    }
    None
}

fn machine_cpu_pct(single_core_pct: f32, logical_cpus: usize) -> f32 {
    (single_core_pct / logical_cpus.max(1) as f32).clamp(0.0, 100.0)
}

fn bytes_per_second(bytes: u64, elapsed: f64) -> u64 {
    if elapsed > 0.0 {
        (bytes as f64 / elapsed).round() as u64
    } else {
        0
    }
}

pub fn timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(windows)]
struct RegistryKey(HKEY);

#[cfg(windows)]
impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

#[cfg(windows)]
fn gpu_name() -> Option<String> {
    let mut key = null_mut();
    let class =
        wide(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}");
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, class.as_ptr(), 0, KEY_READ, &mut key) }
        != ERROR_SUCCESS
    {
        return None;
    }
    let key = RegistryKey(key);
    let value = wide("DriverDesc");
    for index in 0.. {
        let mut child = [0u16; 256];
        let mut len = child.len() as u32;
        if unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                child.as_mut_ptr(),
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
        let mut name = [0u16; 512];
        let mut bytes = size_of_val(&name) as u32;
        if unsafe {
            RegGetValueW(
                key.0,
                child.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                name.as_mut_ptr().cast(),
                &mut bytes,
            )
        } == ERROR_SUCCESS
        {
            let description = String::from_utf16_lossy(&name[..bytes as usize / 2]);
            let description = description.trim_end_matches('\0').trim();
            if !description.is_empty()
                && !description
                    .to_ascii_lowercase()
                    .contains("microsoft basic display")
            {
                return Some(description.to_owned());
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn gpu_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let o = std::process::Command::new("/usr/sbin/system_profiler")
            .arg("SPDisplaysDataType")
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .find_map(|s| s.trim().strip_prefix("Chipset Model: ").map(String::from))
    })
    .clone()
}

#[cfg(not(windows))]
pub fn system_disk_space() -> Option<(u64, u64)> {
    let disks = Disks::new_with_refreshed_list();
    let root = disks
        .iter()
        .find(|d| d.mount_point() == std::path::Path::new("/"))?;
    Some((root.total_space(), root.available_space()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperatures_prefer_cpu_and_reject_invalid_or_unrelated_sensors() {
        let invalid = [
            ("CPU", f32::NAN),
            ("Tdie", 0.0),
            ("Package", 126.0),
            ("GPU Core", 50.0),
            ("NVMe Thermal", 30.0),
            ("unknown", 45.0),
            ("Computer", 35.0),
            ("ACPI", 32.0),
            ("Thermal Zone", 34.0),
        ];
        assert_eq!(cpu_temperature(invalid.into_iter()), None);
        assert_eq!(
            cpu_temperature([("Processor", 35.0)].into_iter()),
            Some(35.0)
        );
        assert_eq!(
            cpu_temperature([("ACPI", 35.0), ("Tctl", 62.0)].into_iter()),
            Some(62.0)
        );
    }

    #[test]
    fn source_only_reports_available_readings() {
        assert_eq!(sensor_source(false, false), None);
        assert_eq!(sensor_source(false, true), Some("系统传感器"));
        #[cfg(windows)]
        {
            assert_eq!(sensor_source(true, false), Some("NVML"));
            assert_eq!(sensor_source(true, true), Some("NVML + 传感器"));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(sensor_source(true, false), Some("系统传感器"));
            assert_eq!(sensor_source(true, true), Some("系统传感器"));
        }
    }

    #[test]
    fn macos_disk_filter_and_apple_silicon_sensors() {
        assert!(include_unix_disk("/"));
        assert!(include_unix_disk("/Volumes/ExternalSSD"));
        assert!(!include_unix_disk("/System/Volumes/Data"));
        assert!(!include_unix_disk("/System/Volumes/VM"));
        assert!(!include_unix_disk("/System/Volumes/Preboot"));
        assert!(!include_unix_disk("/Volumes/Recovery"));
        assert_eq!(
            cpu_temperature([("NAND CH0 temp", 34.0), ("pACC MTR Temp Sensor0", 48.5)].into_iter()),
            Some(48.5)
        );
        assert_eq!(
            gpu_temperature([("pACC MTR Temp Sensor0", 48.5), ("GPU MTR Temp Sensor1", 44.0)].into_iter()),
            Some(44.0)
        );
    }

    #[test]
    fn process_cpu_is_a_share_of_the_whole_machine() {
        assert_eq!(machine_cpu_pct(100.0, 8), 12.5);
        assert_eq!(machine_cpu_pct(800.0, 8), 100.0);
        assert_eq!(machine_cpu_pct(900.0, 8), 100.0);
        assert_eq!(machine_cpu_pct(-1.0, 8), 0.0);
        assert_eq!(machine_cpu_pct(25.0, 0), 25.0);
    }

    #[test]
    fn clean_snapshot_has_real_cpu_memory_and_processes() {
        fn assert_send<T: Send>() {}
        assert_send::<TelemetryCollector>();
        let mut collector = TelemetryCollector::new();
        let snapshot = collector.sample();
        println!(
            "{} | GPU {:?} °C, {:?} W, limit {:?} W, fan {:?} %, util {:?} %, VRAM {:?}/{:?} B | CPU {:?} °C | {:?}",
            snapshot.gpu_name, snapshot.gpu_temp_c, snapshot.gpu_power_w, snapshot.gpu_power_limit_w,
            snapshot.gpu_fan_pct, snapshot.gpu_util_pct, snapshot.gpu_vram_used_bytes,
            snapshot.gpu_vram_total_bytes, snapshot.cpu_temp_c, snapshot.sensor_source,
        );
        assert!(!snapshot.cpu_brand.is_empty());
        assert!(!snapshot.cpu_per_core_pct.is_empty());
        assert!(snapshot.memory_total_bytes > 0);
        assert!(snapshot.process_count > 0);
        assert_eq!(snapshot.top_processes.len(), snapshot.process_count.min(8));
        let top = &snapshot.top_processes;
        assert!(top.is_sorted_by_key(|p| (
            std::cmp::Reverse(p.cpu_usage_pct),
            std::cmp::Reverse(p.memory_bytes),
            p.pid,
        )));
        for p in top {
            let raw = collector
                .system
                .process(sysinfo::Pid::from_u32(p.pid))
                .unwrap();
            assert_eq!(
                p.cpu_usage_pct,
                machine_cpu_pct(raw.cpu_usage(), snapshot.cpu_per_core_pct.len())
            );
        }
        let mut memory: Vec<_> = collector
            .system
            .processes()
            .values()
            .map(|p| p.memory())
            .collect();
        memory.sort_unstable_by(|a, b| b.cmp(a));
        let mut selected: Vec<_> = top.iter().map(|p| p.memory_bytes).collect();
        selected.sort_unstable_by(|a, b| b.cmp(a));
        assert!(selected.starts_with(&memory[..memory.len().min(4)]));
        assert!(!snapshot.gpu_name.is_empty());
        assert_eq!(bytes_per_second(2_000, 0.5), 4_000);
    }
}
