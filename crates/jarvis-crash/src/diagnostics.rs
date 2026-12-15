use super::*;
use std::{fs, path::PathBuf};
pub(super) fn collect(
    custom: Option<&str>,
    now: u64,
    age: u64,
    rows: &mut Vec<CrashIncident>,
    sources: &mut Vec<CrashSourceStatus>,
) -> (String, usize) {
    let mut dirs = vec![PathBuf::from("/Library/Logs/DiagnosticReports")];
    if let Some(h) = std::env::home_dir() {
        dirs.push(h.join("Library/Logs/DiagnosticReports"))
    }
    if custom.is_some() {
        sources.push(source("custom_dump", "unsupported", "仅支持系统诊断目录"))
    }
    for (i, dir) in dirs.iter().enumerate() {
        let channel = if i == 0 {
            "system_reports"
        } else {
            "user_reports"
        };
        let Ok(entries) = fs::read_dir(dir) else {
            sources.push(source(channel, "unavailable", "诊断目录不可用"));
            continue;
        };
        let before = rows.len();
        for e in entries.flatten() {
            let path = e.path();
            let Some(ext @ ("ips" | "panic" | "crash")) = path.extension().and_then(|s| s.to_str())
            else {
                continue;
            };
            let Ok(m) = path.symlink_metadata() else {
                continue;
            };
            if !m.is_file() {
                continue;
            }
            let Some(ms) = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
            else {
                continue;
            };
            if ms > now || now - ms > age {
                continue;
            }
            // Names and contents can contain usernames, UUIDs, paths and fragments of user data.
            let mut r = incident(
                ext,
                ms,
                channel,
                "macOS",
                None,
                format!("macOS .{ext} 诊断报告 · {} 字节", m.len()),
            );
            r.id.push_str(&format!("-{}", rows.len()));
            r.time_range_label = "报告文件修改时间".into();
            if ext == "panic" {
                r.severity = "critical".into()
            }
            rows.push(r);
        }
        sources.push(source(
            channel,
            "ok",
            format!("{} 份报告", rows.len() - before),
        ))
    }
    ("DiagnosticReports".into(), rows.len())
}
