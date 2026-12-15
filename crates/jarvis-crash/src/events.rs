use super::{incident, source, CrashIncident, CrashSourceStatus, DAY};
use jarvis_protocol::CrashModuleCandidate;
use std::{collections::HashMap, io};
use windows_sys::Win32::{Foundation::*, System::EventLog::*};

struct Handle(EVT_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // Each successful query/next transfers exactly one owned handle.
        unsafe {
            EvtClose(self.0);
        }
    }
}

const SYSTEM: &[(&str, &[u32])] = &[
    ("BugCheck", &[1001]),
    ("Microsoft-Windows-WER-SystemErrorReporting", &[1001]),
    ("Microsoft-Windows-Kernel-Power", &[41]),
    ("EventLog", &[6008]),
    ("volmgr", &[161]),
    ("Microsoft-Windows-WHEA-Logger", &[18, 19, 47]),
    ("Display", &[4101]),
    ("disk", &[7, 51]),
    ("Ntfs", &[55]),
    ("Microsoft-Windows-Ntfs", &[55]),
];
const APPLICATION: &[(&str, &[u32])] = &[
    ("Application Error", &[1000]),
    ("Windows Error Reporting", &[1001]),
];

fn query(channel: &str, days: u32, rows: &mut Vec<CrashIncident>) -> io::Result<usize> {
    // Separate selectors stay below the Windows Event Log XPath expression limit.
    let providers = if channel == "System" {
        SYSTEM
    } else {
        APPLICATION
    };
    let mut xml = format!("<QueryList><Query Id='0' Path='{channel}'>");
    for (provider, ids) in providers {
        let ids = ids
            .iter()
            .map(|n| format!("EventID={n}"))
            .collect::<Vec<_>>()
            .join(" or ");
        xml.push_str(&format!("<Select Path='{channel}'>*[System[Provider[@Name='{provider}'] and ({ids}) and TimeCreated[timediff(@SystemTime) &lt;= {}]]]</Select>",u64::from(days)*DAY));
    }
    xml.push_str("</Query></QueryList>");
    let wide: Vec<_> = xml.encode_utf16().chain([0]).collect();
    // SAFETY: query is nul-terminated and alive for the synchronous call.
    let raw = unsafe {
        EvtQuery(
            0,
            std::ptr::null(),
            wide.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    };
    if raw == 0 {
        return Err(io::Error::last_os_error());
    }
    let q = Handle(raw);
    let mut buffer = vec![0u16; 128 * 1024];
    let mut skipped = 0;
    for _ in 0..60 {
        let (mut event, mut returned) = (0, 0);
        // SAFETY: the output has room for the one handle requested.
        if unsafe { EvtNext(q.0, 1, &mut event, 1000, 0, &mut returned) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                break;
            }
            return Err(err);
        }
        let event = Handle(event);
        let (mut used, mut count) = (0, 0);
        // SAFETY: advertised size is in bytes and equals the writable UTF-16 allocation.
        if unsafe {
            EvtRender(
                0,
                event.0,
                EvtRenderEventXml,
                (buffer.len() * 2) as u32,
                buffer.as_mut_ptr().cast(),
                &mut used,
                &mut count,
            )
        } == 0
        {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_INSUFFICIENT_BUFFER as i32) {
                skipped += 1;
                continue;
            }
            return Err(err);
        }
        let xml = String::from_utf16_lossy(&buffer[..used as usize / 2]);
        if let Some(i) = parse(channel, &xml) {
            rows.push(i)
        }
    }
    Ok(skipped)
}

pub(super) fn collect(days: u32, out: &mut Vec<CrashIncident>) -> Vec<CrashSourceStatus> {
    [
        ("System", "system_event_log"),
        ("Application", "application_event_log"),
    ]
    .into_iter()
    .map(|(channel, name)| {
        let mut rows = vec![];
        let result = query(channel, days, &mut rows);
        let n = rows.len();
        out.extend(merge(rows));
        match result {
            Ok(0) if n == 0 => source(name, "no_match", "最近 60 条候选日志中无匹配故障"),
            Ok(0) => source(name, "ok", format!("匹配 {n} 条日志，每通道最多读取 60 条")),
            Ok(k) => source(
                name,
                "error",
                format!("匹配 {n} 条，另有 {k} 条超过 XML 大小上限"),
            ),
            Err(e) => {
                let status = match e.raw_os_error().unwrap_or_default() as u32 {
                    ERROR_ACCESS_DENIED => "denied",
                    ERROR_EVT_CHANNEL_NOT_FOUND | ERROR_FILE_NOT_FOUND => "absent",
                    ERROR_NOT_SUPPORTED => "unsupported",
                    _ => "error",
                };
                source(
                    name,
                    status,
                    format!("读取 {channel} 失败，系统错误码 {:?}", e.raw_os_error()),
                )
            }
        }
    })
    .collect()
}

// EvtRender emits a fixed, unprefixed schema. Only visit literal elements, never message text.
fn tag<'a>(xml: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let start = format!("<{name}");
    xml.match_indices(&start).find_map(|(p, _)| {
        let s = &xml[p + start.len()..];
        s.starts_with([' ', '>', '/', '\n', '\t', '\r'])
            .then(|| s.split_once('>'))?
    })
}
fn attr<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    let (_, tail) = header.split_once(&format!(" {key}="))?;
    let q = tail.chars().next()?;
    if !matches!(q, '\'' | '"') {
        return None;
    }
    Some(tail[1..].split_once(q)?.0)
}
fn hex(s: &str) -> Option<u64> {
    let s = s.trim();
    u64::from_str_radix(
        s.strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s),
        16,
    )
    .ok()
}
fn basename(s: &str) -> String {
    s.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .chars()
        .take(128)
        .collect::<String>()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(super) fn parse(channel: &str, xml: &str) -> Option<CrashIncident> {
    let system = tag(xml, "System")?.1.split_once("</System>")?.0;
    let provider = attr(tag(system, "Provider")?.0, "Name")?;
    let id = tag(system, "EventID")?
        .1
        .split_once('<')?
        .0
        .trim()
        .parse()
        .ok()?;
    let time = attr(tag(system, "TimeCreated")?.0, "SystemTime")?;
    let ms = chrono::DateTime::parse_from_rfc3339(time)
        .ok()?
        .timestamp_millis()
        .try_into()
        .ok()?;
    let mut data = tag(xml, "EventData")
        .and_then(|(_, s)| s.split_once("</EventData>"))
        .map_or("", |p| p.0);
    let mut named = HashMap::new();
    let mut fields = vec![];
    while let Some((head, tail)) = tag(data, "Data") {
        if fields.len() >= 96 {
            break;
        }
        let value = if head.ends_with('/') {
            data = tail;
            ""
        } else {
            let (v, rest) = tail.split_once("</Data>")?;
            data = rest;
            v.trim()
        };
        if let Some(key) = attr(head, "Name") {
            named.insert(key, value);
        }
        fields.push(value);
    }
    let field = |key: &str, pos: usize| {
        named
            .get(key)
            .copied()
            .or_else(|| {
                if named.is_empty() {
                    fields.get(pos).copied()
                } else {
                    None
                }
            })
            .unwrap_or("")
    };
    let make = |kind, s: &str| incident(kind, ms, channel, provider, Some(id), s);
    let mut i = match (channel, id) {
        ("System", 41 | 1001) => {
            let mut params = vec![];
            let code = if id == 41 {
                let raw = field("BugcheckCode", 0);
                for n in 1..=4 {
                    let Some(v) = hex(field(&format!("BugcheckParameter{n}"), n)) else {
                        break;
                    };
                    params.push(format!("0x{v:016X}"));
                }
                raw.parse::<u32>()
                    .ok()
                    .or_else(|| u32::from_str_radix(raw.strip_prefix("0x")?, 16).ok())
            } else {
                let mut parts = field("param1", 0)
                    .split([' ', ',', '(', ')', '\t'])
                    .filter(|s| !s.is_empty());
                let code = parts.next().and_then(hex).and_then(|v| v.try_into().ok());
                for p in parts.take(4) {
                    let Some(v) = hex(p) else { break };
                    params.push(format!("0x{v:016X}"));
                }
                code
            };
            if let Some(code) = code.filter(|c| *c != 0) {
                let mut i = make("bsod", "重启日志记录了停止码");
                i.code_hex = Some(format!("0x{code:08X}"));
                i.params_hex = params;
                i
            } else {
                make(
                    "unexpected_shutdown",
                    "异常重启，缺少有效停止码，不能确认蓝屏",
                )
            }
        }
        ("System", 6008) => make("unexpected_shutdown", "上一次关机异常"),
        ("System", 161) => make("storage", "系统未能创建崩溃转储"),
        ("System", 18) => make("whea", "WHEA 报告致命硬件错误"),
        ("System", 19 | 47) => make("whea", "WHEA 报告已纠正的硬件错误"),
        ("System", 4101) => make("display", "显示驱动停止响应后恢复"),
        ("System", 7) => make("storage", "磁盘报告坏块"),
        ("System", 51) => make("storage", "分页操作出现 I/O 错误"),
        ("System", 55) => make("storage", "NTFS 报告文件系统异常"),
        ("Application", 1000 | 1001) => {
            let (app, module, exception) = if id == 1000 {
                (
                    field("AppName", 0),
                    field("ModuleName", 3),
                    field("ExceptionCode", 6),
                )
            } else {
                match field("EventName", 2) {
                    "APPCRASH" | "BEX" | "BEX64" | "MoAppCrash" => {
                        (field("P1", 5), field("P4", 8), field("P7", 11))
                    }
                    "CLR20r3" => (field("P1", 5), field("P4", 8), ""),
                    _ => return None,
                }
            };
            if app.is_empty() {
                return None;
            }
            let mut i = make("app_crash", &format!("{} 应用崩溃", basename(app)));
            i.code_hex = hex(exception)
                .and_then(|c| u32::try_from(c).ok())
                .map(|c| format!("0x{c:08X}"));
            if !module.is_empty() {
                i.modules.push(CrashModuleCandidate {
                    name: basename(module),
                    base_hex: None,
                    size_bytes: None,
                    version: None,
                    likely_culprit: true,
                    note: Some("事件报告的故障模块，仍需调用栈验证".into()),
                });
            }
            i
        }
        _ => return None,
    };
    if let Some(n) = tag(system, "EventRecordID")
        .and_then(|(_, s)| s.split_once('<'))
        .and_then(|(s, _)| s.parse::<u64>().ok())
    {
        i.id.push_str(&format!("-{n}"));
    }
    Some(i)
}

pub(super) fn merge(mut rows: Vec<CrashIncident>) -> Vec<CrashIncident> {
    rows.sort_by_key(|i| std::cmp::Reverse(i.occurred_at_ms));
    let mut out: Vec<CrashIncident> = vec![];
    let mut apps = HashMap::new();
    let mut paired = std::collections::HashSet::new();
    for i in rows {
        if i.kind == "app_crash" {
            let key = (
                i.summary.to_lowercase(),
                i.code_hex.clone(),
                i.modules.first().map(|m| m.name.to_lowercase()),
            );
            let (_, count) = apps.entry(key).or_insert((out.len(), 0));
            *count += 1;
            if *count > 1 {
                continue;
            }
        }
        if i.kind == "bsod" {
            if let Some((index, other)) = out.iter_mut().enumerate().rev().find(|(idx, j)| {
                !paired.contains(idx)
                    && j.kind == "bsod"
                    && j.event_id != i.event_id
                    && j.occurred_at_ms.abs_diff(i.occurred_at_ms) <= 300_000
                    && j.code_hex == i.code_hex
                    && j.params_hex.iter().zip(&i.params_hex).all(|(a, b)| a == b)
            }) {
                paired.insert(index);
                if i.params_hex.len() > other.params_hex.len() {
                    other.params_hex = i.params_hex
                }
                other.occurred_at_ms = i.occurred_at_ms;
                other.time_range_label =
                    "重启日志 41 + 1001 合并，取较早日志时间，故障可能更早".into();
                continue;
            }
        }
        out.push(i)
    }
    for (idx, count) in apps.into_values() {
        if count > 1 {
            out[idx]
                .summary
                .push_str(&format!("（同类日志 {count} 条，显示最近时间）"))
        }
    }
    out
}
