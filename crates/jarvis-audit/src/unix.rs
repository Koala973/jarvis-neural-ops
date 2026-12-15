use super::*;
use jarvis_protocol::AuditDomain::*;
use std::{
    net::{TcpListener, TcpStream, ToSocketAddrs},
    process::Command,
};
impl AuditEngine {
    pub fn run_full_audit() -> AuditReport {
        let start = SystemTime::now();
        let timer = Instant::now();
        let mut rows = vec![];
        let mut add = |domain, id: &str, title: &str, value: String, warn: bool| {
            let dns = id == "network";
            rows.push(AuditFinding {
                id: id.into(),
                domain,
                title: title.into(),
                severity: if warn {
                    AuditSeverity::Warn
                } else if value.is_empty() {
                    AuditSeverity::Info
                } else {
                    AuditSeverity::Ok
                },
                summary: if value.is_empty() {
                    "数据不可用".into()
                } else {
                    value.clone()
                },
                evidence: value.clone(),
                current_value: value,
                recommended_value: String::new(),
                fixable: dns,
                fix_action_id: dns.then(|| "fix_dns_flush".into()),
                requires_admin: false,
                requires_reboot: false,
            })
        };
        let mut sys = sysinfo::System::new();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        add(
            PlatformCpu,
            "platform",
            "系统和处理器",
            format!(
                "macOS {} · {} · {} 线程",
                sysinfo::System::os_version().unwrap_or_default(),
                sys.cpus().first().map(|c| c.brand()).unwrap_or_default(),
                sys.cpus().len()
            ),
            false,
        );
        let pct = 100.0 * sys.used_memory() as f64 / sys.total_memory().max(1) as f64;
        add(
            Memory,
            "memory",
            "内存使用率",
            format!("{pct:.1}% · 可用 {} MiB", sys.available_memory() / 1048576),
            pct > 90.,
        );
        let display = Command::new("/usr/sbin/system_profiler")
            .arg("SPDisplaysDataType")
            .env("LC_ALL", "C")
            .output()
            .map(|r| {
                String::from_utf8_lossy(&r.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|s| {
                        [
                            "Chipset Model:",
                            "Resolution:",
                            "Refresh Rate:",
                            "UI Looks like:",
                        ]
                        .iter()
                        .any(|k| s.starts_with(k))
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .unwrap_or_default();
        add(DisplayGpu, "display", "显卡与显示器", display, false);
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let disk = disks
            .iter()
            .find(|d| d.mount_point() == std::path::Path::new("/"))
            .or_else(|| disks.iter().max_by_key(|d| d.total_space()));
        add(
            Storage,
            "disk",
            "系统盘",
            disk.map(|d| {
                format!(
                    "{} · 可用 {} / {} GiB",
                    d.file_system().to_string_lossy(),
                    d.available_space() >> 30,
                    d.total_space() >> 30
                )
            })
            .unwrap_or_default(),
            disk.is_some_and(|d| d.available_space() < d.total_space() / 10),
        );
        let t = Instant::now();
        let ok = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| TcpStream::connect(l.local_addr()?))
            .is_ok();
        let us = t.elapsed().as_micros();
        let t = Instant::now();
        let dns = ("localhost", 80)
            .to_socket_addrs()
            .is_ok_and(|mut i| i.any(|a| a.ip().is_loopback()));
        add(
            Network,
            "network",
            "本机环回与名称解析",
            format!(
                "TCP {ok} · {us} μs，localhost {dns} · {} μs",
                t.elapsed().as_micros()
            ),
            !ok || !dns,
        );
        let items = std::env::home_dir()
            .and_then(|h| std::fs::read_dir(h.join("Library/LaunchAgents")).ok())
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().extension().is_some_and(|s| s == "plist"))
                    .count()
            })
            .unwrap_or_default();
        add(
            StartupHealth,
            "startup",
            "用户启动项",
            format!("{items} 个 LaunchAgent"),
            items > 30,
        );
        report(rows, start, timer.elapsed().as_millis() as u64)
    }
    pub fn apply_fix(id: &str, _: &LedgerStore) -> Result<AuditFixResult, AuditError> {
        if id != "fix_dns_flush" {
            return Err(AuditError::UnknownAction(id.into()));
        }
        if !Command::new("/usr/bin/dscacheutil")
            .arg("-flushcache")
            .status()
            .map_err(|e| AuditError::System(e.to_string()))?
            .success()
        {
            return Err(AuditError::System("刷新缓存失败".into()));
        }
        Ok(AuditFixResult {
            action_id: id.into(),
            applied: true,
            ledger_entry_id: None,
            requires_reboot: false,
            message: "已刷新系统目录服务缓存".into(),
        })
    }
    pub fn rollback_entry(e: &LedgerEntry) -> Result<String, AuditError> {
        Err(AuditError::UnknownAction(e.target.clone()))
    }
}
#[test]
fn six_domains() {
    assert_eq!(AuditEngine::run_full_audit().findings.len(), 6)
}
