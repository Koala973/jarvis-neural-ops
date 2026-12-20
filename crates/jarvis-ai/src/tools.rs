use super::*;
use jarvis_protocol::{
    AiApprovalStatus,
    CleanRiskLevel::{self, *},
};
use serde_json::{json, Value};

pub const READS: [(&str, &str); 8] = [
    ("get_telemetry", "查看实时硬件状态"),
    ("run_audit", "运行系统体检"),
    ("scan_cleaner", "扫描可清理分类与风险"),
    ("get_tuner_state", "查询电源计划、场景、启动项和进程"),
    ("get_ledger", "查询变更账本与可回滚记录"),
    (
        "analyze_bsod_crashes",
        "分析近期 Windows 蓝屏、异常重启、显卡掉驱动及崩溃事件",
    ),
    (
        "inspect_desktop_windows",
        "只读查看当前桌面可见窗口、屏幕分辨率与前台状态（敏感标题自动脱敏）",
    ),
    (
        "inspect_settings_ui",
        "通过 Windows UI Automation 只读探测已打开的 Windows 设置或显卡控制面板控件",
    ),
];

struct Action {
    name: &'static str,
    title: &'static str,
    risk: CleanRiskLevel,
    reversible: bool,
    fields: Value,
}

fn actions() -> Vec<Action> {
    let id = json!({"type":"string","minLength":1});
    let flag = json!({"type":"boolean"});
    vec![
        Action {
            name: "execute_clean",
            title: "清理所选缓存分类",
            risk: Caution,
            reversible: false,
            fields: json!({"category_ids":{"type":"array","items":id,"minItems":1},
                "scan_id":{"type":"string","minLength":1,"description":"使用 scan_cleaner 返回的 scan_id，仅处理该次扫描命中的文件"},
                "mode":{"type":"string","enum":["recycle_bin","permanent","dry_run"]},
                "extra_paths":{"type":"array","items":id,"maxItems":0}}),
        },
        Action {
            name: "apply_audit_fix",
            title: "应用体检修复",
            risk: Moderate,
            reversible: true,
            fields: json!({"action_id":{"type":"string","enum":[
                "fix_game_dvr_off","fix_network_throttling","fix_fth_disable","fix_high_perf_power",
                "fix_dns_flush","fix_memory_trim","fix_delivery_opt_local","fix_accessibility_hotkeys_off"
            ]}}),
        },
        Action {
            name: "set_power_plan",
            title: "切换电源计划",
            risk: Moderate,
            reversible: true,
            fields: json!({"guid":id}),
        },
        Action {
            name: "purge_memory",
            title: "释放内存",
            risk: Moderate,
            reversible: false,
            fields: json!({"include_standby":flag}),
        },
        Action {
            name: "apply_scene_preset",
            title: "切换系统场景",
            risk: Safe,
            reversible: true,
            fields: json!({"preset":{"type":"string","enum":["balanced","focus","performance","quiet"]}}),
        },
        Action {
            name: "set_startup_item_enabled",
            title: "修改启动项",
            risk: Moderate,
            reversible: true,
            fields: json!({"id":id,"enabled":flag}),
        },
        Action {
            name: "set_process_suppressed",
            title: "调整进程节能限制",
            risk: Moderate,
            reversible: true,
            fields: json!({"pid":{"type":"integer","minimum":1,"maximum":u32::MAX},"suppressed":flag}),
        },
        Action {
            name: "rollback_ledger_entry",
            title: "回滚账本记录",
            risk: Caution,
            reversible: false,
            fields: json!({"entry_id":id}),
        },
        Action {
            name: "cu_open_windows_settings",
            title: "打开 Windows 系统设置页",
            risk: Safe,
            reversible: false,
            fields: json!({"uri":{"type":"string","enum":[
                "ms-settings:display-advanced",
                "ms-settings:display-advancedgraphics",
                "ms-settings:display",
                "ms-settings:gaming-gamemode",
                "ms-settings:gaming-gamedvr",
                "ms-settings:powersleep",
                "ms-settings:startupapps",
                "ms-settings:windowsdefender",
                "ms-settings:delivery-optimization",
                "ms-settings:easeofaccess-keyboard",
                "ms-settings:storagepolicies",
                "ms-settings:network-status"
            ]}}),
        },
        Action {
            name: "cu_operate_ui_control",
            title: "操控系统设置/显卡面板控件",
            risk: Caution,
            reversible: false,
            fields: json!({
                "process_name":{"type":"string","enum":[
                    "SystemSettings.exe",
                    "nvcplui.exe",
                    "RadeonSoftware.exe",
                    "control.exe",
                    "msconfig.exe"
                ]},
                "control_name":id,
                "window_title":{"type":"string","minLength":1,"maxLength":4095},
                "control_type":{"type":"string","enum":["CheckBox","Button","ComboBox","ListItem","RadioButton","TabItem","MenuItem","Slider","Custom"]},
                "expected_state":{"type":"string","enum":["On","Off","Indeterminate"],"description":"使用探测到的 toggle_state，状态变化时中止"},
                "action":{"type":"string","enum":["invoke","toggle","select","focus"]}
            }),
        },
        Action {
            name: "cu_manage_window",
            title: "调整应用窗口状态",
            risk: Safe,
            reversible: false,
            fields: json!({
                "process_name":id,
                "action":{"type":"string","enum":["focus","minimize","maximize","restore","close_settings"]}
            }),
        },
    ]
}

fn optional(name: &str, field: &str) -> bool {
    (name == "execute_clean" && field == "scan_id")
        || (name == "cu_operate_ui_control"
            && matches!(field, "window_title" | "control_type" | "expected_state"))
}

pub fn schemas(anthropic: bool) -> Vec<Value> {
    let make = |name: &str, description: &str, properties: Value| {
        let required: Vec<_> = properties
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| !optional(name, k))
            .collect();
        let schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
        if anthropic {
            json!({"name":name,"description":description,"input_schema":schema})
        } else {
            json!({"type":"function","function":{"name":name,"description":description,"parameters":schema}})
        }
    };
    READS
        .iter()
        .map(|(name, title)| make(name, title, json!({})))
        .chain(
            actions()
                .into_iter()
                .map(|a| make(a.name, &format!("申请用户审批：{}", a.title), a.fields)),
        )
        .collect()
}

fn valid(field: &Value, value: &Value) -> bool {
    if let Some(options) = field["enum"].as_array() {
        return options.contains(value);
    }
    match field["type"].as_str() {
        Some("string") => value.as_str().is_some_and(|s| {
            !s.trim().is_empty()
                && !s.chars().any(char::is_control)
                && field["maxLength"]
                    .as_u64()
                    .is_none_or(|max| s.encode_utf16().count() <= max as usize)
        }),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value
            .as_u64()
            .is_some_and(|v| (1..=u32::MAX as u64).contains(&v)),
        Some("array") => value.as_array().is_some_and(|items| {
            if field["maxItems"] == 0 {
                items.is_empty()
            } else {
                !items.is_empty() && items.iter().all(|item| valid(&field["items"], item))
            }
        }),
        _ => false,
    }
}

fn action(name: &str, args: &Value) -> Result<Action, AiError> {
    let action = actions()
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| AiError::Invalid("不支持的审批工具".into()))?;
    let fields = action.fields.as_object().unwrap();
    if !args.as_object().is_some_and(|obj| {
        obj.keys().all(|k| fields.contains_key(k))
            && fields.iter().all(|(k, f)| match obj.get(k) {
                Some(value) => valid(f, value),
                None => optional(name, k),
            })
    }) {
        return Err(AiError::Invalid(format!("{name} 的参数不符合要求")));
    }
    Ok(action)
}
pub fn validate(name: &str, args: &Value) -> Result<(), AiError> {
    action(name, args).map(drop)
}

pub fn approval(name: &str, mut args: Value) -> Result<AiPendingApproval, AiError> {
    if let Some(obj) = args.as_object_mut() {
        match name {
            "purge_memory" => {
                obj.entry("include_standby").or_insert(json!(false));
            }
            "execute_clean" => {
                obj.entry("extra_paths").or_insert(json!([]));
                if obj.get("scan_id").is_some_and(Value::is_null) {
                    obj.remove("scan_id");
                }
            }
            _ => {}
        }
    }
    let mut a = action(name, &args)?;
    match name {
        "apply_audit_fix" => match args["action_id"].as_str() {
            Some("fix_game_dvr_off") => a.title = "关闭 Game DVR 录制",
            Some("fix_delivery_opt_local") => {
                a.title = "关闭传递优化公网 P2P 上传";
                a.risk = Caution;
            }
            Some("fix_accessibility_hotkeys_off") => {
                a.title = "关闭辅助功能快捷键弹窗";
                a.risk = Safe;
            }
            Some("fix_network_throttling") => {
                a.title = "取消多媒体网络限流";
                a.risk = Caution;
            }
            Some("fix_fth_disable") => {
                a.title = "禁用容错堆";
                a.risk = Caution;
            }
            Some("fix_dns_flush") => {
                a.title = "刷新 DNS 缓存";
                a.reversible = false;
            }
            Some("fix_memory_trim") => {
                a.title = "释放内存";
                a.reversible = false;
            }
            Some("fix_high_perf_power") => a.title = "切换高性能电源计划",
            _ => {}
        },
        "apply_scene_preset" => {
            a.title = match args["preset"].as_str() {
                Some("focus") => "切换到专注模式",
                Some("performance") => "切换到性能模式",
                Some("quiet") => "切换到安静模式",
                _ => "切换到平衡模式",
            }
        }
        "execute_clean" if args["mode"] == "permanent" => a.title = "永久删除所选分类的文件",
        "execute_clean" if args["mode"] == "dry_run" => {
            a.title = "预演清理";
            a.risk = Safe;
        }
        "execute_clean" => a.title = "将所选分类文件移入回收站",
        "purge_memory" if args["include_standby"] == true => {
            a.title = "释放内存并清空待机列表";
            a.risk = Caution;
        }
        "set_startup_item_enabled" => {
            a.title = if args["enabled"] == true {
                "启用启动项"
            } else {
                "禁用启动项"
            }
        }
        "set_process_suppressed" => {
            a.title = if args["suppressed"] == true {
                "限制进程性能"
            } else {
                "解除进程限制"
            }
        }
        "cu_open_windows_settings" => a.title = "桌面操控 · 打开 Windows 系统设置页",
        "cu_operate_ui_control" => a.title = "桌面操控 · 操作白名单设置控件",
        "cu_manage_window" => a.title = "桌面操控 · 调整窗口状态",
        _ => {}
    }
    let impact = match args["preset"].as_str() {
        Some("focus") => {
            a.risk = Moderate;
            "将限制部分后台进程并释放内存，内存操作无法回滚。"
        }
        Some("performance") => {
            a.risk = Caution;
            "将调整电源计划并清空待机内存，内存操作无法回滚。"
        }
        Some("quiet") => "将调整电源计划并限制部分后台进程。",
        Some("balanced") => "将调整电源计划并解除进程限制。",
        _ => "",
    };
    let description = if name == "execute_clean" {
        let scope = args["scan_id"].as_str().map_or_else(
            || "执行时按规则重新扫描".to_owned(),
            |id| format!("仅处理扫描快照 {id} 中的文件"),
        );
        format!(
            "{}。所选分类为 {}。{scope}。",
            a.title, args["category_ids"]
        )
    } else {
        format!("确认后执行「{}」。{impact}操作参数为 {args}", a.title)
    };
    Ok(AiPendingApproval {
        id: format!("apr_{}", agent::id()?),
        tool_name: name.into(),
        title: a.title.into(),
        description,
        risk: a.risk,
        reversible: a.reversible,
        arguments_json: args.to_string(),
        status: AiApprovalStatus::Pending,
        result_message: None,
        ledger_entry_id: None,
    })
}

#[test]
fn approval_binds_optional_fields_strictly() {
    let name = "cu_operate_ui_control";
    let args = json!({"process_name":"SystemSettings.exe","control_name":"测试","action":"toggle","control_type":"CheckBox","expected_state":"Off","window_title":"设置"});
    assert_eq!(
        serde_json::from_str::<Value>(&approval(name, args.clone()).unwrap().arguments_json)
            .unwrap(),
        args
    );
    for (field, value) in [
        ("window_title", json!("x\n")),
        ("window_title", Value::Null),
        ("control_type", json!("Edit")),
        ("expected_state", json!("true")),
        ("extra", json!("Off")),
    ] {
        let mut invalid = args.clone();
        invalid[field] = value;
        assert!(validate(name, &invalid).is_err());
    }
    let schema = schemas(true)
        .into_iter()
        .find(|s| s["name"] == name)
        .unwrap();
    let required = schema["input_schema"]["required"].as_array().unwrap();
    assert_eq!(required.len(), 3);
    for key in ["process_name", "control_name", "action"] {
        assert!(required.contains(&json!(key)));
    }
}
