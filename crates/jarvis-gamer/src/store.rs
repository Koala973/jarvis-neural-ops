use crate::{
    rules::{key, Rules},
    GamerError,
};
use jarvis_protocol::{GameGuardMode, GameProfile};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    time::SystemTime,
};

const FILE: &str = "game_library.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub guard_enabled: bool,
    pub mode: GameGuardMode,
    pub exit_grace_secs: u64,
    pub library: Vec<GameProfile>,
    pub user_whitelist: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            guard_enabled: false,
            mode: GameGuardMode::Smart,
            exit_grace_secs: 5,
            library: vec![],
            user_whitelist: vec![],
        }
    }
}

impl Config {
    pub fn read(dir: &Path) -> Result<Self, GamerError> {
        match fs::read(dir.join(FILE)) {
            Ok(bytes) => {
                let mut json: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|e| GamerError::Invalid(e.to_string()))?;
                // Older libraries may omit the path entirely. Keep such entries
                // editable without granting them a process identity.
                if let Some(games) = json.get_mut("library").and_then(|v| v.as_array_mut()) {
                    for game in games.iter_mut().filter_map(|v| v.as_object_mut()) {
                        game.entry("exe_path").or_insert_with(|| "".into());
                    }
                }
                let mut config: Self =
                    serde_json::from_value(json).map_err(|e| GamerError::Invalid(e.to_string()))?;
                if crate::scanner::clean_library(&mut config.library) {
                    config.save(dir)?;
                }
                Ok(config)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), GamerError> {
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| GamerError::Invalid(e.to_string()))?;
        fs::create_dir_all(dir)?;
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp = dir.join(format!("{FILE}.{}.{stamp}.tmp", std::process::id()));
        let mut file = File::create_new(&temp)?;
        let write = || -> io::Result<()> {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, dir.join(FILE))
        };
        if let Err(e) = write() {
            let _ = fs::remove_file(temp);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn upsert(&mut self, mut p: GameProfile, rules: &Rules) -> Result<(), GamerError> {
        p.name = p.name.trim().to_owned();
        p.exe_name = p.exe_name.trim().to_owned();
        p.exe_path = p.exe_path.trim().to_owned();
        p.id = p.id.trim().to_owned();
        validate(&p, rules)?;
        let exe = key(&p.exe_name);
        let existing = self.library.iter().find(|g| key(&g.exe_name) == exe);
        if p.id.is_empty() {
            p.id = existing
                .map(|g| g.id.clone())
                .unwrap_or_else(|| format!("exe:{exe}"));
            // A profile can keep its old ID after the user changes its exe.
            // Rediscovering the old exe must not overwrite it or abort the scan.
            if existing.is_none() {
                let mut suffix = 2;
                while self.library.iter().any(|g| g.id == p.id) {
                    p.id = format!("exe:{exe}:{suffix}");
                    suffix += 1;
                }
            }
        } else if existing.is_some_and(|g| g.id != p.id) {
            return Err(GamerError::Invalid("游戏进程已存在".into()));
        }
        if let Some(old) = self.library.iter_mut().find(|g| g.id == p.id) {
            *old = p;
        } else {
            self.library.push(p);
        }
        Ok(())
    }
}

pub fn validate_name(name: &str) -> Result<(), GamerError> {
    if key(name).is_empty()
        || name.contains(['/', '\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
        || name.ends_with('.')
    {
        return Err(GamerError::Invalid("请填写有效的进程名".into()));
    }
    Ok(())
}

// Accept ordinary drive paths only. Check the resolved path too when it exists,
// so junctions and short aliases cannot turn a Windows binary into a game.
#[cfg(windows)]
pub(super) fn resolve_exe(path: &str, name: &str) -> io::Result<Option<std::path::PathBuf>> {
    let path = path.replace('/', "\\");
    let bytes = path.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || &bytes[1..3] != b":\\"
        || path.contains("..")
        || path[2..].contains([':', '*', '?', '"', '<', '>', '|'])
        || path.chars().any(char::is_control)
        || path[3..]
            .split('\\')
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
    {
        return Ok(None);
    }
    let file = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
    if file.len() <= 4 || !file.ends_with(".exe") || file != name.to_lowercase() {
        return Ok(None);
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let system = format!("{}\\", root.trim_end_matches('\\').to_lowercase());
    let local = |value: &str| {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let lower = value.to_lowercase();
        if lower.starts_with(r"c:\windows\")
            || lower.starts_with(&system)
            || lower.as_bytes().get(1..3) != Some(b":\\")
        {
            return false;
        }
        let drive = [lower.as_bytes()[0] as u16, b':' as u16, b'\\' as u16, 0];
        // Only removable, fixed, optical and RAM drives. No mapped network shares.
        matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 5 | 6)
    };
    if !local(&path) {
        return Ok(None);
    }
    let resolved = Path::new(&path).canonicalize()?;
    let value = resolved.to_string_lossy();
    Ok(local(value.strip_prefix(r"\\?\").unwrap_or(&value)).then_some(resolved))
}

pub fn validate(p: &GameProfile, rules: &Rules) -> Result<(), GamerError> {
    validate_name(&p.exe_name)?;
    if p.name.trim().is_empty() || rules.protects(&p.exe_name) {
        return Err(GamerError::Invalid("游戏名称为空或进程受保护".into()));
    }
    if p.cpu_policy == jarvis_protocol::CpuAffinityPolicy::CustomMask {
        jarvis_hw_sched::compute_affinity_mask(
            &jarvis_hw_sched::probe_cpu_topology(),
            p.cpu_policy,
            p.custom_core_mask,
        )?;
    }
    // A game may be uninstalled. Only a live process match requires an
    // existing executable and a successfully resolved identity.
    match resolve_exe(&p.exe_path, &p.exe_name) {
        Ok(Some(_)) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(None) => Err(GamerError::Invalid(
            "请填写 Windows 系统目录外、与进程名匹配的本地 .exe 绝对路径".into(),
        )),
    }
}

#[cfg(not(windows))]
pub(super) fn resolve_exe(path: &str, name: &str) -> io::Result<Option<std::path::PathBuf>> {
    let p = Path::new(path);
    if !p.is_absolute()
        || p.file_name().is_none_or(|n| n != name)
        || p.components().any(|c| c == std::path::Component::ParentDir)
    {
        return Ok(None);
    }
    let real = p.canonicalize()?;
    Ok((real.is_file()
        && real == p
        && !real.starts_with("/System")
        && !real.starts_with("/usr")
        && !real.starts_with("/bin")
        && !real.starts_with("/sbin"))
    .then_some(real))
}
