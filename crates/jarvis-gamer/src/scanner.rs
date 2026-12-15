use crate::{
    rules::{key, Rules},
    store::validate,
};
use jarvis_protocol::GameProfile;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env, fs,
    path::{Path, PathBuf},
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, RRF_RT_REG_SZ,
};

#[derive(Default)]
pub struct Scan {
    pub games: BTreeMap<String, GameProfile>,
    pub sources: BTreeSet<String>,
}

fn steam_path() -> Option<PathBuf> {
    registry_string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").map(PathBuf::from)
}

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain([0]).collect()
}

fn registry_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let subkey = wide(subkey);
    let value = wide(value);
    let mut buf = vec![0u16; 32768];
    let mut n = (buf.len() * 2) as u32;
    // Both names are NUL terminated and n is the destination size in bytes.
    let result = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    if result != 0 || n <= 2 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize / 2 - 1]))
}

pub fn local(rules: &Rules) -> Scan {
    let mut scan = Scan::default();
    let mut steam = BTreeSet::from([PathBuf::from(r"C:\Program Files (x86)\Steam")]);
    steam.extend(steam_path());
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(root) = env::var_os(var) {
            steam.insert(PathBuf::from(root).join("Steam"));
        }
    }
    for root in steam {
        scan.steam(&root, rules);
    }
    let data = env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    scan.riot(&Path::new(&data).join("Riot Games"), rules);
    scan.uninstall_registry(rules);
    scan.epic(
        &PathBuf::from(data).join("Epic/EpicGamesLauncher/Data/Manifests"),
        rules,
    );
    for drive in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:/", drive as char));
        // Do not probe disconnected network drives or removable media.
        let wide = format!("{}:\\\0", drive as char)
            .encode_utf16()
            .collect::<Vec<_>>();
        if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide.as_ptr()) } != 3 {
            continue;
        }
        for name in [
            "WeGameApps",
            "WeGame/WeGameApps",
            "Program Files (x86)/WeGame/WeGameApps",
            "腾讯游戏",
        ] {
            scan.wegame(&root.join(name), rules);
        }
    }
    scan
}

// Valve KeyValues uses quoted strings, braces and // comments. Keep braces so
// the numeric app IDs in a library's nested "apps" table never become paths.
fn fields(file: &Path) -> Vec<(String, String)> {
    let Ok(data) = fs::read_to_string(file) else {
        return vec![];
    };
    let mut chars = data.chars().peekable();
    let mut result = vec![];
    let mut pending: Option<String> = None;
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => pending = None,
            '/' if chars.peek() == Some(&'/') => {
                chars.by_ref().take_while(|c| *c != '\n').for_each(drop);
            }
            '"' => {
                let mut token = String::new();
                while let Some(ch) = chars.next() {
                    match ch {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('\\' | '"')) => {
                            token.push(chars.next().unwrap())
                        }
                        _ => token.push(ch),
                    }
                }
                if let Some(k) = pending.take() {
                    result.push((k, token));
                } else {
                    pending = Some(token.to_lowercase());
                }
            }
            _ => {}
        }
    }
    result
}

fn paths(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

fn basename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(super) fn non_game(name: &str) -> bool {
    let exe = key(name);
    matches!(
        exe.as_str(),
        "dx_repair" | "deploy-application" | "helper" | "prerequisites" | "dotnet" | "msiexec"
    ) || [
        "webview2",
        "dotnetfx",
        "redist",
        "directx",
        "dxsetup",
        "oalinst",
        "physx",
        "ueprereq",
        "setup",
        "install",
        "unins",
        "update",
        "crash",
        "reporter",
        "bugreport",
        "launcher_helper",
        "launcherhelper",
        "browser",
        "cefprocess",
        "easyanticheat",
        "battleye",
    ]
    .iter()
    .any(|part| exe.contains(part))
}

fn candidate(path: &Path, rules: &Rules) -> bool {
    let name = basename(path).to_lowercase();
    name.ends_with(".exe")
        && !rules.protects(&name)
        && !non_game(&name)
        && !name.contains("anticheat")
        && !matches!(
            name.as_str(),
            "agent.exe"
                | "battle.net launcher.exe"
                | "riotclient.exe"
                | "riotclientfoundation.exe"
                | "origin.exe"
                | "ubisoftgamelauncher64.exe"
        )
}

fn runtime_dir(name: &str) -> bool {
    matches!(
        name,
        "engine"
            | "redist"
            | "_commonredist"
            | "support"
            | "easyanticheat"
            | "battleye"
            | "directx"
            | "common_apps"
            | "downloading"
            | "rail_user_data"
            | "rail_files"
    ) || name.starts_with("dependency_shared")
        || name.starts_with("runtime")
}

pub(super) fn clean_library(games: &mut Vec<GameProfile>) -> bool {
    let mut changed = false;
    games.retain_mut(|game| {
        let wegame = game.source.eq_ignore_ascii_case("wegame");
        let exe = key(&game.exe_name);
        // Keep manually named titles (e.g. Crash Bandicoot) unless a known runtime.
        if (non_game(&exe) && !game.source.eq_ignore_ascii_case("manual"))
            || exe.starts_with("dotnetfx")
            || exe.contains("webview2setup")
        {
            changed = true;
            return false;
        }
        if wegame {
            let mut parts = game.exe_path.split(['/', '\\']);
            while let Some(part) = parts.next() {
                if part.eq_ignore_ascii_case("common_apps") {
                    changed = true;
                    return false;
                }
                if part.eq_ignore_ascii_case("rail_apps")
                    && game.name.eq_ignore_ascii_case("rail_apps")
                {
                    if let Some(folder) = parts
                        .next()
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&game.exe_name))
                    {
                        game.name = folder.to_owned();
                        changed = true;
                    }
                    break;
                }
            }
        }
        true
    });
    changed
}

fn probe(dir: &Path, rules: &Rules) -> Option<PathBuf> {
    let mut queue = VecDeque::from([(dir.to_owned(), 0)]);
    let mut candidates = vec![];
    let folder = key(&basename(dir)).replace(' ', "");
    let mut budget = 12000;
    while let Some((root, depth)) = queue.pop_front() {
        for entry in fs::read_dir(&root).into_iter().flatten().flatten() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            // On Windows the directory enumeration already provides metadata.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                continue;
            }
            let name = basename(&path).to_lowercase();
            if meta.is_dir() && depth < 5 && !runtime_dir(&name) {
                queue.push_back((path, depth + 1));
            } else if meta.is_file() && candidate(&path, rules) {
                let score = (
                    !name.contains("launcher"),
                    // A bundled secondary title can have a larger Shipping binary
                    // than the primary game in the installation's Game directory.
                    depth == 1 && basename(&root).eq_ignore_ascii_case("game"),
                    name.ends_with("-shipping.exe"),
                    key(&name).replace(' ', "") == folder,
                    meta.len(),
                    std::cmp::Reverse(depth),
                );
                candidates.push((score, path));
            }
        }
        if budget == 0 {
            break;
        }
    }
    candidates.into_iter().max().map(|(_, path)| path)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EpicItem {
    display_name: String,
    install_location: PathBuf,
    launch_executable: PathBuf,
}

// Metadata and uninstall keys can contain stale paths, UNC names or junctions.
// Check the drive before touching the path, and reject redirected ancestors.
fn local_directory(dir: &Path) -> bool {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT};
    let mut parts = dir.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return false;
    };
    if parts.next() != Some(Component::RootDir) || dir.file_name().is_none() {
        return false;
    }
    let mut root = PathBuf::from(format!("{}:\\", drive as char));
    if unsafe { GetDriveTypeW(wide(&root.to_string_lossy()).as_ptr()) } != 3 {
        return false;
    }
    parts.all(|component| {
        let Component::Normal(part) = component else {
            return false;
        };
        if runtime_dir(&part.to_string_lossy().to_lowercase()) {
            return false;
        }
        root.push(part);
        root.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    })
}

fn publisher_source(publisher: &str, dir: &Path) -> Option<&'static str> {
    let publisher = publisher.trim().to_lowercase();
    for (source, brands) in [
        (
            "Battle.net",
            &["blizzard", "blizzard entertainment", "battle.net"][..],
        ),
        ("EA", &["electronic arts", "ea games", "ea sports"][..]),
        ("Ubisoft", &["ubisoft", "ubisoft entertainment"][..]),
    ] {
        if brands.iter().any(|brand| {
            publisher == *brand
                || publisher
                    .strip_prefix(brand)
                    .is_some_and(|s| s.starts_with([' ', ',', '.']))
                || dir
                    .ancestors()
                    .skip(1)
                    .any(|p| basename(p).eq_ignore_ascii_case(brand))
        }) {
            return Some(source);
        }
    }
    None
}

impl Scan {
    fn installed(&mut self, source: &str, title: &str, dir: &Path, rules: &Rules) {
        let folder = basename(dir);
        let title = if title.trim().is_empty() {
            &folder
        } else {
            title
        };
        if [title, &folder].iter().any(|s| {
            let name = s.trim().to_lowercase();
            matches!(
                name.as_str(),
                "windows"
                    | "program files"
                    | "program files (x86)"
                    | "programdata"
                    | "users"
                    | "games"
                    | "ea"
                    | "ea app"
                    | "ea desktop"
                    | "ea games"
                    | "electronic arts"
                    | "origin"
                    | "battle.net"
                    | "blizzard"
                    | "ubisoft"
                    | "ubisoft connect"
                    | "uplay"
                    | "riot games"
                    | "riot client"
                    | "riot vanguard"
            ) || name.contains("launcher")
                || non_game(&name)
        }) || !local_directory(dir)
        {
            return;
        }
        if let Some(path) = probe(dir, rules) {
            if key(&basename(&path)).contains("launcher") {
                return;
            }
            self.sources.insert(source.into());
            self.add(title.to_owned(), path, source, rules);
        }
    }

    fn riot(&mut self, root: &Path, rules: &Rules) {
        let mut dirs = BTreeSet::new();
        for folder in paths(&root.join("Metadata")).filter(|p| local_directory(p)) {
            for file in paths(&folder) {
                if !basename(&file)
                    .to_lowercase()
                    .ends_with(".product_settings.yaml")
                    || !file.symlink_metadata().is_ok_and(|m| m.is_file())
                {
                    continue;
                }
                let Ok(text) = fs::read_to_string(file) else {
                    continue;
                };
                let mut fallback = None;
                let mut full = None;
                // Only scalar paths are needed. JSON decoding handles escaped double quotes.
                for line in text.trim_start_matches('\u{feff}').lines() {
                    let Some((name, value)) = line.trim().split_once(':') else {
                        continue;
                    };
                    if matches!(
                        name,
                        "product_install_full_path" | "product_install_root" | "install_location"
                    ) {
                        let value = value.trim();
                        let path = serde_json::from_str::<String>(value)
                            .unwrap_or_else(|_| value.trim_matches(['\'', '"']).to_owned());
                        if name == "product_install_full_path" {
                            full = Some(PathBuf::from(path));
                        } else {
                            fallback = Some(PathBuf::from(path));
                        }
                    }
                }
                // The root may be a shared library or contain unrelated applications.
                dirs.extend(full.or(fallback));
            }
        }
        if let Ok(text) = fs::read_to_string(root.join("RiotClientInstalls.json")) {
            if let Ok(json) =
                serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
            {
                // Keys are game locations, values and rc_* entries identify the shared client.
                if let Some(map) = json.get("associated_client").and_then(|v| v.as_object()) {
                    dirs.extend(map.keys().map(PathBuf::from));
                }
            }
        }
        for dir in dirs {
            let name = if basename(&dir).eq_ignore_ascii_case("live") {
                dir.parent().map(basename).unwrap_or_default()
            } else {
                basename(&dir)
            };
            self.installed("Riot", &name, &dir, rules);
        }
    }

    fn uninstall(&mut self, publisher: &str, title: &str, dir: &Path, rules: &Rules) {
        if let Some(source) = publisher_source(publisher, dir) {
            self.installed(source, title, dir, rules);
        }
    }

    fn uninstall_registry(&mut self, rules: &Rules) {
        use std::ptr::{null, null_mut};
        // Explicit registry views cover native and WOW6432Node from either host bitness.
        let subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let mut root = null_mut();
            if unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    subkey.as_ptr(),
                    0,
                    KEY_READ | view,
                    &mut root,
                )
            } != 0
            {
                continue;
            }
            for index in 0.. {
                let mut name = [0u16; 256];
                let mut len = name.len() as u32;
                if unsafe {
                    RegEnumKeyExW(
                        root,
                        index,
                        name.as_mut_ptr(),
                        &mut len,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                } != 0
                {
                    break;
                }
                let key = String::from_utf16_lossy(&name[..len as usize]);
                let Some(path) = registry_string(root, &key, "InstallLocation") else {
                    continue;
                };
                let dir = Path::new(path.trim().trim_matches('"'));
                let publisher = registry_string(root, &key, "Publisher").unwrap_or_default();
                let title = registry_string(root, &key, "DisplayName").unwrap_or_default();
                self.uninstall(&publisher, &title, dir, rules);
            }
            unsafe { RegCloseKey(root) };
        }
    }

    fn add(&mut self, name: String, path: PathBuf, source: &str, rules: &Rules) {
        let game = GameProfile {
            id: String::new(),
            name,
            exe_name: basename(&path),
            exe_path: path.to_string_lossy().into_owned(),
            source: source.into(),
            enabled: true,
            cpu_policy: Default::default(),
            custom_core_mask: None,
            priority_boost: true,
            suppress_background: false,
            gpu_high_perf: false,
            disable_fso: false,
            power_plan_boost: false,
        };
        if validate(&game, rules).is_ok() {
            self.games.entry(key(&game.exe_name)).or_insert(game);
        }
    }

    pub fn steam(&mut self, root: &Path, rules: &Rules) {
        let mut libraries = BTreeSet::from([root.to_owned()]);
        for (k, value) in fields(&root.join("steamapps/libraryfolders.vdf")) {
            let path = PathBuf::from(value);
            if (k == "path" || k.parse::<u32>().is_ok()) && path.is_absolute() {
                libraries.insert(path);
            }
        }
        for library in libraries {
            let apps = library.join("steamapps");
            if !apps.is_dir() {
                continue;
            }
            self.sources.insert("Steam".into());
            for manifest in paths(&apps) {
                let file = basename(&manifest).to_lowercase();
                if !file.starts_with("appmanifest_") || !file.ends_with(".acf") {
                    continue;
                }
                let values: BTreeMap<_, _> = fields(&manifest).into_iter().collect();
                let (Some(id), Some(name), Some(dir)) = (
                    values.get("appid"),
                    values.get("name"),
                    values.get("installdir"),
                ) else {
                    continue;
                };
                // Steam also distributes applications such as Wallpaper Engine.
                if id == "431960"
                    || id.parse::<u32>().is_err()
                    || dir.is_empty()
                    || dir.contains(['/', '\\', ':'])
                    || matches!(dir.as_str(), "." | "..")
                {
                    continue;
                }
                if let Some(path) = probe(&apps.join("common").join(dir), rules) {
                    self.add(name.clone(), path, "Steam", rules);
                }
            }
        }
    }

    pub fn epic(&mut self, dir: &Path, rules: &Rules) {
        if !dir.is_dir() {
            return;
        }
        self.sources.insert("Epic".into());
        for file in paths(dir) {
            if !basename(&file).to_lowercase().ends_with(".item") {
                continue;
            }
            let Ok(data) = fs::read_to_string(file) else {
                continue;
            };
            let Ok(item) = serde_json::from_str::<EpicItem>(data.trim_start_matches('\u{feff}'))
            else {
                continue;
            };
            if !item.install_location.is_absolute() {
                continue;
            }
            let launch = item.install_location.join(&item.launch_executable);
            if launch.is_file() && candidate(&launch, rules) {
                self.add(item.display_name, launch, "Epic", rules);
            } else if let Some(path) = probe(&item.install_location, rules) {
                self.add(item.display_name, path, "Epic", rules);
            }
        }
    }

    pub fn wegame(&mut self, dir: &Path, rules: &Rules) {
        if !dir.is_dir() {
            return;
        }
        self.sources.insert("WeGame".into());
        for folder in paths(dir).filter(|p| {
            use std::os::windows::fs::MetadataExt;
            p.symlink_metadata().is_ok_and(|meta| {
                meta.is_dir()
                    && meta.file_attributes()
                        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                        == 0
            })
        }) {
            let name = basename(&folder).to_lowercase();
            if runtime_dir(&name) {
                continue;
            }
            if name == "rail_apps" {
                if !basename(dir).eq_ignore_ascii_case("rail_apps") {
                    self.wegame(&folder, rules);
                }
                continue;
            }
            if let Some(path) = probe(&folder, rules) {
                self.add(basename(&folder), path, "WeGame", rules);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Temp;

    #[test]
    fn riot_yaml_json_and_uninstall_views_only_collect_games() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let write = |path: &str, data: &str| {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, data).unwrap();
        };
        let yaml = root.join("Valorant/live");
        write(
            "Metadata/valorant.live/valorant.live.product_settings.yaml",
            &format!(
                "product_install_full_path: {:?}\nproduct_install_root: '{}'",
                yaml,
                root.join("Shared").display()
            ),
        );
        write(
            "Valorant/live/ShooterGame/Binaries/Win64/VALORANT-Win64-Shipping.exe",
            "game",
        );
        write("Valorant/live/vgc.exe", "not a game");
        write("Shared/unrelated.exe", "not a game");
        write("Riot Client/unrelated.exe", "client");
        write(
            "RiotClientInstalls.json",
            &serde_json::json!({
                "associated_client": { (root.join("League").display().to_string()): "riot.exe" },
                "rc_live": root.join("Riot Client"),
            })
            .to_string(),
        );
        write("League/Game/League of Legends.exe", "game");
        write("League/LeagueClient.exe", "big league client");
        write("League/RiotClientServices.exe", "even bigger client");
        let rules = Rules::builtin();
        let mut scan = Scan::default();
        scan.riot(root, &rules);
        assert_eq!(scan.games.len(), 2);
        assert_eq!(scan.games["valorant-win64-shipping"].name, "Valorant");
        assert_eq!(scan.games["league of legends"].source, "Riot");
        for (publisher, folder, game, source) in [
            (
                "Blizzard Entertainment, Inc.",
                "Diablo IV",
                "Diablo IV",
                "Battle.net",
            ),
            ("", "EA Games/MyGame", "MyGame", "EA"),
            ("Ubisoft", "Anno", "Anno", "Ubisoft"),
            ("Electronic Arts Inc.", "Sims", "TS4_x64", "EA"),
        ] {
            write(&format!("{folder}/{game}.exe"), "game");
            for junk in [
                "dotnetfx35",
                "MicrosoftEdgeWebView2Setup",
                "unins000",
                "MSIAfterburner",
                "Agent",
                "common_apps/garbage",
            ] {
                write(&format!("{folder}/{junk}.exe"), "larger than game");
            }
            scan.uninstall(publisher, game, &root.join(folder), &rules);
            assert_eq!(scan.games[&key(game)].source, source);
        }
        write("Unknown/junk.exe", "junk");
        scan.uninstall("UbisoftFake", "Unknown", &root.join("Unknown"), &rules);
        for name in [
            "EA app",
            "Ubisoft Game Launcher",
            "Battle.net",
            "common_apps",
        ] {
            write(&format!("{name}/junk.exe"), "junk");
            scan.uninstall("Electronic Arts", name, &root.join(name), &rules);
        }
        write("Tools/EADesktop.exe", "junk");
        write("Tools/installer.exe", "junk");
        write("Tools/agent.exe", "junk");
        scan.uninstall("Electronic Arts", "Tools", &root.join("Tools"), &rules);
        for invalid in [r"\\example\share\Games", r"C:\", "relative", ""] {
            assert!(!local_directory(Path::new(invalid)));
        }
        assert_eq!(scan.games.len(), 6);
        assert_eq!(scan.sources.len(), 4);
    }
}
