use crate::{registry, HwSchedError};
use jarvis_ledger::{LedgerStore, NewLedgerRecord};
use jarvis_protocol::{GpuPolicySummary, LedgerCategory, LedgerEntry};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER as USER, HKEY_LOCAL_MACHINE as MACHINE,
};

fn vendor(provider: &str, name: &str) -> String {
    let text = format!("{provider} {name}").to_ascii_lowercase();
    if text.contains("nvidia") {
        "NVIDIA"
    } else if text.contains("advanced micro devices")
        || text.contains("amd")
        || text.contains("radeon")
    {
        "AMD"
    } else if text.contains("intel") {
        "Intel"
    } else if provider.is_empty() {
        "Unknown"
    } else {
        provider
    }
    .to_owned()
}

fn rank(adapter: &str, vendor: &str) -> u8 {
    let name = adapter.to_ascii_lowercase();
    if [
        "basic display",
        "基本显示",
        "virtual",
        "remote",
        "idddriver",
        "indirect display",
    ]
    .iter()
    .any(|key| name.contains(key))
    {
        0
    } else if vendor == "NVIDIA"
        || name.contains("radeon rx")
        || name.contains("radeon pro")
        || name.contains("arc(tm) a")
        || name.contains("arc(tm) b")
    {
        3
    } else if matches!(vendor, "AMD" | "Intel") {
        2
    } else {
        1
    }
}

pub fn probe_gpu_summary() -> GpuPolicySummary {
    let mut result = GpuPolicySummary {
        adapter_name: "Unknown GPU".into(),
        vendor: "Unknown".into(),
        driver_version: String::new(),
        hags_enabled: registry::dword(
            MACHINE,
            r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
            "HwSchMode",
        )
        .map(|v| v == 2),
        mpo_disabled: registry::dword(
            MACHINE,
            r"SOFTWARE\Microsoft\Windows\Dwm",
            "OverlayTestMode",
        )
        .map(|v| v == 5),
        game_dvr_disabled: registry::dword(USER, r"System\GameConfigStore", "GameDVR_Enabled")
            .map(|v| v == 0),
        shader_cache_dirs: Vec::new(),
    };
    let mut best = None;
    for path in registry::adapter_keys() {
        let read = |name| registry::string(MACHINE, &path, name).ok().flatten();
        let Some(name) = read("DriverDesc").filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let provider = read("ProviderName")
            .or_else(|| read("Mfg"))
            .unwrap_or_default();
        let maker = vendor(&provider, &name);
        let score = rank(&name, &maker);
        if best.is_none_or(|old| score > old) {
            best = Some(score);
            result.adapter_name = name;
            result.vendor = maker;
            result.driver_version = read("DriverVersion").unwrap_or_default();
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        result.shader_cache_dirs = [
            "D3DSCache",
            r"NVIDIA\DXCache",
            r"NVIDIA\GLCache",
            r"AMD\DxCache",
            r"AMD\GLCache",
        ]
        .iter()
        .map(|dir| local.join(dir))
        .filter(|path| path.is_dir())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Setting {
    Gpu,
    Layers,
}

impl Setting {
    fn path(self) -> &'static str {
        match self {
            Self::Gpu => r"Software\Microsoft\DirectX\UserGpuPreferences",
            Self::Layers => r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers",
        }
    }
}

fn gpu_value(old: &str, enable: bool) -> Option<String> {
    let mut other = Vec::new();
    let mut changed = false;
    for part in old.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        if let Some((key, value)) = part.split_once('=') {
            if key.trim().eq_ignore_ascii_case("GpuPreference") && (enable || value.trim() == "2") {
                changed = true;
                continue;
            }
        }
        other.push(part);
    }
    if !enable && !changed {
        return Some(old.into());
    }
    if enable {
        other.push("GpuPreference=2");
    }
    (!other.is_empty()).then(|| format!("{};", other.join(";")))
}

fn layers_value(old: &str, enable: bool) -> Option<String> {
    const FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";
    let mut flags: Vec<_> = old.split_whitespace().collect();
    let count = flags.len();
    flags.retain(|v| !v.eq_ignore_ascii_case(FLAG));
    if !enable && flags.len() == count {
        return Some(old.into());
    }
    if enable {
        if !flags.contains(&"~") {
            flags.insert(0, "~");
        }
        flags.push(FLAG);
    }
    (!flags.is_empty() && flags.as_slice() != ["~"]).then(|| flags.join(" "))
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Snapshot {
    setting: Setting,
    value: Option<String>,
}

fn local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // Removable, fixed, optical and RAM drives. Exclude mapped network drives.
    path.is_absolute() && matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6)
}

pub fn validate_gpu_executable(path: &Path) -> Result<(), HwSchedError> {
    if !local_drive(path)
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        || !path.is_file()
        || !path.canonicalize().is_ok_and(|real| local_drive(&real))
    {
        return Err(HwSchedError::Win32(
            "请填写本机已存在的游戏 .exe 文件绝对路径".into(),
        ));
    }
    Ok(())
}

fn save(target: &str, snapshot: &Snapshot) -> Result<(), HwSchedError> {
    registry::write(snapshot.setting.path(), target, snapshot.value.as_deref())
}

pub fn apply_per_app_gpu_policy(
    exe_path: &Path,
    gpu_high_perf: bool,
    disable_fso: bool,
    ledger: &LedgerStore,
) -> Result<(Option<String>, String), HwSchedError> {
    let target = exe_path
        .to_str()
        .ok_or_else(|| HwSchedError::Win32("游戏路径包含无效字符".into()))?;
    apply_policy(
        target,
        gpu_high_perf,
        disable_fso,
        ledger,
        |setting| registry::string(USER, setting.path(), target),
        |snapshot| save(target, snapshot),
    )
}

fn apply_policy(
    target: &str,
    gpu_high_perf: bool,
    disable_fso: bool,
    ledger: &LedgerStore,
    read: impl Fn(Setting) -> Result<Option<String>, HwSchedError>,
    mut write: impl FnMut(&Snapshot) -> Result<(), HwSchedError>,
) -> Result<(Option<String>, String), HwSchedError> {
    validate_gpu_executable(Path::new(target))?;
    let mut before = Vec::new();
    let mut after = Vec::new();
    for (setting, enabled) in [
        (Setting::Gpu, gpu_high_perf),
        (Setting::Layers, disable_fso),
    ] {
        let value = read(setting)?;
        if value.is_none() && !enabled {
            continue;
        }
        let old = value.as_deref().unwrap_or_default();
        let next = match setting {
            Setting::Gpu => gpu_value(old, enabled),
            Setting::Layers => layers_value(old, enabled),
        };
        if value != next {
            before.push(Snapshot { setting, value });
            after.push(Snapshot {
                setting,
                value: next,
            });
        }
    }
    if after.is_empty() {
        return Ok((None, "每应用图形策略无需更改".into()));
    }
    // Both writes form one user-visible undo action. Persist both before touching HKCU.
    let entry = ledger.record_applied(NewLedgerRecord {
        checkpoint_id: None,
        category: LedgerCategory::GpuPreference,
        title: "游戏显卡与全屏优化策略".into(),
        target: target.into(),
        previous_value: Some(
            serde_json::to_string(&before).map_err(jarvis_ledger::LedgerError::from)?,
        ),
        applied_value: serde_json::to_string(&after).map_err(jarvis_ledger::LedgerError::from)?,
        reversible: true,
        auto_restore_on_crash: false,
    })?;
    for (index, change) in after.iter().enumerate() {
        if let Err(err) = write(change) {
            for undo in before[..index].iter().rev() {
                write(undo).map_err(|undo_err| {
                    HwSchedError::Win32(format!("{err}; rollback {}: {undo_err}", entry.id))
                })?;
            }
            ledger.mark_rolled_back(&entry.id)?;
            return Err(err);
        }
    }
    Ok((
        Some(entry.id),
        if !gpu_high_perf && !disable_fso {
            "已清除游戏的高性能显卡与禁用全屏优化覆盖，重新启动游戏后生效".into()
        } else {
            "已更新每应用图形策略，重新启动游戏后生效".into()
        },
    ))
}

pub fn rollback_hw_entry(entry: &LedgerEntry) -> Result<String, HwSchedError> {
    restore(entry, |snapshot| save(&entry.target, snapshot))
}

fn restore(
    entry: &LedgerEntry,
    mut write: impl FnMut(&Snapshot) -> Result<(), HwSchedError>,
) -> Result<String, HwSchedError> {
    if entry.category != LedgerCategory::GpuPreference || !entry.reversible {
        return Err(HwSchedError::Win32("invalid GPU ledger entry".into()));
    }
    // Undo must still work after the game has been uninstalled.
    if entry.target.contains('\0') || !Path::new(&entry.target).is_absolute() {
        return Err(HwSchedError::Win32("图形策略账本路径无效".into()));
    }
    let json = entry
        .previous_value
        .as_deref()
        .ok_or_else(|| HwSchedError::Win32("missing GPU snapshot".into()))?;
    let before: Vec<Snapshot> =
        serde_json::from_str(json).map_err(jarvis_ledger::LedgerError::from)?;
    for snapshot in before.iter().rev() {
        write(snapshot)?;
    }
    Ok("已还原每应用图形策略".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn machine_gpu() {
        let gpu = probe_gpu_summary();
        println!("{gpu:?}");
        assert!(!gpu.adapter_name.is_empty() && gpu.adapter_name != "Unknown GPU");
        assert!(!gpu.driver_version.is_empty());
        assert!(gpu.shader_cache_dirs.iter().all(|s| Path::new(s).is_dir()));
    }

    #[test]
    fn prefer_discrete_gpu() {
        assert_eq!(vendor("Advanced Micro Devices, Inc.", ""), "AMD");
        assert!(rank("AMD Radeon RX 7800 XT", "AMD") > rank("Intel UHD Graphics", "Intel"));
        assert!(
            rank("Intel UHD Graphics", "Intel")
                > rank("Microsoft Basic Display Adapter", "Microsoft")
        );
    }

    #[test]
    fn gpu_preferences() {
        let old = "AutoHDREnable=1;GpuPreference=1;SwapEffectUpgradeEnable=0;";
        let next = gpu_value(old, true).unwrap();
        assert_eq!(
            next,
            "AutoHDREnable=1;SwapEffectUpgradeEnable=0;GpuPreference=2;"
        );
        assert_eq!(gpu_value(&next, true).as_deref(), Some(next.as_str()));
        assert_eq!(
            gpu_value(&next, false).unwrap(),
            "AutoHDREnable=1;SwapEffectUpgradeEnable=0;"
        );
        assert_eq!(gpu_value(old, false).as_deref(), Some(old));
        assert_eq!(gpu_value("GpuPreference=2;", false), None);
    }

    #[test]
    fn fullscreen_layers() {
        let old = "~ RUNASADMIN HIGHDPIAWARE";
        let next = layers_value(old, true).unwrap();
        assert_eq!(
            next,
            "~ RUNASADMIN HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE"
        );
        assert_eq!(layers_value(&next, true).unwrap(), next);
        assert_eq!(layers_value(&next, false).as_deref(), Some(old));
        assert_eq!(
            layers_value("~ disabledxmaximizedwindowedmode", false),
            None
        );
        assert_eq!(
            layers_value("~ MYDISABLEDXMAXIMIZEDWINDOWEDMODE", false).unwrap(),
            "~ MYDISABLEDXMAXIMIZEDWINDOWEDMODE"
        );
    }

    #[test]
    fn ledger_precedes_writes_and_recovers_partial_failure() {
        use jarvis_protocol::LedgerStatus;
        use std::time::{SystemTime, UNIX_EPOCH};
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("jarvis-hw-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let ledger = LedgerStore::open(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let target = exe.to_str().unwrap();
        let original = [None, Some("~  RUNASADMIN ".to_owned())];
        let mut current = original.clone();
        for fail in [true, false] {
            let result = apply_policy(
                target,
                true,
                true,
                &ledger,
                |key| Ok(original[key as usize].clone()),
                |change| {
                    let snapshot = ledger.snapshot();
                    let entry = &snapshot.entries[0];
                    assert!(entry.reversible && !entry.auto_restore_on_crash);
                    assert_eq!(entry.category, LedgerCategory::GpuPreference);
                    assert_eq!(entry.status, LedgerStatus::Applied);
                    if fail && change.setting == Setting::Layers {
                        return Err(HwSchedError::Win32("injected failure".into()));
                    }
                    current[change.setting as usize] = change.value.clone();
                    Ok(())
                },
            );
            if fail {
                assert!(result.is_err());
                assert_eq!(
                    ledger.snapshot().entries[0].status,
                    LedgerStatus::RolledBack
                );
            } else {
                assert_ne!(current, original);
                let id = result.unwrap().0.unwrap();
                let entry = ledger.get_entry(&id).unwrap();
                restore(&entry, |change| {
                    current[change.setting as usize] = change.value.clone();
                    Ok(())
                })
                .unwrap();
            }
            assert_eq!(current, original);
        }
        ledger.mark_clean_shutdown().unwrap();
        drop(ledger);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_paths_never_write_and_clearing_both_overrides_is_atomic() {
        use jarvis_protocol::LedgerStatus;
        use std::time::{SystemTime, UNIX_EPOCH};
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("jarvis-hw-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let ledger = LedgerStore::open(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let target = exe.to_str().unwrap();
        for path in [
            Path::new("relative.exe"),
            Path::new(r"\\server\share\game.exe"),
            &dir,
            &dir.join("missing.exe"),
        ] {
            assert!(apply_per_app_gpu_policy(path, false, false, &ledger).is_err());
        }
        let overrides = [
            Some("GpuPreference=2;".to_string()),
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE".to_string()),
        ];
        assert!(ledger.snapshot().entries.is_empty());
        let mut current = overrides.clone();
        for fail in [true, false] {
            let result = apply_policy(
                target,
                false,
                false,
                &ledger,
                |key| Ok(overrides[key as usize].clone()),
                |change| {
                    assert_eq!(ledger.snapshot().entries[0].status, LedgerStatus::Applied);
                    if fail && change.setting == Setting::Layers {
                        return Err(HwSchedError::Win32("injected failure".into()));
                    }
                    current[change.setting as usize] = change.value.clone();
                    Ok(())
                },
            );
            if fail {
                assert!(result.is_err());
                assert_eq!(
                    ledger.snapshot().entries[0].status,
                    LedgerStatus::RolledBack
                );
            } else {
                let (id, msg) = result.unwrap();
                assert!(msg.contains("已清除"));
                assert_eq!(current, [None, None]);
                restore(&ledger.get_entry(&id.unwrap()).unwrap(), |change| {
                    current[change.setting as usize] = change.value.clone();
                    Ok(())
                })
                .unwrap();
            }
            assert_eq!(current, overrides);
        }
        ledger.mark_clean_shutdown().unwrap();
        drop(ledger);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_roundtrip() {
        for value in [
            None,
            Some(String::new()),
            Some("  游戏;GpuPreference=1; ".into()),
        ] {
            let snapshots = vec![
                Snapshot {
                    setting: Setting::Gpu,
                    value,
                },
                Snapshot {
                    setting: Setting::Layers,
                    value: Some("~ RUNASADMIN".into()),
                },
            ];
            let json = serde_json::to_string(&snapshots).unwrap();
            assert_eq!(
                serde_json::from_str::<Vec<Snapshot>>(&json).unwrap(),
                snapshots
            );
        }
    }
}
