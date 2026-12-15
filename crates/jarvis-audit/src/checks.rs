use crate::{
    registry::{
        self, Setting, Value, ACCESSIBILITY, CAPTURE, DELIVERY, DELIVERY_POLICY, DVR, FTH, THROTTLE,
    },
    repair::Action,
    system,
};
use jarvis_protocol::{
    AuditDomain::{self, *},
    AuditFinding,
    AuditSeverity::{self, Critical, Info, Ok as Healthy, Warn},
};
use std::{
    net::{TcpListener, TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use sysinfo::{CpuRefreshKind, Disks, System};

fn finding(
    (domain, id, title): (AuditDomain, &str, &str),
    severity: AuditSeverity,
    summary: &str,
    current: impl Into<String>,
    recommend: &str,
    evidence: impl Into<String>,
) -> AuditFinding {
    AuditFinding {
        id: id.into(),
        domain,
        title: title.into(),
        severity,
        summary: summary.into(),
        evidence: evidence.into(),
        current_value: current.into(),
        recommended_value: recommend.into(),
        fixable: false,
        fix_action_id: None,
        requires_admin: false,
        requires_reboot: false,
    }
}

fn offer(mut f: AuditFinding, action: Action) -> AuditFinding {
    f.fixable = true;
    f.fix_action_id = Some(action.id().into());
    f.requires_admin = action.admin();
    f.requires_reboot = action.reboot();
    f
}

fn unknown(domain: AuditDomain, id: &str, title: &str, error: impl ToString) -> AuditFinding {
    finding(
        (domain, id, title),
        Info,
        "未能确认当前状态",
        "未知",
        "检查权限或设备状态后重试",
        error.to_string(),
    )
}

fn text(path: &str, name: &str) -> String {
    registry::read(path, name)
        .map(|x| x.display())
        .unwrap_or_else(|e| e.to_string())
}

fn flag(
    domain: AuditDomain,
    id: &str,
    title: &str,
    setting: Setting,
    labels: &[(u32, &str)],
    recommend: &str,
) -> AuditFinding {
    match setting.read() {
        Ok(v) => {
            let status = match v {
                Value::Dword(x) => labels
                    .iter()
                    .find(|(n, _)| *n == x)
                    .map_or("其他配置", |(_, label)| *label),
                Value::MissingKey | Value::Absent => "系统默认",
                _ => "类型异常",
            };
            finding(
                (domain, id, title),
                Info,
                "此项反映注册表配置，实际效果取决于系统与驱动",
                status,
                recommend,
                format!("{}\\{} = {}", setting.0, setting.1, v.display()),
            )
        }
        Err(e) => unknown(domain, id, title, e),
    }
}

fn isolation() -> AuditFinding {
    const TITLE: &str = "虚拟化安全与内核隔离 (VBS/HVCI)";
    let guard = r"HKLM\SYSTEM\CurrentControlSet\Control\DeviceGuard";
    let integrity = format!(r"{guard}\Scenarios\HypervisorEnforcedCodeIntegrity");
    let (vbs, hvci) = match (
        registry::read(guard, "EnableVirtualizationBasedSecurity"),
        registry::read(&integrity, "Enabled"),
    ) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return unknown(PlatformCpu, "vbs_hvci", TITLE, e),
    };
    let state = |v: &Value| match v {
        Value::Dword(1) => "已启用（安全优先）",
        Value::Dword(0) => "已关闭",
        Value::MissingKey | Value::Absent => "未显式启用或系统默认",
        _ => "配置异常",
    };
    finding(
        (PlatformCpu, "vbs_hvci", TITLE),
        Info,
        "保护内核安全，部分游戏帧率可能降低约 3%–8%，实际影响取决于硬件与游戏",
        format!("VBS {} · HVCI {}", state(&vbs), state(&hvci)),
        "建议保留安全保护，注册表配置仅供参考",
        format!(
            "DeviceGuard\\EnableVirtualizationBasedSecurity = {} · \
             HypervisorEnforcedCodeIntegrity\\Enabled = {}",
            vbs.display(),
            hvci.display()
        ),
    )
}

fn timer() -> AuditFinding {
    const TITLE: &str = "系统计时器当前分辨率";
    match system::timer_resolution() {
        Ok((finest, current, coarsest)) => {
            let ms = |n: u32| f64::from(n) / 10_000.;
            finding(
                (PlatformCpu, "timer_res", TITLE),
                Info,
                "计时器分辨率会随应用请求动态变化",
                format!("当前 {:.2} ms", ms(current)),
                "由系统和应用按需调整",
                format!(
                    "最细 {:.2} ms · 最粗 {:.2} ms · 当前 {:.2} ms",
                    ms(finest),
                    ms(coarsest),
                    ms(current)
                ),
            )
        }
        Err(e) => unknown(PlatformCpu, "timer_res", TITLE, e),
    }
}

fn power_finding(guid: &str, name: &str) -> AuditFinding {
    let lower = name.to_ascii_lowercase();
    let severity = if ["卓越", "ultimate", "高性能", "high", "performance"]
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        Healthy
    } else if lower.contains("节能") || lower.contains("saver") {
        Warn
    } else {
        Info
    };
    let f = finding(
        (PlatformCpu, "power", "活动电源计划"),
        severity,
        "高性能计划可能增加耗电和发热",
        name,
        "接通电源且需要性能时可切换高性能",
        format!("powercfg /getactivescheme · {guid}"),
    );
    if severity != Healthy && matches!(guid, system::SAVER | system::BALANCED) {
        offer(f, Action::Power)
    } else {
        f
    }
}

pub fn platform() -> Vec<AuditFinding> {
    let path = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = text(path, "CurrentBuildNumber");
    let revision = registry::read(path, "UBR")
        .map(|v| match v {
            Value::Dword(n) => n.to_string(),
            _ => v.display(),
        })
        .unwrap_or_else(|e| e.to_string());
    let version = text(path, "DisplayVersion");
    let os = format!(
        "Windows {} {version} · Build {build}.{revision}",
        text(path, "EditionID")
    );
    let mut sys = System::new();
    sys.refresh_cpu_list(CpuRefreshKind::nothing());
    let cpu = match sys.cpus().first() {
        Some(c) if !c.brand().is_empty() => {
            let model = c.brand().trim();
            let physical = sys
                .physical_core_count()
                .map_or("未知".into(), |n| n.to_string());
            finding(
                (PlatformCpu, "cpu", "处理器与核心"),
                Healthy,
                "已识别处理器拓扑",
                model,
                "按实际核心数分配并行任务",
                format!("{model} · {physical} 物理核 / {} 逻辑核", sys.cpus().len()),
            )
        }
        _ => unknown(
            PlatformCpu,
            "cpu",
            "处理器与核心",
            "sysinfo 未返回处理器型号",
        ),
    };
    let power = match system::active_plan() {
        Ok((guid, name)) => power_finding(&guid, &name),
        Err(e) => unknown(PlatformCpu, "power", "活动电源计划", e),
    };
    vec![
        finding(
            (PlatformCpu, "os", "操作系统版本"),
            Info,
            "系统版本与内部版本号",
            &os,
            "保持系统更新",
            format!("{path} · {os}"),
        ),
        cpu,
        power,
        flag(
            PlatformCpu,
            "game_mode",
            "Windows 游戏模式",
            Setting(r"HKCU\Software\Microsoft\GameBar", "AutoGameModeEnabled"),
            &[(0, "关闭"), (1, "开启")],
            "游戏场景可开启",
        ),
        isolation(),
        timer(),
    ]
}

fn level(pct: f64, critical: f64, warn: f64) -> AuditSeverity {
    if pct < critical {
        Critical
    } else if pct < warn {
        Warn
    } else {
        Healthy
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1073741824.0
}

pub fn memory() -> Vec<AuditFinding> {
    let mut sys = System::new();
    sys.refresh_memory();
    let total = sys.total_memory();
    let ram = if total == 0 {
        unknown(Memory, "ram", "物理内存", "未取得物理内存容量")
    } else {
        let pct = 100.0 * sys.available_memory() as f64 / total as f64;
        let severity = level(pct, 15., 25.);
        let f = finding(
            (Memory, "ram", "物理内存"),
            severity,
            if severity == Healthy {
                "可用内存充足"
            } else {
                "内存偏紧，清理工作集后应用可能需要重新载入数据"
            },
            format!("可用 {pct:.1}%"),
            "可用率至少 25%",
            format!(
                "总计 {:.2} GiB，已用 {:.2} GiB，可用 {:.2} GiB ({pct:.1}%)",
                gib(total),
                gib(sys.used_memory()),
                gib(sys.available_memory())
            ),
        );
        if severity == Healthy {
            f
        } else {
            offer(f, Action::Memory)
        }
    };
    let cache = match system::performance_info() {
        Ok(p) if p.CommitLimit != 0 => {
            let pct = p.CommitTotal as f64 * 100. / p.CommitLimit as f64;
            let bytes = |pages: usize| gib((pages * p.PageSize) as u64);
            finding(
                (Memory, "commit", "页面文件与系统缓存"),
                if pct >= 90. {
                    Warn
                } else if sys.total_swap() == 0 {
                    Info
                } else {
                    Healthy
                },
                if pct >= 90. {
                    "系统提交量接近上限"
                } else if sys.total_swap() == 0 {
                    "未检测到额外提交容量"
                } else {
                    "系统提交量仍有余量"
                },
                format!("提交率 {pct:.1}%"),
                "建议由系统管理页面文件，提交率低于 90%",
                format!(
                    "已提交 {:.2} / {:.2} GiB，页面文件估算 {:.2} GiB，系统缓存 {:.2} GiB",
                    bytes(p.CommitTotal),
                    bytes(p.CommitLimit),
                    gib(sys.total_swap()),
                    bytes(p.SystemCache)
                ),
            )
        }
        Ok(_) => unknown(Memory, "commit", "页面文件与系统缓存", "提交上限为零"),
        Err(e) => unknown(Memory, "commit", "页面文件与系统缓存", e),
    };
    vec![ram, cache]
}

fn gpu() -> AuditFinding {
    let path =
        r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let keys = match registry::subkeys(path) {
        Ok(keys) => keys,
        Err(e) => return unknown(DisplayGpu, "gpu", "显卡与驱动", e),
    };
    let mut cards = vec![];
    for key in keys
        .into_iter()
        .filter(|k| k.len() == 4 && k.bytes().all(|b| b.is_ascii_digit()))
    {
        let sub = format!("{path}\\{key}");
        if let Ok(v @ (Value::Sz(_) | Value::ExpandSz(_))) = registry::read(&sub, "DriverDesc") {
            if !v.display().is_empty() {
                cards.push(format!(
                    "{key} · {} · 驱动 {}",
                    v.display(),
                    text(&sub, "DriverVersion")
                ))
            }
        }
    }
    if cards.is_empty() {
        return unknown(
            DisplayGpu,
            "gpu",
            "显卡与驱动",
            format!("{path} 未找到 DriverDesc"),
        );
    }
    finding(
        (DisplayGpu, "gpu", "显卡与驱动"),
        Info,
        "已安装的显示设备驱动",
        cards.join("，"),
        "优先使用稳定版驱动",
        format!("{path} · {}", cards.join("，")),
    )
}

fn refresh_rate(mode: Option<(u32, u32, u32, u32)>) -> AuditFinding {
    const TITLE: &str = "主显示器刷新率";
    let Some((width, height, current, max)) = mode else {
        return unknown(
            DisplayGpu,
            "refresh_rate",
            TITLE,
            "EnumDisplaySettingsW 未返回有效刷新率",
        );
    };
    let (severity, summary) = if current <= 60 && max >= 100 {
        (
            Warn,
            format!("高刷显示器当前运行在 {current}Hz，建议在系统显示设置中切换至更高刷新率"),
        )
    } else {
        (Healthy, "已读取当前分辨率下的显示模式".into())
    };
    finding(
        (DisplayGpu, "refresh_rate", TITLE),
        severity,
        &summary,
        format!("{current} Hz"),
        "在高级显示设置中选择合适的刷新率",
        format!("{width} × {height} · 当前 {current} Hz · 同分辨率最高 {max} Hz"),
    )
}

pub fn display() -> Vec<AuditFinding> {
    let dvr = match (DVR.read(), CAPTURE.read()) {
        (Ok(a), Ok(b)) => {
            let enabled = matches!(a, Value::Dword(1)) || matches!(b, Value::Dword(1));
            let off = a == Value::Dword(0) && b == Value::Dword(0);
            let f = finding(
                (DisplayGpu, "game_dvr", "Game DVR 后台录制"),
                if enabled {
                    Warn
                } else if off {
                    Healthy
                } else {
                    Info
                },
                "录制开关可能增加游戏时的系统负载",
                if enabled {
                    "录制开关已启用"
                } else if off {
                    "关闭"
                } else {
                    "未完全指定"
                },
                "无需录制时关闭两个开关",
                format!(
                    "{} = {}，{} = {}",
                    DVR.1,
                    a.display(),
                    CAPTURE.1,
                    b.display()
                ),
            );
            if enabled {
                offer(f, Action::Dvr)
            } else {
                f
            }
        }
        (Err(e), _) | (_, Err(e)) => unknown(DisplayGpu, "game_dvr", "Game DVR 后台录制", e),
    };
    vec![
        gpu(),
        flag(
            DisplayGpu,
            "hags",
            "硬件加速 GPU 调度",
            Setting(
                r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
                "HwSchMode",
            ),
            &[(1, "关闭"), (2, "开启")],
            "根据驱动兼容性选择",
        ),
        flag(
            DisplayGpu,
            "mpo",
            "多平面叠加 (MPO)",
            Setting(r"HKLM\SOFTWARE\Microsoft\Windows\Dwm", "OverlayTestMode"),
            &[(5, "禁用"), (0, "默认")],
            "无闪屏问题时保留默认配置",
        ),
        dvr,
        refresh_rate(system::primary_display()),
    ]
}

pub fn storage() -> Vec<AuditFinding> {
    let mut result = vec![];
    let drive = std::env::var("SystemDrive").unwrap_or_default();
    for d in Disks::new_with_refreshed_list().list() {
        let mount = d.mount_point().to_string_lossy();
        let is_system = mount.trim_end_matches('\\').eq_ignore_ascii_case(&drive);
        let title = format!(
            "{} {mount}",
            if is_system {
                "系统盘"
            } else {
                "本地磁盘"
            }
        );
        let id = format!("disk_{mount}");
        let total = d.total_space();
        if total == 0 {
            result.push(unknown(Storage, &id, &title, "未取得分区容量"));
            continue;
        }
        let pct = 100. * d.available_space() as f64 / total as f64;
        let severity = level(pct, 8., 15.);
        result.push(finding(
            (Storage, &id, &title),
            severity,
            if severity == Healthy {
                "分区空间充足"
            } else {
                "建议清理或迁移大文件"
            },
            format!("可用 {pct:.1}%"),
            "可用空间至少 15%",
            format!(
                "{mount} {} · 可用 {:.2} / {:.2} GiB ({pct:.1}%)",
                d.file_system().to_string_lossy(),
                gib(d.available_space()),
                gib(total)
            ),
        ));
    }
    if result.is_empty() {
        result.push(unknown(Storage, "disks", "磁盘分区", "sysinfo 未返回分区"))
    }
    result.push(flag(
        Storage,
        "last_access",
        "NTFS 最后访问时间更新",
        Setting(
            r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem",
            "NtfsDisableLastAccessUpdate",
        ),
        &[
            (0, "开启"),
            (1, "关闭"),
            (2, "系统管理，开启"),
            (3, "系统管理，关闭"),
            (0x80000000, "开启"),
            (0x80000001, "关闭"),
            (0x80000002, "系统管理，开启"),
            (0x80000003, "系统管理，关闭"),
        ],
        "保持系统管理",
    ));
    result
}
fn loopback() -> std::io::Result<f64> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let start = Instant::now();
    let _connection = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    Ok(start.elapsed().as_secs_f64() * 1000.)
}

fn dns() -> AuditFinding {
    const HOST: &str = "www.microsoft.com";
    let (tx, rx) = std::sync::mpsc::channel();
    let task = std::thread::Builder::new().spawn(move || {
        let _ = tx.send((HOST, 443).to_socket_addrs().map(|iter| iter.count()));
    });
    if let Err(e) = task {
        return unknown(Network, "dns", "DNS 解析", e);
    }
    let error = match rx.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(n)) if n > 0 => {
            return finding(
                (Network, "dns", "DNS 解析"),
                Healthy,
                "系统解析器返回了地址，可能来自缓存",
                "可用",
                "维持正常解析",
                format!("{HOST} · {n} 个地址"),
            )
        }
        Ok(Ok(_)) => "无地址".into(),
        Ok(Err(e)) => e.to_string(),
        Err(e) => e.to_string(),
    };
    offer(
        finding(
            (Network, "dns", "DNS 解析"),
            Warn,
            "请检查连接或尝试刷新 DNS 缓存",
            "未成功",
            "域名可解析",
            format!("{HOST} · {error}"),
        ),
        Action::Dns,
    )
}

fn delivery(config: Value, policy: Value) -> AuditFinding {
    let managed = !matches!(policy, Value::Absent | Value::MissingKey);
    let mode = if managed { &policy } else { &config };
    let (severity, label, summary) = match mode {
        Value::Dword(0) => (Healthy, "仅 HTTP", "不使用对等传输"),
        Value::Dword(1) => (Healthy, "仅局域网", "仅与局域网内设备共享更新"),
        Value::Dword(2) => (
            Warn,
            "组内 P2P（可跨网）",
            "跨网共享更新可能在对局时占用上行带宽",
        ),
        Value::Dword(3) => (Warn, "公网 P2P", "公网共享更新可能在对局时占用上行带宽"),
        Value::Absent | Value::MissingKey => (Info, "未设置", "使用系统默认值，可显式限定为局域网"),
        _ => (Info, "其他配置", "请在系统设置中核对共享范围"),
    };
    let f = finding(
        (Network, "delivery_opt", "传递优化 P2P 上传"),
        severity,
        summary,
        if managed {
            format!("{label}（策略管理）")
        } else {
            label.into()
        },
        "仅 HTTP 或仅局域网",
        format!(
            "DODownloadMode · 本地配置 {} · 策略 {}",
            config.display(),
            policy.display()
        ),
    );
    if !managed
        && matches!(
            mode,
            Value::Dword(2 | 3) | Value::Absent | Value::MissingKey
        )
    {
        offer(f, Action::DeliveryOpt)
    } else {
        f
    }
}

pub fn network() -> Vec<AuditFinding> {
    let throttle = match THROTTLE.read() {
        Ok(v) => {
            let off = v == Value::Dword(u32::MAX);
            let f = finding(
                (Network, "throttle", "多媒体网络限流"),
                if off { Healthy } else { Info },
                "如遇吞吐瓶颈，可测试取消限流对音视频流畅度的影响",
                v.display(),
                "取消限流时设为 0xffffffff",
                format!("{}\\{} = {}", THROTTLE.0, THROTTLE.1, v.display()),
            );
            if off {
                f
            } else {
                offer(f, Action::Network)
            }
        }
        Err(e) => unknown(Network, "throttle", "多媒体网络限流", e),
    };
    let adapters = match system::interfaces() {
        Ok(n) => finding(
            (Network, "interfaces", "活跃网络接口"),
            if n > 0 { Healthy } else { Info },
            "统计已连接接口，包含虚拟网卡",
            format!("{n} 个"),
            "联网时至少一个接口可用",
            format!("GetIfTable2 · 非环回 OperStatus=Up 共 {n} 个"),
        ),
        Err(e) => unknown(Network, "interfaces", "活跃网络接口", e),
    };
    let ping = match loopback() {
        Ok(ms) => finding(
            (Network, "loopback", "本机环回延迟"),
            Healthy,
            "本地 TCP 连接成功",
            format!("{ms:.3} ms"),
            "本机可正常建立连接",
            format!("127.0.0.1 TCP 握手 {ms:.3} ms"),
        ),
        Err(e) => unknown(Network, "loopback", "本机环回延迟", e),
    };
    let optimization = match (DELIVERY.read(), DELIVERY_POLICY.read()) {
        (Ok(config), Ok(policy)) => delivery(config, policy),
        (Err(e), _) | (_, Err(e)) => unknown(Network, "delivery_opt", "传递优化 P2P 上传", e),
    };
    vec![throttle, adapters, ping, dns(), optimization]
}

const INPUT_TITLE: &str = "游戏防误触热键（粘滞键/筛选键）";

fn input_accessibility([sticky, filter, toggle]: [Option<u32>; 3]) -> AuditFinding {
    let flags = [sticky, filter, toggle];
    let enabled = |v: Option<u32>| v.is_some_and(|n| n & 1 != 0);
    let hotkeys = flags.iter().flatten().any(|n| n & 4 != 0);
    let (severity, status) = if enabled(sticky) || enabled(filter) {
        (Warn, "粘滞键或筛选键已开启")
    } else if hotkeys {
        (Info, "辅助功能热键已启用")
    } else if enabled(toggle) {
        (Info, "切换键已开启")
    } else if flags.contains(&None) {
        (Info, "部分配置未设置")
    } else {
        (Healthy, "辅助功能及热键已关闭")
    };
    let describe = |v: Option<u32>| {
        v.map_or_else(
            || "未设置".into(),
            |n| {
                format!(
                    "{n}（{}，热键{}）",
                    if n & 1 != 0 { "开启" } else { "关闭" },
                    if n & 4 != 0 { "开启" } else { "关闭" }
                )
            },
        )
    };
    let f = finding(
        (StartupHealth, "input_accessibility", INPUT_TITLE),
        severity,
        "连按 5 次 Shift 或长按右 Shift 8 秒可能触发辅助功能",
        status,
        "仅在不依赖这些功能时关闭粘滞键、筛选键、切换键及其热键",
        format!(
            "Flags · 粘滞键 {} · 筛选键 {} · 切换键 {}",
            describe(sticky),
            describe(filter),
            describe(toggle)
        ),
    );
    if hotkeys || enabled(sticky) || enabled(filter) {
        offer(f, Action::AccessibilityHotkeys)
    } else {
        f
    }
}

fn startup_finding(run: usize, folders: usize, disabled: usize) -> AuditFinding {
    let enabled = run + folders;
    finding(
        (StartupHealth, "run", "登录启动项"),
        if enabled > 12 { Warn } else { Healthy },
        "统计当前用户和全局的 Run 注册表项及启动目录中已启用的项目",
        format!("{enabled} 个"),
        "超过 12 个时检查不必要的启动项",
        format!("启用 {enabled} 项（另有已禁用 {disabled} 项已忽略）· 注册表 Run {run} 项（含 32 位），启动目录 {folders} 项"),
    )
}

fn login_items() -> Result<AuditFinding, crate::AuditError> {
    let (mut run, mut folders, mut disabled) = (0, 0, 0);
    for (hive, common) in [("HKCU", false), ("HKLM", true)] {
        let approved =
            format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved");
        for (prefix, source) in [("Software", "Run"), (r"Software\WOW6432Node", "Run32")] {
            let path = format!(r"{hive}\{prefix}\Microsoft\Windows\CurrentVersion\Run");
            let names = registry::run_names(&path)?;
            let (on, off) = registry::startup_counts(&format!(r"{approved}\{source}"), &names)?;
            run += on;
            disabled += off;
        }
        let names = system::startup_files(common)?;
        let (on, off) = registry::startup_counts(&format!(r"{approved}\StartupFolder"), &names)?;
        folders += on;
        disabled += off;
    }
    Ok(startup_finding(run, folders, disabled))
}

pub fn startup() -> Vec<AuditFinding> {
    let items = login_items().unwrap_or_else(|e| unknown(StartupHealth, "run", "登录启动项", e));
    let fth = match FTH.read() {
        Ok(v) => {
            let enabled = v == Value::Dword(1);
            let f = finding(
                (StartupHealth, "fth", "容错堆 (FTH)"),
                if v == Value::Dword(0) { Healthy } else { Info },
                "禁用后可能影响旧应用稳定性",
                v.display(),
                "仅在排查兼容性开销时考虑禁用",
                format!("{}\\{} = {}", FTH.0, FTH.1, v.display()),
            );
            if enabled {
                offer(f, Action::Fth)
            } else {
                f
            }
        }
        Err(e) => unknown(StartupHealth, "fth", "容错堆 (FTH)", e),
    };
    let secs = System::uptime();
    let uptime = finding(
        (StartupHealth, "uptime", "连续运行时长"),
        if secs > 7 * 86400 { Info } else { Healthy },
        if secs > 7 * 86400 {
            "已连续运行超过一周，建议择机重启"
        } else {
            "连续运行未超过一周"
        },
        format!("{} 天 {} 小时", secs / 86400, secs / 3600 % 24),
        "长时间运行后可择机重启",
        format!("系统已运行 {secs} 秒"),
    );
    let sys = system::processes();
    let mut top: Vec<_> = sys.processes().values().collect();
    top.sort_unstable_by_key(|p| std::cmp::Reverse(p.memory()));
    let processes = if top.is_empty() {
        unknown(StartupHealth, "top", "内存占用前三进程", "未取得进程列表")
    } else {
        let evidence = top
            .iter()
            .take(3)
            .map(|p| {
                format!(
                    "{} (PID {}) {} MiB",
                    p.name().to_string_lossy(),
                    p.pid(),
                    p.memory() >> 20
                )
            })
            .collect::<Vec<_>>()
            .join("，");
        finding(
            (StartupHealth, "top", "内存占用前三进程"),
            Info,
            "按进程内存占用排序",
            format!("共 {} 个进程", top.len()),
            "内存不足时优先检查高占用应用",
            evidence,
        )
    };
    // Share this audit's process snapshot with the memory domain.
    let compressed = top
        .iter()
        .find(|p| p.name().eq_ignore_ascii_case("Memory Compression"))
        .map(|p| format!("已启用（压缩占用 {} MiB）", p.memory() >> 20))
        .unwrap_or_else(|| "未检测到活动压缩进程".into());
    let compression = finding(
        (Memory, "mem_compression", "Windows 内存压缩"),
        Info,
        "进程快照仅反映当前活动状态",
        &compressed,
        "保持系统管理",
        format!("Memory Compression · {compressed}"),
    );
    let input = match ACCESSIBILITY.map(|s| s.read().and_then(|v| v.flags())) {
        [Ok(a), Ok(b), Ok(c)] => input_accessibility([a, b, c]),
        [Err(e), _, _] | [_, Err(e), _] | [_, _, Err(e)] => {
            unknown(StartupHealth, "input_accessibility", INPUT_TITLE, e)
        }
    };
    vec![items, fth, uptime, processes, input, compression]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_plan_uses_name_for_display_and_severity() {
        for (name, severity) in [
            ("三角洲优化 · 卓越性能", Healthy),
            ("Ultimate", Healthy),
            ("高性能模式", Healthy),
            ("HIGH", Healthy),
            ("Peak Performance", Healthy),
            ("节能模式", Warn),
            ("Battery SaVeR", Warn),
            ("静音", Info),
        ] {
            let f = power_finding("01234567-89ab-cdef-0123-456789abcdef", name);
            assert_eq!(f.current_value, name);
            assert_eq!(f.severity, severity);
            assert!(!f.fixable);
        }
        assert!(power_finding(system::BALANCED, "平衡").fixable);
        assert!(!power_finding(system::BALANCED, "高性能").fixable);
    }

    #[test]
    fn only_enabled_startup_items_affect_the_warning_threshold() {
        let f = startup_finding(10, 2, 14);
        assert_eq!(f.severity, Healthy);
        assert_eq!(f.current_value, "12 个");
        assert!(f.evidence.contains("启用 12 项（另有已禁用 14 项已忽略）"));
        assert_eq!(startup_finding(10, 3, 0).severity, Warn);
    }

    #[test]
    fn refresh_rate_warns_only_for_low_current_and_high_available() {
        for (hz, max, severity) in [
            (60, 144, Warn),
            (144, 144, Healthy),
            (59, 100, Warn),
            (60, 99, Healthy),
            (75, 144, Healthy),
        ] {
            let f = refresh_rate(Some((1920, 1080, hz, max)));
            assert_eq!(f.severity, severity);
            assert!(!f.fixable);
        }
        assert_eq!(refresh_rate(None).severity, Info);
    }

    #[test]
    fn delivery_modes_respect_policy_and_http_only() {
        for (mode, severity, fix) in [
            (Value::MissingKey, Info, true),
            (Value::Absent, Info, true),
            (Value::Dword(0), Healthy, false),
            (Value::Dword(1), Healthy, false),
            (Value::Dword(2), Warn, true),
            (Value::Dword(3), Warn, true),
            (Value::Dword(99), Info, false),
        ] {
            let f = delivery(mode, Value::Absent);
            assert_eq!(
                (f.severity, f.fixable, f.requires_admin),
                (severity, fix, fix)
            );
        }
        let f = delivery(Value::Dword(1), Value::Dword(3));
        assert_eq!((f.severity, f.fixable), (Warn, false));
    }

    #[test]
    fn input_severity_and_hotkey_offer() {
        for (flags, severity, fix) in [
            ([1, 0, 0], Warn, true),
            ([0, 1, 4], Warn, true),
            ([0, 0, 4], Info, true),
            ([510, 126, 62], Info, true),
            ([506, 122, 58], Healthy, false),
        ] {
            let f = input_accessibility(flags.map(Some));
            assert_eq!((f.severity, f.fixable), (severity, fix));
            assert!(!f.requires_admin && !f.requires_reboot);
        }
        assert!(!input_accessibility([None; 3]).fixable);
    }
    #[test]
    fn thresholds_are_strict() {
        for (low, high) in [(15., 25.), (8., 15.)] {
            assert_eq!(level(low - 0.01, low, high), Critical);
            assert_eq!(level(low, low, high), Warn);
            assert_eq!(level(high, low, high), Healthy);
        }
    }
    #[test]
    fn score_counts_and_floor() {
        let make = |levels: &[AuditSeverity]| {
            crate::report(
                levels
                    .iter()
                    .map(|&s| finding((Memory, "", ""), s, "", "", "", ""))
                    .collect(),
                std::time::UNIX_EPOCH,
                0,
            )
        };
        assert_eq!(make(&[Healthy, Info]).health_score, 100);
        let r = make(&[Healthy, Info, Warn, Warn, Critical]);
        assert_eq!(
            (
                r.ok_count,
                r.info_count,
                r.warn_count,
                r.critical_count,
                r.health_score
            ),
            (1, 1, 2, 1, 75)
        );
        assert_eq!(make(&[Critical; 30]).health_score, 0);
        assert_eq!(make(&[Warn; 20]).health_score, 0);
    }
}
