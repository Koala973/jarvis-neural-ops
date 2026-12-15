use super::*;
use crate::http_win::Endpoint;
use jarvis_protocol::AiProviderKind;
use serde_json::{json, Value};
use std::time::Instant;

pub struct Provider<'a> {
    config: &'a AiConfig,
    endpoint: Endpoint,
    anthropic: bool,
}
pub struct Call {
    id: String,
    pub name: String,
    pub args: Value,
}
pub struct Reply {
    assistant: Value,
    pub text: String,
    pub thinking: Option<String>,
    pub calls: Vec<Call>,
    pub truncated: bool,
}
fn malformed() -> AiError {
    AiError::Http("模型响应格式不正确，请核对服务商和 API 地址".into())
}

impl<'a> Provider<'a> {
    pub fn new(config: &'a AiConfig) -> Result<Self, AiError> {
        let anthropic = config.provider == AiProviderKind::Anthropic;
        // MiniMax supports the same /v1/chat/completions wire format.
        let endpoint = Endpoint::parse(
            &config.base_url,
            if anthropic {
                "/messages"
            } else {
                "/chat/completions"
            },
        )?;
        Ok(Self {
            config,
            endpoint,
            anthropic,
        })
    }
    pub fn needs_key(&self) -> bool {
        !self.endpoint.local() && self.config.api_key.trim().is_empty()
    }

    pub fn complete(
        &self,
        system: &str,
        history: &[Value],
        probe: bool,
        mut progress: impl FnMut(Delta),
    ) -> Result<Reply, AiError> {
        let cfg = self.config;
        if self.needs_key() {
            return Err(AiError::Invalid("请先填写云端模型的 API Key".into()));
        }
        if cfg.model.trim().is_empty() {
            return Err(AiError::Invalid("请填写模型名称".into()));
        }
        let mut headers = vec![("Content-Type", "application/json")];
        let key = cfg.api_key.trim();
        let bearer = format!("Bearer {key}");
        let mut messages = Vec::new();
        if self.anthropic {
            headers.push(("anthropic-version", "2023-06-01"));
            if !key.is_empty() {
                headers.push(("x-api-key", key));
            }
        } else {
            if !key.is_empty() {
                headers.push(("Authorization", &bearer));
            }
            if !system.is_empty() {
                messages.push(json!({"role":"system","content":system}));
            }
        }
        messages.extend_from_slice(history);
        let mut payload =
            json!({"model":cfg.model,"messages":messages,"max_tokens":if probe{1}else{16384}});
        if self.anthropic && !system.is_empty() {
            payload["system"] = json!(system);
        }
        if !probe {
            payload["stream"] = json!(true);
            payload["tools"] = json!(tools::schemas(self.anthropic));
            payload["temperature"] = json!(cfg.temperature_pct.min(100) as f64 / 100.0);
        }
        let mut stream = EventStream::default();
        let bytes =
            self.endpoint
                .post_stream(&headers, &serde_json::to_vec(&payload)?, |line| {
                    stream.line(line, self.anthropic, &mut progress)
                })?;
        let result: Value = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| malformed())?,
            None => stream.finish(self.anthropic)?,
        };
        if !result["error"].is_null()
            || result["base_resp"]["status_code"]
                .as_i64()
                .is_some_and(|code| code != 0)
        {
            return Err(AiError::Http(
                "模型服务拒绝请求，请核对密钥、模型及额度".into(),
            ));
        }
        parse(result, self.anthropic)
    }

    pub fn feedback(&self, messages: &mut Vec<Value>, reply: Reply, outputs: Vec<String>) {
        messages.push(reply.assistant);
        let results = reply.calls.into_iter().zip(outputs).map(|(call, output)| {
            if self.anthropic {
                json!({"type":"tool_result","tool_use_id":call.id,"content":output})
            } else {
                json!({"role":"tool","tool_call_id":call.id,"content":output})
            }
        });
        if self.anthropic {
            messages.push(json!({"role":"user","content":results.collect::<Vec<_>>()}));
        } else {
            messages.extend(results);
        }
    }
}

pub enum Delta<'a> {
    Thinking(&'a str),
    Text(&'a str),
}

#[derive(Default)]
struct EventStream {
    blocks: std::collections::BTreeMap<u64, Value>,
    inputs: std::collections::BTreeMap<u64, String>,
    message: Value,
    reason: Value,
    done: bool,
}

fn append(field: &mut Value, part: &str) -> Result<(), AiError> {
    if field.is_null() {
        *field = Value::String(String::new());
    }
    let Value::String(s) = field else {
        return Err(malformed());
    };
    s.push_str(part);
    Ok(())
}

impl EventStream {
    fn line(
        &mut self,
        line: &str,
        anthropic: bool,
        progress: &mut impl FnMut(Delta),
    ) -> Result<(), AiError> {
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return Ok(());
        };
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        let event: Value = serde_json::from_str(data).map_err(|_| malformed())?;
        if !event["error"].is_null()
            || event["type"] == "error"
            || event["base_resp"]["status_code"]
                .as_i64()
                .is_some_and(|n| n != 0)
        {
            return Err(AiError::Http("模型流式响应失败".into()));
        }
        if anthropic {
            self.anthropic(event, progress)
        } else {
            self.openai(&event["choices"][0], progress)
        }
    }

    fn anthropic(
        &mut self,
        mut event: Value,
        progress: &mut impl FnMut(Delta),
    ) -> Result<(), AiError> {
        let i = event["index"].as_u64().unwrap_or(0);
        let delta = &event["delta"];
        match event["type"].as_str() {
            Some("content_block_start") => {
                let block = event["content_block"].take();
                if !block.is_object() {
                    return Err(malformed());
                }
                if let Some(s) = block["thinking"].as_str().filter(|s| !s.is_empty()) {
                    progress(Delta::Thinking(s))
                }
                if let Some(s) = block["text"].as_str().filter(|s| !s.is_empty()) {
                    progress(Delta::Text(s))
                }
                self.blocks.insert(i, block);
            }
            Some("content_block_delta") => {
                let block = self.blocks.entry(i).or_default();
                match delta["type"].as_str() {
                    Some("thinking_delta" | "text_delta") => {
                        let thinking = delta["type"] == "thinking_delta";
                        let field = if thinking { "thinking" } else { "text" };
                        let part = delta[field].as_str().ok_or_else(malformed)?;
                        if block["type"].is_null() {
                            block["type"] = json!(field)
                        }
                        append(&mut block[field], part)?;
                        progress(if thinking {
                            Delta::Thinking(part)
                        } else {
                            Delta::Text(part)
                        });
                    }
                    Some("signature_delta") => append(
                        &mut block["signature"],
                        delta["signature"].as_str().ok_or_else(malformed)?,
                    )?,
                    Some("input_json_delta") => self
                        .inputs
                        .entry(i)
                        .or_default()
                        .push_str(delta["partial_json"].as_str().ok_or_else(malformed)?),
                    _ => {}
                }
            }
            Some("message_delta") if delta["stop_reason"].is_string() => {
                self.reason = delta["stop_reason"].clone()
            }
            Some("message_stop") => self.done = true,
            _ => {}
        }
        Ok(())
    }

    fn openai(&mut self, choice: &Value, progress: &mut impl FnMut(Delta)) -> Result<(), AiError> {
        let delta = &choice["delta"];
        for key in ["reasoning_content", "reasoning", "content"] {
            if let Some(s) = delta[key].as_str().filter(|s| !s.is_empty()) {
                append(&mut self.message[key], s)?;
                progress(if key == "content" {
                    Delta::Text(s)
                } else {
                    Delta::Thinking(s)
                });
            }
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                let i = call["index"].as_u64().unwrap_or(0);
                let entry = self
                    .blocks
                    .entry(i)
                    .or_insert_with(|| json!({"type":"function","function":{}}));
                if let Some(id) = call["id"].as_str() {
                    append(&mut entry["id"], id)?
                }
                for key in ["name", "arguments"] {
                    if let Some(part) = call["function"][key].as_str() {
                        append(&mut entry["function"][key], part)?
                    }
                }
            }
        }
        if choice["finish_reason"].is_string() {
            self.reason = choice["finish_reason"].clone();
        }
        Ok(())
    }

    fn finish(mut self, anthropic: bool) -> Result<Value, AiError> {
        if self.reason.is_null() && !self.done {
            return Err(AiError::Http("模型响应流提前中断".into()));
        }
        if anthropic {
            // A length stop can leave a partial JSON argument. Never execute it.
            if self.reason != "max_tokens" {
                for (i, raw) in self.inputs {
                    if !raw.is_empty() {
                        self.blocks.get_mut(&i).ok_or_else(malformed)?["input"] =
                            serde_json::from_str(&raw).map_err(|_| malformed())?;
                    }
                }
            }
            Ok(
                json!({"content":self.blocks.into_values().collect::<Vec<_>>(),"stop_reason":self.reason}),
            )
        } else {
            if !self.blocks.is_empty() {
                self.message["tool_calls"] = Value::Array(self.blocks.into_values().collect());
            }
            if self.message.is_null() {
                self.message = json!({});
            }
            Ok(json!({"choices":[{"message":self.message,"finish_reason":self.reason}]}))
        }
    }
}

fn parse(value: Value, anthropic: bool) -> Result<Reply, AiError> {
    let truncated = if anthropic {
        value["stop_reason"] == "max_tokens"
    } else {
        value["choices"][0]["finish_reason"] == "length"
    };
    let mut calls = Vec::new();
    let mut text = String::new();
    let mut thinking = Vec::new();
    let assistant = if anthropic {
        let content = &value["content"];
        for block in content.as_array().ok_or_else(malformed)? {
            match block["type"].as_str() {
                Some("thinking") => {
                    if let Some(part) = block["thinking"].as_str().filter(|s| !s.trim().is_empty())
                    {
                        thinking.push(part);
                    }
                }
                Some("text") => text.push_str(block["text"].as_str().ok_or_else(malformed)?),
                Some("tool_use") if !truncated => calls.push(Call {
                    id: block["id"].as_str().ok_or_else(malformed)?.into(),
                    name: block["name"].as_str().ok_or_else(malformed)?.into(),
                    args: block["input"].clone(),
                }),
                _ => {}
            }
        }
        json!({"role":"assistant","content":content})
    } else {
        let message = &value["choices"][0]["message"];
        if !message.is_object() {
            return Err(malformed());
        }
        if let Some(part) = ["reasoning_content", "reasoning"]
            .iter()
            .filter_map(|key| message[*key].as_str())
            .find(|s| !s.trim().is_empty())
        {
            thinking.push(part);
        }
        text.push_str(message["content"].as_str().unwrap_or_default());
        if !truncated && !message["tool_calls"].is_null() {
            for call in message["tool_calls"].as_array().ok_or_else(malformed)? {
                let f = &call["function"];
                let args = match &f["arguments"] {
                    Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
                    other => other.clone(),
                };
                calls.push(Call {
                    id: call["id"].as_str().ok_or_else(malformed)?.into(),
                    name: f["name"].as_str().ok_or_else(malformed)?.into(),
                    args,
                });
            }
        }
        let mut assistant = message.clone();
        assistant["role"] = json!("assistant");
        assistant
    };
    Ok(Reply {
        truncated,
        assistant,
        text,
        thinking: (!thinking.is_empty()).then(|| thinking.join("\n")),
        calls,
    })
}

fn trim_assistant_replay(content: &str) -> String {
    let total = content.chars().count();
    if total <= 4000 {
        return content.to_owned();
    }
    let head: String = content.chars().take(2600).collect();
    let tail: String = content.chars().skip(total - 1397).collect();
    format!("{head}\n…\n{tail}")
}

pub fn conversation(history: &[AiChatMessage], prompt: &str) -> Vec<Value> {
    let mut pairs: Vec<&[AiChatMessage]> = Vec::new();
    // Only replay complete pairs without pending approvals; preserve both headline and tail menu.
    for pair in history[history.len().saturating_sub(16)..].windows(2) {
        if soul::allowed_pair(pair)
            && pair[1].approvals.is_empty()
            && !pair[1].content.starts_with("模型服务暂不可用，当前为本地离线分析模式")
        {
            pairs.push(pair);
        }
    }
    // Ensure the replay slice starts with an explicit in-scope user turn so gateway policy
    // always initializes domain context before seeing short follow-ups like "1 go".
    if pairs.first().is_some_and(|first| !soul::is_in_scope_text(&first[0].content)) {
        if let Some(anchor) = history[..history.len().saturating_sub(16)]
            .windows(2)
            .rev()
            .find(|pair| {
                soul::allowed_pair(pair)
                    && pair[1].approvals.is_empty()
                    && !pair[1].content.starts_with("模型服务暂不可用，当前为本地离线分析模式")
                    && soul::is_in_scope_text(&pair[0].content)
            })
        {
            pairs.insert(0, anchor);
        } else {
            while pairs.first().is_some_and(|first| !soul::is_in_scope_text(&first[0].content)) {
                pairs.remove(0);
            }
        }
    }
    let mut messages = Vec::with_capacity(pairs.len() * 2 + 1);
    for pair in pairs {
        messages.push(json!({"role":"user","content":pair[0].content}));
        messages.push(json!({"role":"assistant","content":trim_assistant_replay(&pair[1].content)}));
    }
    messages.push(json!({"role":"user","content":prompt}));
    messages
}

impl AiEngine {
    pub fn test_connection(&self) -> Result<AiTestResult, AiError> {
        let cfg = self.config()?;
        let provider = Provider::new(&cfg)?;
        let start = Instant::now();
        let result = provider.complete("", &[json!({"role":"user","content":"Hi"})], true, |_| {});
        Ok(AiTestResult {
            ok: result.is_ok(),
            latency_ms: start.elapsed().as_millis() as u64,
            model: cfg.model,
            message: match result {
                Ok(_) => "模型连接成功".into(),
                Err(e) => e.to_string(),
            },
        })
    }
}
