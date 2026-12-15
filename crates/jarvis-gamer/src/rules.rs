use jarvis_protocol::ProtectedRuleEntry;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::Path,
};

const FILE: &str = "rules/gamer/game_rules.toml";
const BUILTIN: &str = include_str!("../../../rules/gamer/game_rules.toml");
const SYSTEM: &str = include_str!("../../../rules/tuner/protected_processes.toml");

pub fn key(name: &str) -> String {
    let lower = name.trim().trim_end_matches([' ', '.']).to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Groups {
    anticheat: Vec<String>,
    peripheral: Vec<String>,
    platform: Vec<String>,
    voice: Vec<String>,
    streaming: Vec<String>,
    overlay: Vec<String>,
    security: Vec<String>,
    assistant: Vec<String>,
}

#[derive(Default)]
pub struct Rules {
    exact: HashSet<String>,
    prefixes: Vec<String>,
    pub anticheat: Vec<ProtectedRuleEntry>,
    pub peripheral: Vec<ProtectedRuleEntry>,
}

impl Rules {
    pub fn builtin() -> Self {
        let mut rules = Self::default();
        let system: BTreeMap<String, Vec<String>> =
            toml::from_str(SYSTEM).expect("embedded tuner rules");
        rules
            .exact
            .extend(system.values().flatten().map(|n| key(n)));
        rules.extend(toml::from_str(BUILTIN).expect("embedded game rules"));
        rules
    }

    pub fn load(dir: &Path, whitelist: &[String]) -> Self {
        let mut rules = Self::builtin();
        rules.exact.extend(whitelist.iter().map(|n| key(n)));
        let exe = env::current_exe().ok();
        let cwd = env::current_dir().ok();
        for root in [
            Some(dir),
            exe.as_deref().and_then(Path::parent),
            cwd.as_deref(),
            Some(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .as_path(),
            ),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(data) = fs::read_to_string(root.join(FILE)) {
                if let Ok(groups) = toml::from_str(data.trim_start_matches('\u{feff}')) {
                    rules.extend(groups);
                    break;
                }
            }
        }
        rules
    }

    fn extend(&mut self, groups: Groups) {
        for (group, label, names) in [
            ("anticheat", "反作弊", groups.anticheat),
            ("peripheral", "外设与音视频", groups.peripheral),
            ("voice", "语音通信", groups.voice),
            ("streaming", "直播与推流", groups.streaming),
            ("overlay", "覆盖层与监控", groups.overlay),
            ("security", "安全防护", groups.security),
            ("assistant", "AI 宿主与协同代理", groups.assistant),
            ("platform", "游戏平台与加速器", groups.platform),
        ] {
            for pattern in names {
                let name = key(&pattern);
                if name.is_empty() {
                    continue;
                }
                let entries = if group == "anticheat" {
                    &mut self.anticheat
                } else {
                    &mut self.peripheral
                };
                if entries
                    .iter()
                    .any(|e| e.group == group && key(&e.pattern) == name)
                {
                    continue;
                }
                if group == "anticheat" {
                    self.prefixes.push(name.clone());
                }
                self.exact.insert(name);
                entries.push(ProtectedRuleEntry {
                    pattern,
                    group: group.into(),
                    label: label.into(),
                    user_added: false,
                });
            }
        }
    }

    pub fn protects(&self, name: &str) -> bool {
        let k = key(name);
        k.is_empty()
            || self.exact.contains(&k)
            || self.prefixes.iter().any(|prefix| k.starts_with(prefix))
    }
}
