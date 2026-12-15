use crate::rules::{key, Rules};
use jarvis_protocol::{CpuAffinityPolicy, GameProfile};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};
#[derive(Default)]
pub struct Scan {
    pub games: BTreeMap<String, GameProfile>,
    pub sources: BTreeSet<String>,
}
pub fn clean_library(g: &mut Vec<GameProfile>) -> bool {
    let n = g.len();
    let mut seen = BTreeSet::new();
    g.retain(|p| !p.exe_name.is_empty() && seen.insert(key(&p.exe_name)));
    g.len() != n
}
fn plist(app: &Path, field: &str) -> Option<String> {
    let o = Command::new("/usr/bin/plutil")
        .args(["-extract", field, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}
impl Scan {
    fn apps(&mut self, root: &Path, steam: bool, rules: &Rules) {
        for e in fs::read_dir(root).into_iter().flatten().flatten() {
            let app = e.path();
            if !e.file_type().is_ok_and(|t| t.is_dir())
                || app.extension().is_none_or(|s| s != "app")
            {
                continue;
            }
            if !steam
                && !plist(&app, "LSApplicationCategoryType").is_some_and(|s| s.ends_with("games"))
            {
                continue;
            }
            let Some(exe_name) = plist(&app, "CFBundleExecutable") else {
                continue;
            };
            if exe_name.contains('/') || rules.protects(&exe_name) {
                continue;
            }
            let path = app.join("Contents/MacOS").join(&exe_name);
            if !path.is_file() {
                continue;
            }
            let name = app.file_stem().unwrap().to_string_lossy().into_owned();
            let source = if steam { "Steam" } else { "Applications" }.to_string();
            self.games.insert(
                key(&exe_name),
                GameProfile {
                    id: String::new(),
                    name,
                    exe_name,
                    exe_path: path.display().to_string(),
                    source,
                    enabled: true,
                    cpu_policy: CpuAffinityPolicy::AllCores,
                    custom_core_mask: None,
                    priority_boost: false,
                    suppress_background: false,
                    gpu_high_perf: false,
                    disable_fso: false,
                    power_plan_boost: false,
                },
            );
        }
    }
}
pub fn local(rules: &Rules) -> Scan {
    let mut scan = Scan::default();
    scan.sources.insert("Applications".into());
    scan.apps(Path::new("/Applications"), false, rules);
    if let Some(h) = std::env::home_dir() {
        scan.apps(&h.join("Applications"), false, rules);
        let root = h.join("Library/Application Support/Steam/steamapps");
        if root.is_dir() {
            scan.sources.insert("Steam".into());
        }
        for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("appmanifest_")
                || entry.path().extension().is_none_or(|s| s != "acf")
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            for line in text.lines() {
                let mut fields = line.split('"');
                if fields.nth(1) == Some("installdir") {
                    if let Some(dir) = fields
                        .nth(1)
                        .filter(|d| !d.contains('/') && !matches!(*d, "." | ".." | ""))
                    {
                        scan.apps(&root.join("common").join(dir), true, rules)
                    }
                }
            }
        }
    }
    scan
}
