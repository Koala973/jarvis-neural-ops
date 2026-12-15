//! Read-only Windows crash forensics. Evidence stays local except for a typed AI allowlist.
#[cfg(windows)]
mod dumps;
#[cfg(windows)]
mod events;
#[cfg(windows)]
mod rules;
#[cfg(test)]
#[cfg(windows)]
mod tests;

use jarvis_protocol::{
    CrashAnalysisReport, CrashIncident, CrashLedgerLink, CrashSourceStatus, LedgerSnapshot,
    LedgerStatus,
};
use serde_json::json;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CrashError {
    #[error("crash analysis io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid crash analysis input: {0}")]
    Invalid(String),
}

const DAY: u64 = 86_400_000;

fn source(name: &str, status: &str, detail: impl Into<String>) -> CrashSourceStatus {
    CrashSourceStatus {
        source: name.into(),
        status: status.into(),
        detail: detail.into(),
    }
}

fn incident(
    kind: &str,
    ms: u64,
    channel: &str,
    provider: &str,
    id: Option<u32>,
    summary: impl Into<String>,
) -> CrashIncident {
    CrashIncident {
        id: format!("{channel}-{ms}-{}", id.unwrap_or_default()),
        kind: kind.into(),
        occurred_at_ms: ms,
        time_range_label: if channel == "System" && matches!(id, Some(41 | 1001 | 6008)) {
            "重启后写入日志，实际故障可能更早".into()
        } else if id.is_none() {
            "转储头记录时间".into()
        } else {
            "事件记录时间".into()
        },
        severity: if kind == "bsod" || id == Some(18) {
            "critical"
        } else {
            "warning"
        }
        .into(),
        code_hex: None,
        code_name: None,
        params_hex: vec![],
        source_channel: channel.into(),
        provider: provider.into(),
        event_id: id,
        dump_path: None,
        build_version: None,
        summary: summary.into(),
        modules: vec![],
        hypotheses: vec![],
        ledger_links: vec![],
    }
}

fn correlate(i: &mut CrashIncident, ledger: &LedgerSnapshot) {
    let mut recent = ledger
        .entries
        .iter()
        .filter_map(|e| {
            let age = i.occurred_at_ms.checked_sub(e.timestamp_ms)?;
            (age <= 7 * DAY && matches!(e.status, LedgerStatus::Applied | LedgerStatus::RolledBack))
                .then_some((age, e))
        })
        .collect::<Vec<_>>();
    recent.sort_by_key(|x| x.0);
    i.ledger_links = recent
        .into_iter()
        .take(32)
        .map(|(age, e)| CrashLedgerLink {
            entry_id: e.id.clone(),
            title: e.title.chars().take(160).collect(),
            category: e.category,
            window_label: if age <= 900_000 {
                "15 分钟内"
            } else if age <= DAY {
                "24 小时内"
            } else {
                "7 天内"
            }
            .into(),
            still_active: e.status == LedgerStatus::Applied,
            reversible: e.reversible,
            note: "时间相邻，非自动定责。仅按记录时间关联，当前状态无法证明故障时是否生效。".into(),
        })
        .collect()
}

pub struct CrashEngine;

impl CrashEngine {
    pub fn analyze(
        lookback_days: u32,
        custom_dump_path: Option<&str>,
        ledger: &LedgerSnapshot,
        is_elevated: bool,
    ) -> CrashAnalysisReport {
        let started = Instant::now();
        let lookback_days = lookback_days.clamp(1, 90);
        let generated_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut incidents = vec![];
        #[cfg(windows)]
        let mut sources = events::collect(lookback_days, &mut incidents);
        #[cfg(not(windows))]
        let mut sources = vec![];
        let (minidump_dir, minidump_files_found) = dumps::collect(
            custom_dump_path,
            generated_at_ms,
            u64::from(lookback_days) * DAY,
            &mut incidents,
            &mut sources,
        );
        incidents.sort_by_key(|i| std::cmp::Reverse(i.occurred_at_ms));
        #[cfg(windows)]
        rules::diagnose(&mut incidents);
        for i in &mut incidents {
            correlate(i, ledger);
        }
        #[cfg(windows)]
        let bsods = incidents.iter().filter(|i| i.kind == "bsod").count();
        #[cfg(not(windows))]
        let mut summary_headline = format!(
            "近 {lookback_days} 天共 {} 份 macOS 诊断报告",
            incidents.len()
        );
        #[cfg(windows)]
        let mut summary_headline = format!(
            "近 {lookback_days} 天{}共 {} 条故障记录，其中蓝屏记录 {bsods} 条",
            if sources.iter().any(|s| s.source == "custom_dump") {
                "及手动导入"
            } else {
                ""
            },
            incidents.len()
        );
        if sources
            .iter()
            .any(|s| !matches!(s.status.as_str(), "ok" | "no_match"))
        {
            summary_headline.push_str("，部分来源不可用");
        }
        CrashAnalysisReport {
            generated_at_ms,
            duration_ms: started.elapsed().as_millis() as u64,
            lookback_days,
            is_elevated,
            minidump_dir,
            minidump_files_found,
            sources,
            incidents,
            summary_headline,
        }
    }

    pub fn summarize_for_ai(report: &CrashAnalysisReport) -> String {
        // Do not forward human-readable strings from files, events, rules or ledger entries.
        let sources = report
            .sources
            .iter()
            .filter(|s| {
                matches!(
                    s.source.as_str(),
                    "system_event_log" | "application_event_log" | "minidump_dir" | "custom_dump"
                ) && matches!(
                    s.status.as_str(),
                    "ok" | "no_match" | "absent" | "denied" | "unsupported" | "error"
                )
            })
            .take(4)
            .map(|s| json!({"source":s.source,"status":s.status}))
            .collect::<Vec<_>>();
        // Keep recent stop codes visible even when application errors are frequent.
        let mut candidates: Vec<_> = report.incidents.iter().collect();
        candidates.sort_by_key(|i| i.kind != "bsod");
        let incidents: Vec<_> = candidates.into_iter().take(8).map(ai_incident).collect();
        json!({
            "lookback_days": report.lookback_days,
            "is_elevated": report.is_elevated,
            "minidump_files_found": report.minidump_files_found,
            "incident_count": report.incidents.len(),
            "sources": sources,
            "incidents": incidents
        })
        .to_string()
    }
}

fn ai_incident(i: &CrashIncident) -> serde_json::Value {
    let kind = match i.kind.as_str() {
        k @ ("bsod"
        | "app_crash"
        | "unexpected_shutdown"
        | "whea"
        | "display"
        | "storage"
        | "minidump") => k,
        #[cfg(not(windows))]
        k @ ("panic" | "ips" | "crash") => k,
        _ => "other",
    };
    let code = i
        .code_hex
        .as_deref()
        .and_then(|s| u32::from_str_radix(s.strip_prefix("0x")?, 16).ok())
        .map(|n| format!("0x{n:08X}"));
    #[cfg(not(windows))]
    let stop: Option<&str> = None;
    #[cfg(windows)]
    let stop = code
        .as_deref()
        .filter(|_| kind == "bsod")
        .and_then(rules::builtin_name);
    let links:Vec<_>=i.ledger_links.iter().take(4).map(|l|{
        let window=match l.window_label.as_str() {
            "15 分钟内"=>"15m","24 小时内"=>"24h","7 天内"=>"7d",_=>"unknown"
        };
        json!({"category":l.category,"still_active":l.still_active,"reversible":l.reversible,"window":window})
    }).collect();
    json!({
        "kind":kind,
        "at_ms":i.occurred_at_ms,
        "event_id":i.event_id,
        "code_hex":code,
        "stop":stop,
        "reboot_log":i.source_channel=="System" && matches!(i.event_id,Some(41|1001|6008)),
        "module_candidate":i.modules.iter().any(|m|m.likely_culprit),
        "nearby_changes_only":links
    })
}

#[cfg(not(windows))]
#[path = "diagnostics.rs"]
mod dumps;
