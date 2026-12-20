use super::*;
use crate::providers::Provider;
use jarvis_protocol::{AiRole, AiToolTrace};
use serde_json::{json, Value};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub fn id() -> Result<String, AiError> {
    Ok(integrity::hex(&dpapi::random::<16>()?))
}

fn message(role: AiRole, content: &str) -> Result<AiChatMessage, AiError> {
    Ok(AiChatMessage {
        id: format!("msg_{}", id()?),
        role,
        content: content.into(),
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        tool_traces: vec![],
        approvals: vec![],
        thinking: None,
        thinking_ms: None,
    })
}

fn clip(s: &str, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        format!("{}…", &s[..i])
    } else {
        s.into()
    }
}

fn decimal(value: f64) -> String {
    let formatted = format!("{value:.1}");
    formatted
        .strip_suffix(".0")
        .unwrap_or(&formatted)
        .to_owned()
}

pub(super) fn summary(name: &str, v: &Value, cfg: &AiConfig) -> String {
    let fields: &[(&str, &str, &str)] = match name {
        "get_telemetry" => &[
            ("cpu_brand", "处理器", ""),
            ("cpu_usage_pct", "CPU 占用", "%"),
            ("cpu_temp_c", "CPU 温度", "°C"),
            ("memory_used_bytes", "已用内存", " MiB"),
            ("memory_total_bytes", "总内存", " MiB"),
            ("gpu_name", "显卡", ""),
            ("gpu_temp_c", "显卡温度", "°C"),
            ("gpu_power_w", "显卡功耗", " W"),
            ("gpu_fan_pct", "显卡风扇", "%"),
            ("gpu_vram_used_bytes", "已用显存", " MiB"),
            ("gpu_vram_total_bytes", "总显存", " MiB"),
            ("process_count", "进程数", ""),
        ],
        "run_audit" => &[
            ("health_score", "健康评分", " 分"),
            ("warn_count", "警告", " 项"),
            ("critical_count", "严重问题", " 项"),
        ],
        "scan_cleaner" => &[
            ("total_files", "可清理文件", " 个"),
            ("total_bytes", "扫描空间", " MiB"),
        ],
        "get_tuner_state" => &[
            ("active_scene", "当前场景", ""),
            ("startup_items", "启动项", " 项"),
            ("processes", "进程", " 个"),
        ],
        "analyze_bsod_crashes" => &[
            ("summary_headline", "崩溃结论", ""),
            ("incident_count", "异常事件", " 起"),
            ("minidump_files_found", "转储文件", " 个"),
        ],
        "inspect_desktop_windows" => &[
            ("foreground_process", "当前前台", ""),
            ("windows", "可见窗口", " 个"),
        ],
        "inspect_settings_ui" => &[
            ("process_name", "目标进程", ""),
            ("window_title", "窗口", ""),
            ("controls", "可交互控件", " 个"),
        ],
        _ => &[
            ("entries", "账本记录", " 条"),
            ("checkpoints", "检查点", " 个"),
        ],
    };
    let mut parts = Vec::new();
    for &(key, label, unit) in fields {
        let val = match &v[key] {
            Value::Null => continue,
            Value::Array(a) => a.len().to_string(),
            Value::String(s) => match s.as_str() {
                "balanced" => "平衡",
                "focus" => "专注",
                "performance" => "性能",
                "quiet" => "安静",
                _ => s,
            }
            .to_owned(),
            n if unit == " MiB" && n.is_number() => {
                let mib = n.as_f64().unwrap_or_default() / 1048576.0;
                if key.starts_with("gpu_vram_") {
                    decimal(mib)
                } else if mib >= 1024.0 {
                    parts.push(format!("{label} {:.1} GB", mib / 1024.0));
                    continue;
                } else {
                    format!("{mib:.1}")
                }
            }
            n if matches!(unit, "%" | "°C" | " W") && n.is_number() => {
                decimal(n.as_f64().unwrap_or_default())
            }
            n => n.to_string(),
        };
        parts.push(format!("{label} {val}{unit}"));
    }
    if let Some(plans) = v["power_plans"].as_array() {
        if let Some(plan) = plans.iter().find(|p| p["active"] == true) {
            if let Some(plan_name) = plan["name"].as_str() {
                parts.push(format!("当前电源计划 {plan_name}"));
            }
        }
    }
    if let Some(findings) = v["findings"].as_array() {
        for f in findings
            .iter()
            .filter(|f| matches!(f["severity"].as_str(), Some("warn" | "critical")))
            .take(3)
        {
            let title = f["title"].as_str().unwrap_or_default();
            let desc = f["summary"].as_str().unwrap_or_default();
            parts.push(format!("{title} {desc}"));
        }
    }
    if parts.is_empty() && name == "get_telemetry" {
        "暂无遥测数据".into()
    } else if parts.is_empty() {
        clip(&soul::scrub_secrets(&v.to_string(), cfg), 300)
    } else {
        clip(&soul::scrub_secrets(&parts.join("，"), cfg), 500)
    }
}

const PROBE_LABELS: [(&str, &str); 8] = [
    ("get_telemetry", "实时硬件遥测"),
    ("analyze_bsod_crashes", "蓝屏与崩溃取证"),
    ("run_audit", "六维系统体检"),
    ("scan_cleaner", "深度清理扫描"),
    ("get_tuner_state", "电源与进程调优状态"),
    ("get_ledger", "安全账本查询"),
    ("inspect_desktop_windows", "桌面窗口感知"),
    ("inspect_settings_ui", "系统设置控件探测"),
];

fn localize_step(line: &str) -> String {
    let line = line
        .trim_start_matches([' ', '\t', '-', '*', '#', '•'])
        .trim_end_matches('*');
    for (prefix, label) in [
        ("thinking", "思考"),
        ("reasoning", "推理"),
        ("analysis", "分析"),
        ("plan", "计划"),
        ("conclusion", "结论"),
        ("summary", "摘要"),
        ("the user wants", "用户需求"),
        ("i need to call", "需要调用"),
        ("i should call", "建议调用"),
        ("i will call", "计划调用"),
        ("let me check", "准备检查"),
        ("let me call", "准备调用"),
        ("tool call", "工具调用"),
        ("next steps", "后续步骤"),
        ("the user asks", "用户问题"),
        ("i need to", "需要"),
        ("i should", "应当"),
        ("i will", "接下来"),
        ("let me", "准备"),
        ("first", "首先"),
        ("next", "然后"),
        ("finally", "最后"),
    ] {
        let Some(rest) = line.get(prefix.len()..) else {
            continue;
        };
        if line[..prefix.len()].eq_ignore_ascii_case(prefix)
            && !rest.starts_with(char::is_alphanumeric)
        {
            let rest = rest.trim_start_matches([' ', ':', '：', '*', ',']);
            return if rest.is_empty() {
                label.into()
            } else {
                format!("{label}：{rest}")
            };
        }
    }
    line.into()
}

fn finish_thinking(
    answer: &mut AiChatMessage,
    cfg: &AiConfig,
    start: Instant,
    mode: &str,
    parts: &[String],
) {
    let mut steps = vec![format!("• {mode}")];
    for trace in &answer.tool_traces {
        let label = PROBE_LABELS
            .iter()
            .find(|(name, _)| *name == trace.tool_name)
            .map_or(trace.tool_name.as_str(), |(_, label)| *label);
        let result = if trace.ok { "完成" } else { "失败" };
        steps.push(format!("• {label}：{result}（{} ms）", trace.duration_ms));
    }
    if !answer.approvals.is_empty() {
        steps.push("• 已生成审批卡，等待确认，尚未执行变更。".into());
    }
    if !parts.is_empty() {
        let mut clean = soul::scrub_secrets(&parts.join("\n"), cfg);
        for (name, label) in PROBE_LABELS {
            clean = clean.replace(name, label);
        }
        steps.push("模型分析：".into());
        steps.extend(
            clean
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(localize_step)
                .filter(|s| !s.is_empty())
                .take(1000) // Each step uses at least four characters including the bullet and newline.
                .map(|s| format!("• {s}")),
        );
    }
    let summary = soul::scrub_secrets(&steps.join("\n"), cfg);
    answer.thinking = Some(summary.chars().take(4000).collect());
    answer.thinking_ms = Some(start.elapsed().as_millis() as u64);
}

struct Turn<'a> {
    engine: &'a AiEngine,
    history: &'a [AiChatMessage],
    truncated: bool,
    thinking: Vec<String>,
    cfg: &'a AiConfig,
    runtime: &'a dyn AiToolRuntime,
    answer: AiChatMessage,
    safe_caches: Vec<String>,
    cleaner_scan_id: Option<String>,
}

fn previous_clean_scan(history: &[AiChatMessage], args: &Value) -> Option<String> {
    use jarvis_protocol::{AiApprovalStatus, CleanDeleteMode, CleanExecuteRequest};
    use std::collections::BTreeSet;

    if args["mode"] != "recycle_bin" {
        return None;
    }
    let selected = args["category_ids"]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<BTreeSet<_>>>()?;
    // The UI rejects the permanent card before requesting its replacement.
    // Only signed, local approval arguments can supply the missing scan ID.
    for card in history.iter().rev().flat_map(|m| m.approvals.iter().rev()) {
        if card.tool_name != "execute_clean"
            || !matches!(
                card.status,
                AiApprovalStatus::Pending | AiApprovalStatus::Rejected
            )
        {
            continue;
        }
        let Ok(previous) = serde_json::from_str::<CleanExecuteRequest>(&card.arguments_json) else {
            continue;
        };
        if previous.mode == CleanDeleteMode::Permanent
            && previous.extra_paths.is_empty()
            && previous
                .category_ids
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
                == selected
        {
            return previous.scan_id;
        }
    }
    None
}

fn safe_caches(data: &Value) -> Vec<String> {
    data["categories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let id = c["id"].as_str()?;
            let cache =
                id.contains("cache") || c["name"].as_str().is_some_and(|s| s.contains("缓存"));
            (cache && c["risk"] == "safe" && c["file_count"].as_u64().is_some_and(|n| n > 0))
                .then(|| id.to_owned())
        })
        .collect()
}

impl Turn<'_> {
    fn read(&mut self, name: &str) -> Value {
        let start = Instant::now();
        let label = PROBE_LABELS
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(name, |(_, label)| *label);
        self.engine.update_progress(|p| {
            p.phase = format!("调用探针 · {label}");
            p.active_tool = Some(label.into());
        });
        let result = self.runtime.execute_readonly(name);
        let ok = result.is_ok();
        let value = match result {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or(Value::String(raw)),
            Err(error) => json!({"error":error}),
        };
        if name == "scan_cleaner" {
            self.safe_caches = safe_caches(&value);
            self.cleaner_scan_id = value["scan_id"].as_str().map(str::to_owned);
        }
        let trace = AiToolTrace {
            tool_name: name.into(),
            summary: summary(name, &value, self.cfg),
            duration_ms: start.elapsed().as_millis() as u64,
            ok,
        };
        self.engine.update_progress(|p| {
            p.active_tool = None;
            p.tool_traces.push(trace.clone());
        });
        self.answer.tool_traces.push(trace);
        value
    }

    fn tool(&mut self, name: &str, mut args: Value) -> String {
        if tools::READS.iter().any(|(n, _)| *n == name) {
            let mut data = self.read(name);
            // Do not forward command lines, registry values or file paths.
            for (list, private) in [
                ("startup_items", &["command", "location"][..]),
                ("categories", &["top_items", "matched_roots"][..]),
                (
                    "entries",
                    &["previous_value", "applied_value", "target"][..],
                ),
                ("incidents", &["dump_path"][..]),
            ] {
                if let Some(items) = data.get_mut(list).and_then(Value::as_array_mut) {
                    for item in items.iter_mut().filter_map(Value::as_object_mut) {
                        for key in private {
                            item.remove(*key);
                        }
                    }
                }
            }
            if let Some(procs) = data.get_mut("processes").and_then(Value::as_array_mut) {
                procs.truncate(12);
            }
            if let Some(entries) = data.get_mut("entries").and_then(Value::as_array_mut) {
                entries.truncate(16);
            }
            return clip(&soul::scrub_secrets(&data.to_string(), self.cfg), 6500);
        }
        if name == "execute_clean" && args.is_object() && args["scan_id"].is_null() {
            if let Some(id) = self
                .cleaner_scan_id
                .clone()
                .or_else(|| previous_clean_scan(self.history, &args))
            {
                args["scan_id"] = json!(id);
            }
        }
        match tools::approval(name, args) {
            Ok(a) => {
                // Never replace an executable argument with a redaction marker.
                if soul::scrub_secrets(&a.arguments_json, self.cfg) != a.arguments_json {
                    return "审批参数包含敏感信息，已拒绝。".into();
                }
                if !self
                    .answer
                    .approvals
                    .iter()
                    .any(|old| old.tool_name == name && old.arguments_json == a.arguments_json)
                {
                    self.answer.approvals.push(a);
                }
                "已转交用户审批卡片，等待确认，尚未执行。请勿重复申请。".into()
            }
            Err(e) => e.to_string(),
        }
    }

    fn chat(
        &mut self,
        provider: &Provider,
        system: &str,
        mut messages: Vec<Value>,
    ) -> Result<String, AiError> {
        for round in 0..=3 {
            self.engine.update_progress(|p| {
                p.phase = "等待模型响应".into();
                p.draft_text.clear();
            });
            let reply = provider.complete(system, &messages, false, |delta| {
                self.engine.update_progress(|p| {
                    let (target, part, limit) = match delta {
                        providers::Delta::Thinking(s) => {
                            p.phase = "模型实时思考中".into();
                            (&mut p.thinking_text, s, 4000)
                        }
                        providers::Delta::Text(s) => {
                            p.phase = "正在生成回复".into();
                            (&mut p.draft_text, s, 32768)
                        }
                    };
                    target.push_str(part);
                    if target.len() > limit {
                        if let Some((cut, c)) = target.char_indices().rev().nth(limit) {
                            target.drain(..cut + c.len_utf8());
                        }
                    }
                });
            })?;
            if let Some(part) = &reply.thinking {
                self.thinking.push(part.clone());
            }
            if reply.truncated {
                self.truncated = true;
                return Ok(reply.text);
            }
            if reply.calls.is_empty() {
                if reply.text.trim().is_empty() {
                    return Err(AiError::Http("模型未返回答复".into()));
                }
                return Ok(reply.text);
            }
            if round == 3 {
                return Ok("已达到三轮工具调用上限，请缩小问题范围后继续。".into());
            }
            if reply.calls.len() > 14 {
                return Err(AiError::Invalid("单轮工具请求过多".into()));
            }
            let outputs = reply
                .calls
                .iter()
                .map(|c| self.tool(&c.name, c.args.clone()))
                .collect();
            provider.feedback(&mut messages, reply, outputs);
        }
        unreachable!()
    }

    fn offline(&mut self, prompt: &str, missing_key: bool) -> String {
        let p = prompt.to_lowercase().replace([' ', '\t'], "");
        let has = |words: &[&str]| words.iter().any(|s| p.contains(s));
        let audit = has(&["诊断", "体检", "检查", "dvr"]);
        let clean = has(&["清理", "空间", "垃圾", "缓存"]);
        let tune = has(&["调优", "电源", "专注", "性能", "内存", "模式", "优化"]);
        let ledger = has(&["账本", "回滚", "记录"]);
        let crash = has(&[
            "蓝屏",
            "bsod",
            "崩溃",
            "dump",
            "死机",
            "掉驱动",
            "tdr",
            "whea",
            "闪退",
            "重启",
        ]);
        let hardware = has(&["硬件", "状态", "cpu", "显卡", "内存"])
            || !(audit || clean || tune || ledger || crash);
        let mut lines = vec![if missing_key {
            "当前为本地离线分析模式，填入 API Key 后启用完整大模型对话。"
        } else {
            "模型服务暂不可用，当前为本地离线分析模式。请在设置中测试连接。"
        }
        .to_string()];
        for (name, label) in tools::READS {
            let enabled = match name {
                "get_telemetry" => hardware,
                "run_audit" => audit,
                "scan_cleaner" => clean,
                "get_tuner_state" => tune,
                "get_ledger" => ledger,
                "analyze_bsod_crashes" => crash,
                _ => false,
            };
            if enabled && !self.answer.tool_traces.iter().any(|t| t.tool_name == name) {
                self.read(name);
            }
            if let Some(trace) = self.answer.tool_traces.iter().find(|t| t.tool_name == name) {
                let status = if trace.ok { "" } else { "失败" };
                lines.push(format!("{label}{status}：{}", trace.summary));
            }
        }
        if !has(&[
            "不", "别", "勿", "禁止", "如何", "怎么", "是否", "吗", "?", "？",
        ]) {
            if has(&["释放内存", "清理内存", "腾出内存"]) {
                self.tool("purge_memory", json!({"include_standby":false}));
            }
            for (scene, preset) in [
                ("专注", "focus"),
                ("性能", "performance"),
                ("平衡", "balanced"),
                ("安静", "quiet"),
            ] {
                if ["切换到", "切换至", "切换", "开启", "启用", "进入"]
                    .iter()
                    .any(|verb| p.contains(&format!("{verb}{scene}")))
                {
                    self.tool("apply_scene_preset", json!({"preset":preset}));
                }
            }
            if has(&["关闭gamedvr", "禁用gamedvr", "关闭游戏dvr"]) {
                self.tool("apply_audit_fix", json!({"action_id":"fix_game_dvr_off"}));
            }
            if has(&["清理安全缓存", "清除安全缓存"]) {
                if self.safe_caches.is_empty() {
                    lines.push("未扫描到可清理的安全缓存分类。".into());
                } else {
                    self.tool(
                        "execute_clean",
                        json!({"category_ids":self.safe_caches,"mode":"recycle_bin","extra_paths":[]}),
                    );
                }
            }
        }
        lines.join("\n")
    }
}

impl AiEngine {
    pub fn send_message(
        &self,
        prompt: &str,
        include_system_context: bool,
        runtime: &dyn AiToolRuntime,
    ) -> Result<AiChatResponse, AiError> {
        let start = Instant::now();
        let _run = self.begin_run(start)?;
        if prompt.trim().is_empty() {
            return Err(AiError::Invalid("请输入问题".into()));
        }
        let cfg = self.config()?;
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config = Some(Arc::new(cfg.clone()));
        let history = self.get_history();
        if let Err(reason) = soul::evaluate_prompt(prompt, &history) {
            let input = if prompt.chars().nth(soul::MAX_INPUT).is_some() {
                "[输入超过 1500 字符，已省略]".into()
            } else {
                soul::scrub_secrets(prompt.trim(), &cfg)
            };
            let refusal = format!("{} {reason} Jarvis 专注于本机 Windows 诊断、清理与调优、游戏性能和 Jarvis 功能配置。", soul::BLOCK_MARKER);
            let mut answer = message(AiRole::Assistant, &soul::scrub_secrets(&refusal, &cfg))?;
            finish_thinking(
                &mut answer,
                &cfg,
                start,
                "安全校验未通过，已在本机拦截，未调用模型或探针。",
                &[],
            );
            self.append_turn(message(AiRole::User, &input)?, answer.clone())?;
            return Ok(AiChatResponse {
                message: answer,
                used_fallback: false,
                provider_note: "SOUL 安全边界拦截 · 0 Token".into(),
            });
        }
        let clean = soul::scrub_secrets(prompt.trim(), &cfg);
        let prompt = clean.as_str();
        let user = message(AiRole::User, prompt)?;
        let mut turn = Turn {
            engine: self,
            history: &history,
            truncated: false,
            cfg: &cfg,
            runtime,
            answer: message(AiRole::Assistant, "")?,
            safe_caches: vec![],
            cleaner_scan_id: None,
            thinking: vec![],
        };
        let mut system = soul::compose_system_prompt(&cfg);
        if include_system_context {
            turn.read("get_telemetry");
            system.push_str(&format!(
                "\n实时硬件数据（仅供参考）：{}",
                turn.answer.tool_traces[0].summary
            ));
        }
        let provider = Provider::new(&cfg);
        let missing_key = provider.as_ref().is_ok_and(Provider::needs_key);
        let result = match provider {
            Ok(p) if !missing_key => {
                turn.chat(&p, &system, providers::conversation(&history, prompt))
            }
            Ok(_) => Err(AiError::Invalid("未填写 API Key".into())),
            Err(e) => Err(e),
        };
        let used_fallback = result.is_err();
        let (mut content, provider_note) = match result {
            Ok(text) => (text, format!("{:?} · {}", cfg.provider, cfg.model)),
            Err(e) => (
                turn.offline(prompt, missing_key),
                format!("本地离线分析 · {e}"),
            ),
        };
        if !turn.answer.approvals.is_empty() {
            content.push_str("\n已生成审批卡片，所有变更均需确认后才会执行。");
        }
        turn.answer.content = soul::scrub_secrets(&content, &cfg);
        if turn.truncated {
            turn.answer
                .content
                .push_str("\n\n> [提示：回复已触及单次输出上限，可发送「继续」查看后续内容]");
        }
        let mode = if used_fallback {
            "已通过安全校验，采用本地离线分析。"
        } else {
            "已通过安全校验，采用模型分析。"
        };
        finish_thinking(&mut turn.answer, &cfg, start, mode, &turn.thinking);
        self.append_turn(user, turn.answer.clone())?;
        Ok(AiChatResponse {
            message: turn.answer,
            used_fallback,
            provider_note: soul::scrub_secrets(&provider_note, &cfg),
        })
    }
}
