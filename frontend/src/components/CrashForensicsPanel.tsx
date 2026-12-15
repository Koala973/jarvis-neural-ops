import { useEffect, useState } from "react";
import { analyzeCrashes, type BridgeMode } from "../lib/ipc";
import type { CrashAnalysisReport, CrashIncident, CrashSourceStatus } from "../types/protocol";

interface Props {
  bridgeMode?: BridgeMode;
  isElevated?: boolean;
  onRelaunchElevated?: () => void;
  onOpenLedger: (entryId: string | null) => void;
  onAskAi?: (prompt: string) => void;
}

function example(days: number): CrashAnalysisReport {
  const now = Date.now();
  const time = (hours: number) => now - hours * 3600000;
  const base = {
    params_hex: [],
    dump_path: null,
    build_version: null,
    modules: [],
    ledger_links: [],
    hypotheses: [],
  };
  return {
    generated_at_ms: now,
    duration_ms: 186,
    lookback_days: days,
    is_elevated: true,
    minidump_dir: "C:\\Windows\\Minidump",
    minidump_files_found: 1,
    summary_headline: "近 " + days + " 天 · 1 次蓝屏，1 次应用崩溃",
    sources: [
      { source: "system_event_log", status: "ok", detail: "BugCheck 1001 · 1 条" },
      { source: "application_event_log", status: "ok", detail: "Application Error 1000 · 1 条" },
      { source: "minidump_dir", status: "ok", detail: "已解析 1 份转储" },
    ],
    incidents: [
      {
        ...base,
        id: "demo-bsod",
        kind: "bsod",
        severity: "critical",
        occurred_at_ms: time(3),
        time_range_label: "约 3 小时前",
        source_channel: "System",
        provider: "BugCheck",
        event_id: 1001,
        code_hex: "0x00000116",
        code_name: "VIDEO_TDR_FAILURE",
        summary: "显示驱动超时后未能恢复，系统触发错误检查。",
        modules: [
          {
            name: "nvlddmkm.sys",
            base_hex: null,
            size_bytes: null,
            version: null,
            likely_culprit: true,
            note: "转储中出现的显示驱动模块",
          },
        ],
        hypotheses: [
          {
            title: "显卡驱动或硬件稳定性异常",
            confidence: "medium",
            summary: "图形负载下的超时可能与驱动版本、温度或供电有关。",
            evidence: ["事件 1001 与转储停止代码一致", "转储涉及显示驱动模块"],
            counterevidence: ["模块出现无法证明驱动本身有缺陷，缺少事发温度记录。"],
            recommended_steps: ["记录当前显卡驱动版本与复现负载", "恢复默认频率后观察，再单独验证驱动版本"],
          },
        ],
        ledger_links: [
          {
            entry_id: "demo-gpu",
            category: "gpu_preference",
            title: "示例游戏 · 独显偏好",
            window_label: "事发前 18 分钟",
            still_active: false,
            reversible: true,
            note: "示例改动已回滚",
          },
        ],
      },
      {
        ...base,
        id: "demo-app",
        kind: "app_crash",
        severity: "warn",
        occurred_at_ms: time(26),
        time_range_label: "约 26 小时前",
        source_channel: "Application",
        provider: "Application Error",
        event_id: 1000,
        code_hex: "0xC0000005",
        code_name: "ACCESS_VIOLATION",
        summary: "应用访问无效地址后退出。",
        modules: [
          {
            name: "GameClient.exe",
            base_hex: null,
            size_bytes: null,
            version: null,
            likely_culprit: false,
            note: "故障进程",
          },
        ],
        hypotheses: [
          {
            title: "应用或扩展异常",
            confidence: "low",
            summary: "目前只有单次进程退出记录。",
            evidence: ["Application Error 1000 记录访问冲突"],
            counterevidence: ["缺少调用栈，不能定位具体组件。"],
            recommended_steps: ["检查应用文件完整性", "关闭第三方扩展后逐项复测"],
          },
        ],
      },
    ],
  };
}

const channels = [
  { label: "System 事件日志", match: /system/i },
  { label: "Application 崩溃日志", match: /application|app_log|app_event/i },
  { label: "Minidump 目录", match: /mini.?dump|dump_dir/i },
];

function sourcesFor(sources: CrashSourceStatus[]) {
  const rest = new Set(sources);
  const rows = channels.map(({ label, match }) => {
    const item = sources.find((s) => match.test(s.source) && !/custom/i.test(s.source));
    if (item) rest.delete(item);
    return { label, status: item?.status ?? "unknown", detail: item?.detail };
  });
  return [
    ...rows,
    ...Array.from(rest, (s) => ({ ...s, label: s.source === "custom_dump" ? "导入转储" : s.source })),
  ];
}

const labels: Record<string, string> = {
  ok: "可读",
  available: "可用",
  denied: "拒绝访问",
  absent: "未找到",
  empty: "无记录",
  error: "读取失败",
  no_match: "无匹配",
  unsupported: "不支持",
  unknown: "未报告",
  high: "高",
  medium: "中",
  low: "低",
  critical: "严重",
  warn: "警告",
  warning: "警告",
  info: "提示",
  fatal: "致命",
};

// Send only diagnostic fields. Never forward dump paths, log prose, IDs or addresses.
function promptFor(incident: CrashIncident, demo: boolean) {
  const data = {
    example: demo,
    code: /^0x[0-9a-f]{1,16}$/i.test(incident.code_hex ?? "") ? incident.code_hex : null,
    event: incident.event_id,
    kind: ["bsod", "app_crash", "unexpected_shutdown", "whea", "display", "storage", "minidump"].includes(
      incident.kind
    )
      ? incident.kind
      : "other",
    moduleCount: incident.modules.length,
    suspectModule: incident.modules.some((m) => m.likely_culprit),
    hypotheses: incident.hypotheses.map((h) => ({
      confidence: labels[h.confidence] ?? "未知",
      supporting: h.evidence.length,
      contrary: h.counterevidence.length,
    })),
    nearby: incident.ledger_links
      .slice(0, 4)
      .map((l) => ({ category: l.category, active: l.still_active, reversible: l.reversible })),
  };
  return (
    "请根据以下脱敏故障摘要分析最可能原因、反证及安全验证顺序。账本仅时间相邻，请勿自动定责或执行变更。\n" +
    JSON.stringify(data)
  );
}

export function CrashForensicsPanel({
  bridgeMode,
  isElevated,
  onRelaunchElevated,
  onOpenLedger,
  onAskAi,
}: Props) {
  const online = bridgeMode === "online";
  const [path, setPath] = useState("");
  const [query, setQuery] = useState({ days: 30, dump: "" });
  const [report, setReport] = useState<CrashAnalysisReport | null>(null);
  const [error, setError] = useState("");
  const invalid = path.trim() && !/^[a-z]:[\\/].+\.dmp$/i.test(path.trim());
  useEffect(() => {
    let current = true;
    setError("");
    setReport(null);
    if (online) {
      analyzeCrashes(query.days, query.dump || null)
        .then(({ payload }) => {
          if (current) setReport(payload);
        })
        .catch((err) => {
          if (current) setError(err instanceof Error ? err.message : "读取失败，请重新扫描");
        });
    } else {
      setReport(example(query.days));
    }
    return () => {
      current = false;
    };
  }, [query, online]);

  const rows = sourcesFor(report?.sources ?? []);
  return (
    <section className="jv-forensics" aria-label="蓝屏与故障溯源">
      <div className="jv-card">
        {!online && <p className="jv-warning-ink">离线演示 · 以下为示例报告，未读取本机日志或转储。</p>}
        <form
          className="jv-permission"
          onSubmit={(e) => {
            e.preventDefault();
            if (!invalid) setQuery({ days: query.days, dump: path.trim() });
          }}
        >
          <div className="jv-mode-group" aria-label="时间范围" role="group">
            {[7, 30, 90].map((days) => (
              <button
                key={days}
                type="button"
                aria-pressed={query.days === days}
                className={query.days === days ? "jv-mode-btn active" : "jv-mode-btn"}
                onClick={() => setQuery({ days, dump: "" })}
              >
                {days} 天
              </button>
            ))}
          </div>
          <input
            className="jv-input"
            disabled={!online}
            aria-label="本地转储路径"
            value={path}
            placeholder="可选 · 粘贴本地 .dmp 文件完整路径"
            onChange={(e) => setPath(e.target.value)}
          />
          <button className="jv-btn jv-btn-primary" disabled={!!invalid || (!report && !error)}>
            {path.trim() ? "分析转储" : "重新扫描"}
          </button>
        </form>
        {invalid && (
          <span role="alert" className="jv-warning-ink">
            请输入带盘符的本地 .dmp 文件路径
          </span>
        )}
        {error && (
          <p role="alert" className="jv-warning-ink">
            {error}
          </p>
        )}
        {!report && !error && <p role="status">正在读取事件日志和转储…</p>}
        {report && (
          <>
            <h2>{report.summary_headline}</h2>
            {query.dump && <p>已请求分析 · {query.dump.split(/[\\/]/).pop()}（手动导入不受回溯天数限制）</p>}
            <div className="jv-crash-sources">
              {rows.map(({ label, status, detail }) => (
                <div key={label}>
                  <strong>{label}</strong>{" "}
                  <span className={status === "ok" ? "jv-safe-ink" : "jv-warning-ink"}>
                    {labels[status] ?? status}
                  </span>
                  <p>{detail}</p>
                </div>
              ))}
            </div>
            {rows[2].status === "denied" && !(isElevated ?? report.is_elevated) && (
              <div className="jv-permission jv-warning-ink">
                普通权限无法读取内核转储。也可手动复制 .dmp 到可读目录，在上方导入。
                <button
                  className="jv-btn jv-btn-outline"
                  disabled={!onRelaunchElevated}
                  onClick={onRelaunchElevated}
                >
                  以管理员提权重启读取
                </button>
              </div>
            )}
          </>
        )}
      </div>
      {report?.incidents.map((item) => (
        <article className="jv-card jv-incident" key={item.id}>
          <div className="jv-crash-meta">
            <strong className={item.severity === "critical" ? "jv-critical-ink" : "jv-warning-ink"}>
              {labels[item.severity] ?? item.severity}
            </strong>
            {new Date(item.occurred_at_ms).toLocaleString()} · {item.time_range_label}
            <span>
              {item.source_channel} / {item.provider} {item.event_id}
            </span>
          </div>
          <h2 className="jv-mono">
            {item.code_hex} {item.code_name || item.kind}
          </h2>
          <p>{item.summary}</p>
          {item.modules.map((m, i) => (
            <div key={i} className="jv-crash-module">
              <span className={m.likely_culprit ? "jv-warning-ink" : ""}>
                {m.likely_culprit ? "疑似模块" : "加载模块"}
              </span>
              <code>
                {m.name} {m.version}
              </code>{" "}
              {m.note}
            </div>
          ))}
          {item.hypotheses.map((h, i) => (
            <section key={i} className="jv-hypothesis">
              <strong>
                原因假设 {i + 1} · {h.title}
              </strong>
              　置信度 {labels[h.confidence] ?? h.confidence}
              <p>{h.summary}</p>
              <dl>
                <dt>支持证据</dt>
                <dd>{h.evidence.join("；") || "暂无直接证据"}</dd>
                <dt>反证与边界</dt>
                <dd>{h.counterevidence.join("；") || "尚未排除其他原因"}</dd>
                <dt>验证步骤</dt>
                <dd>
                  <ol>
                    {h.recommended_steps.map((step, n) => (
                      <li key={n}>{step}</li>
                    ))}
                  </ol>
                </dd>
              </dl>
            </section>
          ))}
          <strong>安全账本关联 · 时间相邻，非自动定责</strong>
          {!item.ledger_links.length && <p>附近未发现关联改动。</p>}
          {item.ledger_links.map((link) => (
            <div key={link.entry_id} className="jv-permission">
              {link.window_label} · {link.title} · {link.note}
              {link.still_active && link.reversible && (
                <button className="jv-link-btn" onClick={() => onOpenLedger(link.entry_id)}>
                  07 安全账本 · 查看与回滚
                </button>
              )}
            </div>
          ))}
          <button
            className="jv-btn jv-btn-outline jv-btn-sm"
            disabled={!onAskAi}
            onClick={() => onAskAi?.(promptFor(item, !online))}
          >
            交由 Jarvis AI 深度溯源
          </button>
        </article>
      ))}
    </section>
  );
}
