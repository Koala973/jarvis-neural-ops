use super::CrashIncident;
use jarvis_protocol::CrashHypothesis;
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
pub(super) struct Book {
    pub stop_codes: Vec<Rule>,
}
#[derive(Deserialize)]
pub(super) struct Rule {
    pub code_hex: String,
    pub name: String,
    category: String,
    severity: String,
    summary: String,
    steps: Vec<String>,
}
pub(super) fn builtin() -> &'static Book {
    static BOOK: OnceLock<Book> = OnceLock::new();
    BOOK.get_or_init(|| {
        toml::from_str(include_str!("../../../rules/crash/bugcheck_rules.toml"))
            .expect("tested embedded stop codes")
    })
}
pub(super) fn builtin_name(code: &str) -> Option<&'static str> {
    builtin()
        .stop_codes
        .iter()
        .find(|r| r.code_hex == code)
        .map(|r| r.name.as_str())
}
fn installed() -> Option<Book> {
    let file = std::env::current_exe()
        .ok()?
        .parent()?
        .join("rules/crash/bugcheck_rules.toml");
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 262144 {
        return None;
    }
    toml::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

pub(super) fn anticheat(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "vgk.sys" | "bedaisy.sys" | "ace-base.sys")
        || name.starts_with("easyanticheat")
}

fn hint(
    title: &str,
    summary: &str,
    evidence: String,
    counter: &str,
    step: &str,
) -> CrashHypothesis {
    CrashHypothesis {
        title: title.into(),
        confidence: "low".into(),
        summary: summary.into(),
        evidence: vec![evidence],
        counterevidence: vec![counter.into()],
        recommended_steps: vec![step.into()],
    }
}
fn event_hint(i: &CrashIncident) -> CrashHypothesis {
    let (title, counter, step) = match (i.kind.as_str(), i.event_id) {
        ("whea", Some(18)) => (
            "不可纠正的硬件错误",
            "单条日志无法锁定具体损坏部件",
            "核对 WHEA 错误源、温度、供电和固件变更",
        ),
        ("whea", _) => (
            "已纠正的硬件错误",
            "错误已被纠正，未必造成崩溃",
            "观察同一错误源的复发频率，核对内存稳定性",
        ),
        ("display", _) => (
            "显示驱动恢复",
            "恢复成功不代表发生蓝屏",
            "对比近期驱动版本、温度和图形负载",
        ),
        ("storage", Some(161)) => (
            "转储写入失败",
            "缺少转储不代表未发生蓝屏",
            "核对转储配置、分页文件和剩余空间",
        ),
        ("storage", _) => (
            "存储或文件系统异常",
            "单个 I/O 错误不能证明介质损坏",
            "先备份重要资料，再检查磁盘健康、控制器和文件系统",
        ),
        ("unexpected_shutdown", _) => (
            "异常关机",
            "断电、强制重启和系统挂起均可能触发，不能据此判定电源故障",
            "查找同次重启的停止码、转储和之前的硬件日志",
        ),
        ("app_crash", _) => (
            "应用异常",
            "故障模块可能只是异常暴露位置，不能直接定责",
            "对照应用版本、异常码和调用栈，在关闭叠加层后复测",
        ),
        ("bsod", _) => (
            "系统停止码待分析",
            "当前离线规则未覆盖该代码",
            "用 WinDbg 核对停止码、参数和调用栈",
        ),
        _ => (
            "转储信息有限",
            "缺少可验证的异常记录",
            "核对对应事件和调试符号",
        ),
    };
    let mut h = hint(
        title,
        &i.summary,
        format!(
            "{} {}",
            i.provider,
            i.event_id.map(|n| n.to_string()).unwrap_or_default()
        ),
        counter,
        step,
    );
    if let Some(m) = i.modules.iter().find(|m| m.likely_culprit) {
        h.evidence.push(format!("候选模块 {}", m.name))
    }
    h
}

pub(super) fn diagnose(rows: &mut [CrashIncident]) {
    let installed = installed();
    let signals = rows
        .iter()
        .filter_map(|i| Some((i.occurred_at_ms, i.event_id?)))
        .collect::<Vec<_>>();
    for i in rows {
        let rule = i
            .code_hex
            .as_deref()
            .filter(|_| i.kind == "bsod")
            .and_then(|code| {
                installed
                    .iter()
                    .chain([builtin()])
                    .flat_map(|b| &b.stop_codes)
                    .find(|r| r.code_hex == code)
            });
        let main = if let Some(r) = rule {
            i.code_name = Some(r.name.clone());
            i.severity = r.severity.clone();
            let mut h = hint(
                &r.name,
                &r.summary,
                format!("{} 记录停止码 {}", i.provider, r.code_hex),
                "停止码仅指示故障类别，缺少重复调用栈或复测证据时无法确定责任组件",
                "用 WinDbg 核对调用栈",
            );
            h.recommended_steps.extend(r.steps.clone());
            if r.code_hex == "0x00000116" {
                if let Some(addr) = i.params_hex.get(1) {
                    h.evidence.push(format!(
                        "第二参数 {addr}，需结合内核模块地址范围验证显示驱动"
                    ))
                }
            }
            for &(time, id) in &signals {
                if time.abs_diff(i.occurred_at_ms) <= 900_000
                    && matches!(
                        (r.category.as_str(), id),
                        ("gpu_driver", 4101)
                            | ("hardware" | "memory", 18 | 19 | 47)
                            | ("storage" | "system", 7 | 51 | 55)
                    )
                {
                    let signal = format!("记录时间相距 15 分钟内发现相关事件 {id}，仅作旁证");
                    if !h.evidence.contains(&signal) {
                        h.evidence.push(signal)
                    }
                    if !matches!(id, 19 | 47) {
                        h.confidence = "medium".into()
                    }
                }
            }
            h
        } else {
            event_hint(i)
        };
        i.hypotheses.push(main);
        if let Some(m) = i.modules.iter().find(|m| anticheat(&m.name)) {
            i.hypotheses.push(hint(
                "反作弊组件线索",
                "建议先核对游戏版本与兼容性",
                format!("模块列表出现 {}", m.name),
                "仅已加载不能定责，需结合故障模块/栈证据",
                "多次复现并核对异常地址和栈证据后，再通过游戏官方渠道修复组件",
            ));
        }
    }
}
