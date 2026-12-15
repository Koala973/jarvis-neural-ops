use super::*;
use std::{fs, time::SystemTime};

pub(crate) struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("jarvis-gamer-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn profile(exe: &str) -> GameProfile {
    GameProfile {
        id: String::new(),
        name: "模拟游戏".into(),
        exe_name: exe.into(),
        exe_path: format!(r"C:\Games\{exe}"),
        source: "manual".into(),
        enabled: true,
        cpu_policy: Default::default(),
        custom_core_mask: None,
        priority_boost: false,
        suppress_background: false,
        gpu_high_perf: false,
        disable_fso: false,
        power_plan_boost: false,
    }
}

#[test]
fn hot_rules_and_whitelist_never_become_games() {
    let tmp = Temp::new();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    let builtin = include_str!("../../../rules/gamer/game_rules.toml");
    let groups: std::collections::BTreeMap<String, Vec<String>> = toml::from_str(builtin).unwrap();
    assert_eq!(groups.len(), 8);
    let builtin = Rules::builtin();
    for (group, label) in [
        ("platform", "游戏平台与加速器"),
        ("voice", "语音通信"),
        ("streaming", "直播与推流"),
        ("overlay", "覆盖层与监控"),
        ("security", "安全防护"),
        ("assistant", "AI 宿主与协同代理"),
        ("peripheral", "外设与音视频"),
    ] {
        for name in &groups[group] {
            assert!(builtin.peripheral.iter().any(|entry| entry.pattern == *name
                && entry.group == group
                && entry.label == label));
            assert!(builtin.protects(&key(name)));
        }
    }
    for name in [
        "uu_ball",
        "steam++",
        "Mihomo",
        "DiscordCanary",
        "PRISMLiveStudio",
        "NVIDIA Share",
        "HipsTray",
    ] {
        assert!(builtin.protects(name));
    }
    let rules = Rules::load(&tmp.0, &[]);
    for name in groups.values().flatten() {
        assert!(rules.protects(&name.to_uppercase()), "{name}");
    }
    games.add_whitelist("Mine.exe").unwrap();
    for name in [
        "sguard64.EXE",
        "VGC.exe",
        "dIsCoRd.Exe",
        "steam",
        "lsass.exe",
        "AntiCheatExpertService.exe",
        "mine",
        " ",
        "a/b.exe",
    ] {
        assert!(games.upsert_profile(profile(name)).is_err(), "{name}");
    }
    let mut game = profile("Game.exe");
    game.exe_path = r"C:\Games\SGuard64.exe".into();
    assert!(games.upsert_profile(game).is_err());
    tmp.write(
        "rules/gamer/game_rules.toml",
        "peripheral = ['NewAudio.exe']",
    );
    assert!(games.upsert_profile(profile("newaudio")).is_err());
    tmp.write("rules/gamer/game_rules.toml", "invalid[");
    assert!(games.upsert_profile(profile("VGC.exe")).is_err());
    assert!(games.lock().config.library.is_empty());
}

#[test]
fn rediscovery_after_exe_rename_keeps_both_profiles() {
    let mut config = Config::default();
    let rules = Rules::builtin();
    config.upsert(profile("old.exe"), &rules).unwrap();
    let mut renamed = config.library[0].clone();
    renamed.exe_name = "new.exe".into();
    renamed.exe_path = r"C:\Games\new.exe".into();
    config.upsert(renamed.clone(), &rules).unwrap();
    config.upsert(profile("old.exe"), &rules).unwrap();
    assert_eq!(config.library.len(), 2);
    assert_eq!(config.library[0], renamed);
    assert_ne!(config.library[0].id, config.library[1].id);
}

#[test]
fn library_roundtrip_and_failed_write_preserves_memory() {
    let tmp = Temp::new();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    let ledger = LedgerStore::open(&tmp.0).unwrap();
    let tuner = TunerEngine::new_default().unwrap();
    games
        .set_guard(true, GameGuardMode::Competitive, 13, &tuner, &ledger)
        .unwrap();
    games.upsert_profile(profile("Test.exe")).unwrap();
    let id = games.lock().config.library[0].id.clone();
    let mut p = profile("TEST.EXE");
    p.name = "更新".into();
    p.suppress_background = true;
    games.upsert_profile(p.clone()).unwrap();
    games.add_whitelist("Sound.exe").unwrap();
    games.add_whitelist("SOUND").unwrap();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    p.id = id.clone();
    let config = games.lock().config.clone();
    assert_eq!(config.library, [p]);
    assert_eq!(config.user_whitelist, ["Sound.exe"]);
    assert!(config.guard_enabled);
    assert_eq!(config.mode, GameGuardMode::Competitive);
    assert_eq!(config.exit_grace_secs, 13);
    games.remove_whitelist("sound").unwrap();
    games.remove_profile(&id).unwrap();
    assert!(games.remove_profile(&id).is_err());
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    assert!(games.lock().config.user_whitelist.is_empty());
    assert!(games.lock().config.library.is_empty());
    let path = tmp.0.join("game_library.json");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(games.upsert_profile(profile("other.exe")).is_err());
    assert!(games.lock().config.library.is_empty());
    assert!(!fs::read_dir(&tmp.0)
        .unwrap()
        .flatten()
        .any(|e| e.path().extension().is_some_and(|ext| ext == "tmp")));
}

#[test]
fn steam_epic_wegame_scan_merges_without_overwriting_settings() {
    let tmp = Temp::new();
    let root = &tmp.0;
    let games = GameOrchestrator::open(root).unwrap();
    let rules = Rules::load(root, &[]);
    let library = root.join("另一个库");
    tmp.write(
        "steamapps/libraryfolders.vdf",
        format!(
            r#""libraryfolders" {{ "1" {{ "path" {:?} "apps" {{ "42" "12345" }} }} }}"#,
            library
        ),
    );
    tmp.write(
        "另一个库/steamapps/appmanifest_42.acf",
        r#""AppState" { "appid" "42" "name" "游戏 A" "installdir" "Demo" }"#,
    );
    for name in [
        "UnityCrashHandler64.exe",
        "unins000.exe",
        "EasyAntiCheat_EOS.exe",
        "CrashHandler.exe",
        "vcredist64.exe",
        "BattlEye.exe",
        "UEPrereqSetup.exe",
    ] {
        tmp.write(
            &format!("另一个库/steamapps/common/Demo/{name}"),
            "larger than actual game",
        );
    }
    tmp.write(
        "另一个库/steamapps/common/Demo/Game/Binaries/Win64/Real.exe",
        "",
    );
    tmp.write("epic/bad.item", "{");
    tmp.write("epic/game.item",serde_json::json!({"DisplayName":"游戏 B","InstallLocation":root.join("EpicGames"),"LaunchExecutable":"bin/start.exe"}).to_string());
    tmp.write("EpicGames/bin/start.exe", "");
    tmp.write("EpicGames/bin/other.exe", "larger");
    tmp.write("WeGameApps/重复/REAL.EXE", "");
    tmp.write("WeGameApps/游戏 C/WG.exe", "");
    let scan = || {
        let mut s = scanner::Scan::default();
        s.steam(root, &rules);
        s.epic(&root.join("epic"), &rules);
        s.wegame(&root.join("WeGameApps"), &rules);
        s
    };
    let first = scan();
    assert_eq!(first.games["real"].name, "游戏 A");
    assert_eq!(first.games["start"].name, "游戏 B");
    assert_eq!(first.games["wg"].source, "WeGame");
    let report = games.merge(first).unwrap();
    assert_eq!(report.scanned_sources.len(), 3);
    assert_eq!(
        (
            report.discovered_count,
            report.added_count,
            report.total_library_count
        ),
        (3, 3, 3)
    );
    let mut custom = games.lock().config.library[0].clone();
    custom.enabled = false;
    custom.custom_core_mask = Some(5);
    games.upsert_profile(custom.clone()).unwrap();
    let report = games.merge(scan()).unwrap();
    assert_eq!(
        (
            report.discovered_count,
            report.added_count,
            report.total_library_count
        ),
        (3, 0, 3)
    );
    assert_eq!(games.lock().config.library[0], custom);
}

#[test]
fn local_scan_and_snapshot_read_only() {
    let tmp = Temp::new();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    let report = games.scan_library().unwrap();
    let view = games.snapshot();
    println!(
        "local scan {report:?}, rules {}/{}",
        view.anticheat_rules.len(),
        view.peripheral_rules.len()
    );
    assert!(!view.guard_enabled && view.active_session.is_none());
    assert_eq!(report.total_library_count, view.library.len());
    for game in &view.library {
        assert!(!matches!(
            key(&game.exe_name).as_str(),
            "dotnetfx35" | "microsoftedgewebview2setup"
        ));
        println!("{} {} / {}", game.source, game.name, game.exe_name);
        assert!(!scanner::non_game(&game.exe_name));
        if game.source == "WeGame" {
            assert!(!matches!(
                game.name.to_lowercase().as_str(),
                "common_apps" | "rail_apps"
            ));
        }
    }
    assert!(view
        .anticheat_rules
        .iter()
        .any(|e| e.pattern == "SGuard64.exe"));
    assert!(view.peripheral_rules.iter().any(|e| e.group == "platform"));
    assert!(view
        .peripheral_rules
        .iter()
        .any(|e| e.group == "assistant" && e.pattern == "Cindy.exe"));
    let builtin = Rules::builtin();
    for protected in [
        "Cindy.exe",
        "agy.exe",
        "Antigravity.exe",
        "orca.exe",
        "codex.exe",
        "claude.exe",
    ] {
        assert!(builtin.protects(protected), "must protect {protected}");
    }
}

#[test]
fn wegame_skips_runtime_roots_and_migrates_legacy_library() {
    let tmp = Temp::new();
    for name in [
        "dotnetfx35.exe",
        "MicrosoftEdgeWebview2Setup.exe",
        "prefixVC_redist.X64.exe",
        "DXSETUP.exe",
        "MyLauncher_Helper.exe",
        "FOOupdater.exe",
        "EmbeddedBrowser.exe",
        "MyCrashHandler.exe",
        "Win64-CEFProcess.exe",
    ] {
        assert!(scanner::non_game(name));
        tmp.write(&format!("rail_apps/第一款(123)/{name}"), "large");
    }
    tmp.write("common_apps/dependency_shared(999998)/Other.exe", "");
    tmp.write("rail_apps/dependency_shared(999998)/Other.exe", "");
    tmp.write("rail_apps/第一款(123)/bin/Real.exe", "");
    tmp.write("rail_apps/第二款/Game/Main.exe", "");
    tmp.write("rail_apps/第二款/TFT/bin/Secondary-Shipping.exe", "large");
    let mut scan = scanner::Scan::default();
    scan.wegame(&tmp.0, &Rules::builtin());
    assert_eq!(scan.games.len(), 2);
    assert_eq!(scan.games["real"].name, "第一款(123)");
    assert_eq!(scan.games["main"].name, "第二款");
    let mut old = scan.games["real"].clone();
    old.name = "rail_apps".into();
    old.enabled = false;
    Config {
        library: vec![
            profile("dotnetfx35.exe"),
            profile("MicrosoftEdgeWebview2Setup.exe"),
            old,
        ],
        ..Default::default()
    }
    .save(&tmp.0)
    .unwrap();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    let disk: Config =
        serde_json::from_slice(&fs::read(tmp.0.join("game_library.json")).unwrap()).unwrap();
    assert_eq!(disk.library.len(), 1);
    assert_eq!(disk.library[0].name, "第一款(123)");
    assert!(!disk.library[0].enabled);
    games.lock().config.library.push(profile("DOTNETFX35.exe"));
    let report = games.merge(scan).unwrap();
    assert_eq!((report.added_count, report.total_library_count), (1, 2));
}

#[test]
fn invalid_custom_masks_and_gpu_targets_are_rejected_before_writing() {
    let tmp = Temp::new();
    let games = GameOrchestrator::open(&tmp.0).unwrap();
    let ledger = LedgerStore::open(&tmp.0).unwrap();
    let mut game = profile("Ghost.exe");
    game.cpu_policy = jarvis_protocol::CpuAffinityPolicy::CustomMask;
    let topology = jarvis_hw_sched::probe_cpu_topology();
    let all = jarvis_hw_sched::compute_affinity_mask(&topology, Default::default(), None).unwrap();
    for mask in [None, Some(0), Some(!all)] {
        game.custom_core_mask = mask;
        assert!(games.upsert_profile(game.clone()).is_err());
    }
    game.custom_core_mask = Some(all);
    for path in [
        String::new(),
        "Ghost.exe".into(),
        tmp.0.join("Ghost.exe").to_string_lossy().into_owned(),
    ] {
        game.exe_path = path;
        if !Path::new(&game.exe_path).is_absolute() {
            assert!(games.upsert_profile(game.clone()).is_err());
            continue;
        }
        games.upsert_profile(game.clone()).unwrap();
        assert!(games
            .apply_gpu_policy("exe:ghost", &ledger)
            .unwrap_err()
            .to_string()
            .contains("绝对路径"));
        assert!(ledger.snapshot().entries.is_empty());
    }
}

#[test]
fn legacy_paths_remain_editable_but_cannot_match_processes() {
    let tmp = Temp::new();
    let rules = Rules::load(&tmp.0, &[]);
    let mut game = profile("notepad.exe");
    for path in [
        "",
        "notepad.exe",
        r"C:notepad.exe",
        r"\notepad.exe",
        r"\\host\games\notepad.exe",
        r"C:\Games\..\notepad.exe",
        r"C:\Windows\System32\notepad.exe",
        "C:/WiNdOwS/system32/notepad.exe",
        "C:/Games/\0/notepad.exe",
        r"C:\Games\other.exe",
    ] {
        game.exe_path = path.into();
        assert!(store::validate(&game, &rules).is_err(), "{path}");
        assert!(
            !process::test_pin(&game.exe_name)
                .matches_path(path)
                .unwrap(),
            "{path}"
        );
    }
    game.exe_path.clear();
    tmp.write(
        "game_library.json",
        serde_json::to_vec(&serde_json::json!({"library":[game]})).unwrap(),
    );
    let config = store::Config::read(&tmp.0).unwrap();
    assert_eq!(config.library, [game.clone()]);
    let mut legacy = serde_json::json!({"library":[game]});
    legacy["library"][0]
        .as_object_mut()
        .unwrap()
        .remove("exe_path");
    tmp.write("game_library.json", serde_json::to_vec(&legacy).unwrap());
    assert_eq!(store::Config::read(&tmp.0).unwrap().library, [game]);
    assert!(store::validate(&profile("TestGame.exe"), &rules).is_ok());
}
