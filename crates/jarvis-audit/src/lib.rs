//! Six-domain Windows system checkup and reversible one-click repair engine.
//! Owned by Worker `p2-audit`. Keep public API signatures stable.

use jarvis_ledger::LedgerStore;
use jarvis_protocol::{AuditFixResult, AuditReport, LedgerEntry};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AuditError {
    #[error("unknown audit repair action: {0}")]
    UnknownAction(String),
    #[error("administrator privileges required: {0}")]
    RequiresAdmin(String),
    #[error("system operation failed: {0}")]
    System(String),
    #[error("ledger error: {0}")]
    Ledger(#[from] jarvis_ledger::LedgerError),
}

pub struct AuditEngine;

#[cfg(windows)]
mod checks;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod repair;
#[cfg(windows)]
mod system;

use jarvis_protocol::{AuditFinding, AuditSeverity};
#[cfg(windows)]
use rayon::prelude::*;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn report(findings: Vec<AuditFinding>, start: SystemTime, duration_ms: u64) -> AuditReport {
    let time = start.duration_since(UNIX_EPOCH).unwrap_or_default();
    let count = |level| findings.iter().filter(|f| f.severity == level).count();
    let warn_count = count(AuditSeverity::Warn);
    let critical_count = count(AuditSeverity::Critical);
    let deduction = critical_count
        .saturating_mul(15)
        .saturating_add(warn_count.saturating_mul(5));
    AuditReport {
        report_id: format!("audit-{}", time.as_nanos()),
        timestamp_ms: time.as_millis() as u64,
        duration_ms,
        health_score: 100usize.saturating_sub(deduction) as u8,
        ok_count: count(AuditSeverity::Ok),
        info_count: count(AuditSeverity::Info),
        warn_count,
        critical_count,
        findings,
    }
}

#[cfg(windows)]
impl AuditEngine {
    pub fn run_full_audit() -> AuditReport {
        let start = SystemTime::now();
        let timer = Instant::now();
        let checks: [fn() -> Vec<AuditFinding>; 6] = [
            checks::platform,
            checks::memory,
            checks::display,
            checks::storage,
            checks::network,
            checks::startup,
        ];
        let findings = checks
            .into_par_iter()
            .flat_map_iter(|check| check())
            .collect();
        report(findings, start, timer.elapsed().as_millis() as u64)
    }

    pub fn apply_fix(action_id: &str, ledger: &LedgerStore) -> Result<AuditFixResult, AuditError> {
        repair::apply(action_id, ledger)
    }

    pub fn rollback_entry(entry: &LedgerEntry) -> Result<String, AuditError> {
        repair::rollback(entry)
    }
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    use jarvis_protocol::AuditDomain::*;

    #[test]
    fn unknown_action_is_rejected() {
        let dir = std::env::temp_dir().join(format!(
            "jarvis-audit-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ledger = LedgerStore::open(&dir).unwrap();
        assert!(matches!(
            AuditEngine::apply_fix("unknown", &ledger),
            Err(AuditError::UnknownAction(_))
        ));
        ledger.mark_clean_shutdown().unwrap();
        drop(ledger);
        if dir.exists() {
            std::fs::remove_dir_all(dir).unwrap()
        }
    }

    #[test]
    fn real_read_only_audit() {
        let r = AuditEngine::run_full_audit();
        println!(
            "{} ms, score {}, OK {} Info {} Warn {} Critical {}",
            r.duration_ms, r.health_score, r.ok_count, r.info_count, r.warn_count, r.critical_count
        );
        assert!(r.findings.len() >= 12 && r.health_score <= 100);
        for id in [
            "os",
            "cpu",
            "power",
            "game_mode",
            "ram",
            "commit",
            "gpu",
            "hags",
            "mpo",
            "game_dvr",
            "last_access",
            "throttle",
            "interfaces",
            "loopback",
            "dns",
            "run",
            "fth",
            "uptime",
            "top",
        ] {
            assert_eq!(r.findings.iter().filter(|f| f.id == id).count(), 1, "{id}");
        }
        assert_eq!(
            r.findings.len(),
            r.ok_count + r.info_count + r.warn_count + r.critical_count
        );
        for d in [
            PlatformCpu,
            Memory,
            DisplayGpu,
            Storage,
            Network,
            StartupHealth,
        ] {
            assert!(r.findings.iter().any(|f| f.domain == d));
        }
        for f in &r.findings {
            assert!(
                [
                    &f.title,
                    &f.summary,
                    &f.evidence,
                    &f.current_value,
                    &f.recommended_value
                ]
                .iter()
                .all(|s| !s.is_empty()),
                "{}",
                f.id
            );
            assert_eq!(f.fixable, f.fix_action_id.is_some());
            if matches!(f.severity, AuditSeverity::Critical | AuditSeverity::Warn) {
                println!("{} · {}", f.title, f.current_value);
            }
            if f.requires_admin {
                assert!(matches!(
                    f.fix_action_id.as_deref(),
                    Some("fix_network_throttling" | "fix_fth_disable" | "fix_delivery_opt_local")
                ));
            }
        }
        for (id, domain) in [
            ("vbs_hvci", PlatformCpu),
            ("timer_res", PlatformCpu),
            ("mem_compression", Memory),
            ("refresh_rate", DisplayGpu),
            ("delivery_opt", Network),
            ("input_accessibility", StartupHealth),
        ] {
            let mut items = r.findings.iter().filter(|f| f.id == id);
            let f = items.next().unwrap();
            assert!(items.next().is_none());
            assert_eq!(f.domain, domain);
            if !matches!(id, "delivery_opt" | "input_accessibility") {
                assert!(!f.fixable);
            }
            assert!(!f.requires_reboot);
            println!(
                "{id} · {} · {:?} · {}",
                f.current_value, f.severity, f.evidence
            );
        }
        for id in [
            "cpu",
            "ram",
            "disk_",
            "gpu",
            "power",
            "run",
            "interfaces",
            "loopback",
            "commit",
        ] {
            let f = r.findings.iter().find(|f| f.id.starts_with(id)).unwrap();
            println!(
                "{id} · {} · {:?} · {}",
                f.current_value, f.severity, f.evidence
            );
            assert_ne!(f.current_value, "未知", "{}", f.evidence);
        }
    }
}

#[cfg(not(windows))]
mod unix;
