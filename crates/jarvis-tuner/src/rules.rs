use crate::{system, TunerError};
use std::{collections::HashMap, env, fs, path::Path};

const FILE: &str = "rules/tuner/protected_processes.toml";
const BUILTIN: &str = include_str!("../../../rules/tuner/protected_processes.toml");

pub(crate) fn normalized(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

#[derive(Default)]
pub(crate) struct Rules(HashMap<String, String>);

impl Rules {
    pub fn load() -> Result<Self, TunerError> {
        let mut rules = Self::default();
        let exe = env::current_exe().ok();
        let cwd = env::current_dir().ok();
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for root in [
            exe.as_deref().and_then(Path::parent),
            cwd.as_deref(),
            Some(workspace.as_path()),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(data) = fs::read_to_string(root.join(FILE)) {
                if rules.extend(&data).is_ok() {
                    break;
                }
            }
        }
        rules.extend(BUILTIN)?;
        Ok(rules)
    }

    fn extend(&mut self, data: &str) -> Result<(), TunerError> {
        let groups: std::collections::BTreeMap<String, Vec<String>> =
            toml::from_str(data.trim_start_matches('\u{feff}')).map_err(system)?;
        for (group, names) in groups {
            for name in names {
                self.0
                    .entry(normalized(&name))
                    .or_insert_with(|| group.clone());
            }
        }
        Ok(())
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }
    pub fn reason(&self, pid: u32, name: &str) -> Option<String> {
        if pid == std::process::id() {
            Some("Jarvis 自身".into())
        } else if pid <= 4 || name.is_empty() {
            Some("系统或身份未知".into())
        } else {
            self.0.get(&normalized(name)).cloned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_and_embedded_rules() {
        let mut rules = Rules::default();
        let data = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(FILE),
        )
        .unwrap();
        rules.extend(&data).unwrap();
        rules.extend("extra = ['MYapp.EXE']").unwrap();
        rules.extend(BUILTIN).unwrap();
        for name in [
            "sVcHoST.EXE",
            "System",
            "EXPLORER",
            "VgC",
            "SGuardSvc64.exe",
            "EasyAntiCheat",
            "Jarvis-daemon.EXE",
            "JARVIS-ui",
            "Cindy.exe",
            "agy.exe",
            "Antigravity.exe",
            "orca.exe",
            "codex.exe",
            "codex-windows-sandbox-service.exe",
            "claude.exe",
            "NVDisplay.Container.exe",
            "Razer Synapse.exe",
            "myapp",
        ] {
            assert!(rules.reason(127, name).is_some(), "{name}");
        }
        assert!(rules.reason(127, "notexplorer.exe").is_none());
    }
}
