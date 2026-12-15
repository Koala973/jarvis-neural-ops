use super::*;
use jarvis_protocol::{LedgerCategory, LedgerEntry};
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

fn ledger() -> LedgerSnapshot {
    LedgerSnapshot {
        session_id: String::new(),
        entries: vec![],
        checkpoints: vec![],
        last_crash_recovery: None,
    }
}
#[test]
fn local_read_only() {
    let r = CrashEngine::analyze(30, None, &ledger(), false);
    println!(
        "{} | {} ms | {:?}",
        r.summary_headline, r.duration_ms, r.sources
    );
    for i in &r.incidents {
        println!(
            "{} {:?} {:?} {}",
            i.kind,
            i.event_id,
            i.code_hex,
            i.ledger_links.len()
        );
    }
    assert_eq!(r.sources.len(), 3);
    assert!(r.sources.iter().take(2).all(|s| matches!(
        s.status.as_str(),
        "ok" | "denied" | "no_match" | "absent" | "unsupported"
    )));
    assert!(r
        .incidents
        .windows(2)
        .all(|w| w[0].occurred_at_ms >= w[1].occurred_at_ms));
    assert!(r.incidents.iter().all(|i| !i.hypotheses.is_empty()));
}
struct Fixture(PathBuf);
impl Fixture {
    fn new(b: &[u8]) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let raw_tmp = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let tmp_str = raw_tmp.to_string_lossy();
        let clean_tmp = PathBuf::from(tmp_str.strip_prefix(r"\\?\").unwrap_or(&tmp_str));
        let p = clean_tmp.join(format!(
            "jarvis-crash-{}-{}.dmp",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        let mut f = File::create_new(&p).unwrap();
        let value = Self(p);
        f.write_all(b).unwrap();
        value
    }
    fn parse(&self) -> Result<CrashIncident, CrashError> {
        dumps::parse(&File::open(&self.0).unwrap(), NOW)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap()
    }
}
const NOW: u64 = 1735689600000;
fn put(b: &mut [u8], pos: usize, n: u32) {
    b[pos..pos + 4].copy_from_slice(&n.to_le_bytes())
}
fn big(b: &mut [u8], pos: usize, n: u64) {
    b[pos..pos + 8].copy_from_slice(&n.to_le_bytes())
}
fn kernel() -> Vec<u8> {
    let mut b = vec![0; 8192];
    b[..8].copy_from_slice(b"PAGEDU64");
    for (p, v) in [(12, 26100), (0x30, 0x8664), (0x38, 0x116), (0xf98, 4)] {
        put(&mut b, p, v)
    }
    big(&mut b, 0xfa8, (NOW + 11_644_473_600_000) * 10000);
    big(&mut b, 0x48, u64::MAX);
    b
}
fn mdmp() -> Vec<u8> {
    let mut b = vec![0; 600];
    b[..4].copy_from_slice(b"MDMP");
    for (p, v) in [
        (4, 0xa793),
        (8, 3),
        (12, 32),
        (20, 1735689600),
        (32, 4),
        (36, 112),
        (40, 80),
        (44, 7),
        (48, 56),
        (52, 192),
        (56, 6),
        (60, 168),
        (64, 248),
        (80, 1),
        (84, 0x1000),
        (92, 0x200),
        (104, 420),
        (108, 0xfeef04bd),
        (116, 0x10002),
        (120, 0x30004),
        (204, 22631),
        (256, 0xc0000005),
        (272, 0x11ff),
        (280, 2),
        (296, 0xbad),
    ] {
        put(&mut b, p, v)
    }
    let name = r"C:\Users\private_user\BEDaisy.sys"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    put(&mut b, 420, name.len() as u32);
    b[424..424 + name.len()].copy_from_slice(&name);
    b
}
#[test]
fn kernel_header() {
    let mut b = kernel();
    let i = Fixture::new(&b).parse().unwrap();
    assert_eq!(i.occurred_at_ms, NOW);
    assert_eq!(i.code_hex.as_deref(), Some("0x00000116"));
    assert_eq!(i.build_version.as_deref(), Some("26100"));
    assert_eq!(i.params_hex.len(), 4);
    assert_eq!(i.params_hex[1], "0xFFFFFFFFFFFFFFFF");
    big(&mut b, 0xfa8, u64::MAX);
    assert_eq!(Fixture::new(&b).parse().unwrap().occurred_at_ms, 0);
}
#[test]
fn invalid_kernel_headers() {
    let b = kernel();
    for n in [0, 7, 31, 32, 4096, 8191] {
        assert!(Fixture::new(&b[..n]).parse().is_err())
    }
    for (p, v) in [(0, 0), (12, 0), (0x30, 0x14c), (0xf98, 0xff), (0x38, 0)] {
        let mut damaged = b.clone();
        put(&mut damaged, p, v);
        assert!(Fixture::new(&damaged).parse().is_err());
    }
}
#[test]
fn mdmp_user_exception_and_modules() {
    let mut i = Fixture::new(&mdmp()).parse().unwrap();
    rules::diagnose(std::slice::from_mut(&mut i));
    assert_eq!(i.kind, "app_crash");
    assert_eq!(i.code_hex.as_deref(), Some("0xC0000005"));
    assert_eq!(i.occurred_at_ms, NOW);
    assert_eq!(i.build_version.as_deref(), Some("22631"));
    assert_eq!(i.params_hex[1], "0x0000000000000BAD");
    assert!(i.summary.contains("11FF"));
    let m = &i.modules[0];
    assert!(m.likely_culprit);
    assert_eq!(m.name, "BEDaisy.sys");
    assert_eq!(m.version.as_deref(), Some("1.2.3.4"));
    assert!(i.hypotheses[1].counterevidence[0].contains("不能定责"));
    let mut b = mdmp();
    put(&mut b, 272, 0x1200);
    assert!(!Fixture::new(&b).parse().unwrap().modules[0].likely_culprit);
}
#[test]
fn invalid_mdmp_ranges() {
    for (p, v) in [
        (4, 1),
        (8, 129),
        (12, u32::MAX),
        (36, 111),
        (40, u32::MAX),
        (60, 166),
        (80, u32::MAX),
        (104, u32::MAX),
        (280, 16),
        (420, 4098),
        (420, 5),
    ] {
        let mut b = mdmp();
        put(&mut b, p, v);
        assert!(Fixture::new(&b).parse().is_err(), "offset {p}");
    }
    let mut b = mdmp();
    big(&mut b, 84, u64::MAX);
    assert!(Fixture::new(&b).parse().is_err());
}
#[test]
fn import_and_bounds() {
    let f = Fixture::new(&kernel());
    let r = CrashEngine::analyze(0, f.0.to_str(), &ledger(), false);
    assert_eq!(r.lookback_days, 1);
    assert_eq!(r.sources.last().unwrap().status, "ok");
    assert!(r.incidents.iter().any(|i| i.source_channel == "custom_dump"
        && i.code_name.as_deref() == Some("VIDEO_TDR_FAILURE")));
}
#[test]
fn rejects_nonlocal_and_invalid_paths() {
    for p in [
        r"\\example\share\dump.dmp",
        r"\\.\C:\dump.dmp",
        r"C:\..\a.dmp",
        r"C:\a:stream.dmp",
        "app.exe",
        "relative.dmp",
    ] {
        let mut sources = vec![];
        dumps::collect(Some(p), NOW, DAY, &mut vec![], &mut sources);
        assert_eq!(sources.last().unwrap().status, "unsupported")
    }
}
fn event(channel: &str, id: u32, fields: &str) -> CrashIncident {
    let xml = format!(
        r#"<Event><System><Provider Name="test"/><EventID Qualifiers="0">{id}</EventID><TimeCreated SystemTime='2025-01-01T00:00:00.0000000Z'/></System><EventData>{fields}</EventData></Event>"#
    );
    events::parse(channel, &xml).unwrap()
}
#[test]
fn reboot_pair_and_conflicts() {
    let k = event(
        "System",
        41,
        "<Data Name='BugcheckCode'>278</Data><Data Name='BugcheckParameter1'>0x1</Data>",
    );
    assert_eq!(k.occurred_at_ms, NOW);
    let mut w = event(
        "System",
        1001,
        "<Data Name='param1'>0x00000116 (0x1, 0x2, 0x3, 0x4)</Data>",
    );
    w.occurred_at_ms += 1000;
    let pair = events::merge(vec![k.clone(), w.clone()]);
    assert_eq!(pair.len(), 1);
    assert_eq!(pair[0].params_hex.len(), 4);
    assert!(pair[0].time_range_label.contains("重启"));
    assert_eq!(
        events::merge(vec![k.clone(), k.clone(), w.clone()]).len(),
        2
    );
    w.occurred_at_ms += 300000;
    assert_eq!(events::merge(vec![k.clone(), w.clone()]).len(), 2);
    w.occurred_at_ms = NOW;
    w.params_hex[0] = "0x9".into();
    assert_eq!(events::merge(vec![k, w]).len(), 2);
    assert_eq!(
        event("System", 41, "<Data>0</Data>").kind,
        "unexpected_shutdown"
    );
}
#[test]
fn aggregate_app_events() {
    let a=event("Application",1000,"<Data Name='AppName'>a&amp;b.exe</Data><Data Name='ModuleName'>foo.dll</Data><Data Name='ExceptionCode'>c0000005</Data>");
    let b=event("Application",1001,"<Data Name='EventName'>APPCRASH</Data><Data Name='P1'>a&amp;b.exe</Data><Data Name='P4'>foo.dll</Data><Data Name='P7'>C0000005</Data>");
    let out = events::merge(vec![a, b]);
    assert_eq!(out.len(), 1);
    assert!(out[0].summary.contains("a&b.exe") && out[0].summary.contains("2 条"));
    assert_eq!(out[0].modules[0].name, "foo.dll");
}
#[test]
fn rule_coverage_and_evidence() {
    let rules = &rules::builtin().stop_codes;
    assert!(rules.len() >= 25);
    let mut seen = std::collections::HashSet::new();
    for r in rules {
        assert!(seen.insert(&r.code_hex));
        assert!(!r.name.is_empty())
    }
    let mut rows = [
        event("System", 41, "<Data>278</Data>"),
        event("System", 4101, ""),
    ];
    rules::diagnose(&mut rows);
    assert_eq!(rows[0].code_name.as_deref(), Some("VIDEO_TDR_FAILURE"));
    assert_eq!(rows[0].hypotheses[0].confidence, "medium");
    for n in [
        "vgk.sys",
        "BEDaisy.sys",
        "EasyAntiCheat_EOS.sys",
        "ACE-BASE.sys",
    ] {
        assert!(rules::anticheat(n))
    }
}
fn entry(age: u64, status: LedgerStatus) -> LedgerEntry {
    LedgerEntry {
        id: "private_user".into(),
        checkpoint_id: None,
        timestamp_ms: NOW - age,
        session_id: String::new(),
        category: LedgerCategory::Registry,
        title: "private_user".into(),
        target: String::new(),
        previous_value: None,
        applied_value: String::new(),
        reversible: true,
        auto_restore_on_crash: false,
        status,
        error: None,
    }
}
#[test]
fn windows_and_rollbacks() {
    let mut l = ledger();
    for age in [7 * DAY + 1, 7 * DAY, DAY, 900000] {
        l.entries.push(entry(age, LedgerStatus::Applied))
    }
    l.entries.push(entry(900001, LedgerStatus::RolledBack));
    l.entries.push(entry(1, LedgerStatus::Failed));
    l.entries[0].timestamp_ms = NOW + 1;
    l.entries.push(entry(7 * DAY + 1, LedgerStatus::Applied));
    let mut i = event("System", 18, "");
    correlate(&mut i, &l);
    assert_eq!(
        i.ledger_links
            .iter()
            .map(|l| l.window_label.as_str())
            .collect::<Vec<_>>(),
        ["15 分钟内", "24 小时内", "24 小时内", "7 天内"]
    );
    assert!(i.ledger_links[0].still_active && i.ledger_links[0].reversible);
    assert!(!i.ledger_links[1].still_active);
}
#[test]
fn ai_allowlist() {
    let mut i = event("System", 41, "<Data>278</Data>");
    let mut l = ledger();
    l.entries.push(entry(2, LedgerStatus::Applied));
    correlate(&mut i, &l);
    let secret = r"C:\Users\private_user\dump.dmp";
    i.dump_path = Some(secret.into());
    i.summary = secret.into();
    i.provider = secret.into();
    i.id = secret.into();
    rules::diagnose(std::slice::from_mut(&mut i));
    let r = CrashAnalysisReport {
        generated_at_ms: NOW,
        duration_ms: 0,
        lookback_days: 1,
        is_elevated: false,
        minidump_dir: secret.into(),
        minidump_files_found: 1,
        sources: vec![source("custom_dump", "ok", secret)],
        incidents: vec![i],
        summary_headline: secret.into(),
    };
    let s = CrashEngine::summarize_for_ai(&r);
    assert!(!s.contains("private_user") && !s.contains("dump_path") && !s.contains("Users"));
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["incidents"][0]["stop"], "VIDEO_TDR_FAILURE");
}

#[test]
fn all_system_categories_have_actionable_hints() {
    for (id, kind) in [
        (6008, "unexpected_shutdown"),
        (161, "storage"),
        (18, "whea"),
        (19, "whea"),
        (47, "whea"),
        (4101, "display"),
        (7, "storage"),
        (51, "storage"),
        (55, "storage"),
    ] {
        let mut i = event("System", id, "");
        rules::diagnose(std::slice::from_mut(&mut i));
        assert_eq!(i.kind, kind);
        let h = &i.hypotheses[0];
        assert!(
            !h.evidence.is_empty()
                && !h.counterevidence.is_empty()
                && !h.recommended_steps.is_empty()
        );
    }
}

#[test]
fn unknown_magic_and_out_of_range_lookback() {
    let f = Fixture::new(b"neither a minidump nor a kernel dump");
    let r = CrashEngine::analyze(91, f.0.to_str(), &ledger(), false);
    assert_eq!(r.lookback_days, 90);
    assert_eq!(r.sources.last().unwrap().status, "unsupported");
    assert!(!r
        .incidents
        .iter()
        .any(|i| i.source_channel == "custom_dump"));
}

#[test]
fn wer_non_crash_reports_are_excluded() {
    let xml="<Event><System><Provider Name='Windows Error Reporting'/><EventID>1001</EventID><TimeCreated SystemTime='2025-01-01T00:00:00Z'/></System><EventData><Data Name='EventName'>WindowsUpdateFailure3</Data><Data Name='P1'>update</Data></EventData></Event>";
    assert!(events::parse("Application", xml).is_none());
    assert!(events::parse("System", "<Event><System>").is_none());
}
