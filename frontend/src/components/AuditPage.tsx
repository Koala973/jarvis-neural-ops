import { CrashForensicsPanel } from "./CrashForensicsPanel";
import { Switch } from "./Switch";
import { PageHeader } from "./PageHeader";
import React, { useMemo, useState } from "react";
import {
  ArrowRight,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cpu,
  HardDrive,
  MemoryStick,
  Monitor,
  Power,
  ShieldCheck,
  Stethoscope,
  Wifi,
  Wrench,
} from "lucide-react";
import { formatDuration, formatStampMs } from "../lib/format";
import { BridgeMode } from "../lib/ipc";
import { CockpitPage, MODULE_BY_ID } from "../lib/navigation";
import {
  AuditDomain,
  AuditFinding,
  AuditFixResult,
  AuditReport,
  AuditSeverity,
} from "../types/protocol";

export interface AuditPageProps {
  isMac?: boolean;
  report: AuditReport | { error: string } | null;
  running: boolean;
  fixingActionId: string | null;
  fixResults: Record<string, AuditFixResult>;
  onRunAudit: () => void;
  onApplyFix: (finding: AuditFinding) => void;
  onOpenLedger: (entryId: string | null) => void;
  bridgeMode?: BridgeMode;
  isElevated?: boolean;
  onRelaunchElevated?: () => void;
  onNavigate?: (page: CockpitPage) => void;
  onAskAi?: (prompt: string) => void;
  notify?: (msg: string) => void;
}

type DomainFilter = "all" | AuditDomain;

const DOMAIN_ORDER: AuditDomain[] = [
  "platform_cpu",
  "memory",
  "display_gpu",
  "storage",
  "network",
  "startup_health",
];

const DOMAIN_META: Record<
  AuditDomain,
  { label: string; code: string; Icon: React.ComponentType<{ size?: number }> }
> = {
  platform_cpu: { label: "平台与 CPU", code: "CPU", Icon: Cpu },
  memory: { label: "内存", code: "MEM", Icon: MemoryStick },
  display_gpu: { label: "显示与显卡", code: "GPU", Icon: Monitor },
  storage: { label: "存储", code: "DISK", Icon: HardDrive },
  network: { label: "网络", code: "NET", Icon: Wifi },
  startup_health: { label: "启动与健康", code: "BOOT", Icon: Power },
};

const SEVERITY_META: Record<
  AuditSeverity,
  { label: string; code: string; badge: string; rank: number }
> = {
  critical: { label: "严重", code: "CRITICAL", badge: "caution", rank: 0 },
  warn: { label: "警告", code: "WARN", badge: "moderate", rank: 1 },
  info: { label: "提示", code: "INFO", badge: "neutral", rank: 2 },
  ok: { label: "正常", code: "OK", badge: "safe", rank: 3 },
};

function scoreTone(score: number): { cls: string; label: string } {
  if (score >= 85) return { cls: "good", label: "状态优良" };
  if (score >= 70) return { cls: "fair", label: "轻度隐患" };
  if (score >= 50) return { cls: "warn", label: "需要关注" };
  return { cls: "bad", label: "风险较高" };
}

const HealthGauge: React.FC<{ score: number | null; running: boolean }> = ({
  score,
  running,
}) => {
  const r = 52;
  const circ = 2 * Math.PI * r;
  const pct = score === null ? 0 : Math.max(0, Math.min(100, score)) / 100;
  const tone = score === null ? null : scoreTone(score);
  const ticks = Array.from({ length: 48 }, (_, i) => i);

  return (
    <div className={`jv-gauge ${tone ? tone.cls : "idle"} ${running ? "running" : ""}`}>
      <svg viewBox="0 0 136 136" aria-hidden="true">
        {ticks.map((i) => {
          const a = (i / ticks.length) * Math.PI * 2 - Math.PI / 2;
          const major = i % 6 === 0;
          const r1 = major ? 61 : 63;
          return (
            <line
              key={i}
              x1={68 + r1 * Math.cos(a)}
              y1={68 + r1 * Math.sin(a)}
              x2={68 + 66 * Math.cos(a)}
              y2={68 + 66 * Math.sin(a)}
              className={major ? "jv-gauge-tick major" : "jv-gauge-tick"}
            />
          );
        })}
        <circle cx="68" cy="68" r={r} className="jv-gauge-track" />
        <circle
          cx="68"
          cy="68"
          r={r}
          className="jv-gauge-fill"
          strokeDasharray={`${circ * pct} ${circ}`}
          transform="rotate(-90 68 68)"
        />
        {running && (
          <circle cx="68" cy="68" r={r - 9} className="jv-gauge-sweep" />
        )}
      </svg>
      <div className="jv-gauge-center">
        <span className="jv-gauge-num">
          {running ? "··" : score === null ? "--" : score}
        </span>
        <span className="jv-gauge-unit">
          {running ? "SCANNING" : tone ? tone.label : "待体检"}
        </span>
      </div>
    </div>
  );
};

export const AuditPage: React.FC<AuditPageProps> = ({
  isMac = false,
  report: attempt,
  bridgeMode, isElevated, onRelaunchElevated, onAskAi, onNavigate,
  running,
  fixingActionId,
  fixResults,
  onRunAudit,
  onApplyFix,
  onOpenLedger,
}) => {
  const [forensics, setForensics] = useState(() => {
    try {
      return new URLSearchParams(window.location.search).get("tab") === "crash";
    } catch {
      return false;
    }
  });
  const report = attempt && "findings" in attempt ? attempt : null;
  const [domain, setDomain] = useState<DomainFilter>("all");
  const [issuesOnly, setIssuesOnly] = useState(false);
  const [repairList, setRepairList] = useState<{ reportId: string; ids: Set<string> } | null>(null);
  const repairIds = repairList && repairList.reportId === report?.report_id ? repairList.ids : null;
  const filters = React.useRef<HTMLDivElement>(null);

  const selectDomain = (next: DomainFilter) => {
    setRepairList(null);
    setDomain(next);
  };
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});

  const domainStats = useMemo(() => {
    const stats = {} as Record<AuditDomain, { total: number; issues: number }>;
    for (const d of DOMAIN_ORDER) stats[d] = { total: 0, issues: 0 };
    for (const f of report?.findings ?? []) {
      const s = stats[f.domain];
      if (!s) continue;
      s.total += 1;
      if (f.severity === "warn" || f.severity === "critical") s.issues += 1;
    }
    return stats;
  }, [report]);

  const visible = useMemo(() => {
    const list = (report?.findings ?? []).filter((f) => {
      if (repairIds) return repairIds.has(f.id);
      if (domain !== "all" && f.domain !== domain) return false;
      if (issuesOnly && f.severity !== "warn" && f.severity !== "critical") return false;
      return true;
    });
    return list.sort(
      (a, b) =>
        SEVERITY_META[a.severity].rank - SEVERITY_META[b.severity].rank ||
        DOMAIN_ORDER.indexOf(a.domain) - DOMAIN_ORDER.indexOf(b.domain)
    );
  }, [domain, issuesOnly, report, repairIds]);

  const fixableOpen = useMemo(
    () =>
      (report?.findings ?? []).filter(
        (f) => f.fixable && f.fix_action_id && f.severity !== "ok" && !fixResults[f.id]?.applied
      ),
    [fixResults, report]
  );

  const header = (
    <PageHeader
      code={MODULE_BY_ID.audit.headerCode}
      title="体检与排障"
      description={
        forensics
          ? isMac
            ? "对照 macOS 系统诊断报告和安全账本，逐项核实崩溃线索。"
            : "对照 Windows 事件日志、转储和安全账本，逐项核实原因假设。"
          : "六维全机诊断 · 查看实测证据与修复建议，修复前先写入安全账本。"
      }
      actions={
        <div className="jv-header-actions">
          <div className="jv-mode-group" role="group" aria-label="诊断视图">
            {[false, true].map((crash) => (
              <button
                key={String(crash)}
                type="button"
                aria-pressed={forensics === crash}
                className={forensics === crash ? "jv-mode-btn active" : "jv-mode-btn"}
                onClick={() => setForensics(crash)}
              >
                {crash ? (isMac ? "诊断与崩溃日志" : "蓝屏与故障溯源") : "六维全机体检"}
              </button>
            ))}
          </div>
          {!forensics && (
            <button type="button" className="jv-btn jv-btn-primary" disabled={running} onClick={onRunAudit}>
              <Stethoscope size={14} />
              {running ? "六维体检进行中..." : report ? "重新体检" : "开始六维全机体检"}
            </button>
          )}
        </div>
      }
    />
  );

  if (forensics) {
    return (
      <div className="jv-page">
        {header}
        <CrashForensicsPanel key={bridgeMode} bridgeMode={bridgeMode} isElevated={isElevated}
          onRelaunchElevated={onRelaunchElevated} onOpenLedger={onOpenLedger} onAskAi={onAskAi} />
      </div>
    );
  }

  return (
    <div className="jv-page">
      {header}
      {attempt && "error" in attempt && !running && (
        <div className="jv-card jv-warning-ink" role="alert">体检失败 · {attempt.error}，可点击上方按钮重试。</div>
      )}

      {/* Tactical overview band */}
      <section
        className={`jv-card jv-audit-hero ${running ? "is-scanning" : ""}`}
        aria-label="体检总览"
      >
        {running && <div className="jv-scan-beam" aria-hidden="true" />}
        <HealthGauge score={report ? report.health_score : null} running={running} />

        <div className="jv-audit-hero-body">
          <div className="jv-sev-stats">
            {(["ok", "info", "warn", "critical"] as AuditSeverity[]).map((s) => {
              const n = report
                ? s === "ok"
                  ? report.ok_count
                  : s === "info"
                    ? report.info_count
                    : s === "warn"
                      ? report.warn_count
                      : report.critical_count
                : null;
              return (
                <div key={s} className={`jv-sev-stat ${s}`}>
                  <span className="jv-sev-stat-code">{SEVERITY_META[s].code}</span>
                  <span className="jv-sev-stat-num">{n === null ? "--" : n}</span>
                  <span className="jv-sev-stat-label">{SEVERITY_META[s].label}</span>
                </div>
              );
            })}
          </div>

          <div className="jv-domain-ticks" aria-label="六维扫描进度">
            {DOMAIN_ORDER.map((d, idx) => {
              const meta = DOMAIN_META[d];
              const st = domainStats[d];
              const state = running
                ? "scan"
                : !report
                  ? "idle"
                  : st.issues > 0
                    ? "issue"
                    : "clear";
              return (
                <div
                  key={d}
                  className={`jv-domain-tick ${state}`}
                  style={{ animationDelay: `${idx * 0.18}s` }}
                >
                  <meta.Icon size={12} />
                  <span className="jv-domain-tick-label">{meta.label}</span>
                  <span className="jv-domain-tick-val">
                    {running ? "··" : report ? (st.issues > 0 ? `${st.issues} 项` : "通过") : "--"}
                  </span>
                </div>
              );
            })}
          </div>

          <div className="jv-audit-meta">
            {running ? (
              <span>正在并发采集 CPU / 内存 / 显卡 / 存储 / 网络 / 启动六大维度的实测数据…</span>
            ) : report ? (
              <>
                <span>
                  报告 <b className="jv-mono" title={report.report_id}>#{report.report_id.slice(-6)}</b>
                </span>
                <span>
                  完成于 <b className="jv-mono">{formatStampMs(report.timestamp_ms)}</b>
                </span>
                <span>
                  耗时 <b className="jv-mono">{formatDuration(report.duration_ms)}</b>
                </span>
                {fixableOpen.length > 0 && (
                  <button type="button" className="jv-btn jv-btn-primary jv-btn-sm"
                    title="定位可修复项，逐项核对后执行"
                    onClick={() => {
                      setDomain("all");
                      setIssuesOnly(false);
                      setRepairList({ reportId: report.report_id, ids: new Set(fixableOpen.map(f => f.id)) });
                      requestAnimationFrame(() => filters.current?.scrollIntoView({ block: "start" }));
                    }}>
                    <Wrench size={13} /> 一键修复 ({fixableOpen.length} 项)
                  </button>
                )}
              </>
            ) : (
              <span>{attempt ? "未取得有效的体检结果。" : "尚未体检。体检只读采集系统状态，不会改动任何设置。"}</span>
            )}
          </div>
        </div>
      </section>

      {report && (
        <>
          {/* Filters */}
          <div ref={filters} className="jv-filter-row jv-audit-filters">
            <div className="jv-chip-group" role="tablist" aria-label="体检领域筛选">
              <button
                type="button"
                role="tab"
                aria-selected={!repairIds && domain === "all"}
                className={`jv-filter-chip ${!repairIds && domain === "all" ? "active" : ""}`}
                onClick={() => selectDomain("all")}
              >
                全部
                <span className="jv-filter-count">{report.findings.length}</span>
              </button>
              {DOMAIN_ORDER.map((d) => (
                <button
                  key={d}
                  type="button"
                  role="tab"
                  aria-selected={domain === d}
                  className={`jv-filter-chip ${domain === d ? "active" : ""}`}
                  onClick={() => selectDomain(d)}
                >
                  {DOMAIN_META[d].label}
                  <span className="jv-filter-count">{domainStats[d].total}</span>
                  {domainStats[d].issues > 0 && (
                    <strong className="jv-warning-ink">· {domainStats[d].issues} 告警</strong>
                  )}
                </button>
              ))}
            </div>

            <label className="jv-inline-toggle">
              <Switch checked={issuesOnly} onChange={value => { setRepairList(null); setIssuesOnly(value); }} size="sm" ariaLabel="仅看告警" />
              仅看告警
            </label>
          </div>

          {repairIds && (
            <div className="jv-hint-strip" role="status">
              <span>已定位 {repairIds.size} 项 · 待修复 {fixableOpen.length} 项{fixableOpen.length > 0 && "，核对建议后请逐项点击「一键安全修复」"}</span>
              <button type="button" className="jv-link-btn" onClick={() => selectDomain("all")}>查看全部</button>
            </div>
          )}
          {/* Findings */}
          {visible.length === 0 ? (
            <div className="jv-card jv-empty">
              <ShieldCheck size={18} color="var(--jv-safe-ink)" />
              <span>当前筛选条件下没有需要关注的项目。</span>
            </div>
          ) : (
            <div className="jv-finding-grid">
              {visible.map((f) => {
                const destination = ({ startup_health: "tuner", storage: "cleaner", display_gpu: "game" } as Partial<Record<AuditDomain, CockpitPage>>)[f.domain];
                const sev = SEVERITY_META[f.severity];
                const dm = DOMAIN_META[f.domain];
                const result = fixResults[f.id];
                const isOpen = !!expanded[f.id];
                const fixing = fixingActionId !== null && fixingActionId === f.fix_action_id;
                const fixedNow = result?.applied === true;
                return (
                  <article key={f.id} className={`jv-card jv-finding ${f.severity}`}>
                    <div className="jv-finding-top">
                      <span className={`jv-badge ${sev.badge}`}>
                        {sev.code} · {sev.label}
                      </span>
                      <span className="jv-finding-domain">
                        <dm.Icon size={11} /> {dm.label}
                      </span>
                      <span className="jv-finding-tags">
                        {f.requires_admin && <span className="jv-tag admin">需管理员</span>}
                        {f.requires_reboot && <span className="jv-tag reboot">需重启</span>}
                      </span>
                    </div>

                    <div className="jv-finding-title">{f.title}</div>
                    <p className="jv-finding-summary">{f.summary}</p>

                    <div className="jv-compare">
                      <div className="jv-compare-cell">
                        <span className="jv-compare-k">当前值</span>
                        <span className="jv-compare-v">{f.current_value || "--"}</span>
                      </div>
                      <ArrowRight size={13} className="jv-compare-arrow" />
                      <div className="jv-compare-cell target">
                        <span className="jv-compare-k">建议值</span>
                        <span className="jv-compare-v">{f.recommended_value || "--"}</span>
                      </div>
                    </div>

                    {isOpen && <pre className="jv-evidence">{f.evidence || "（无附加证据）"}</pre>}

                    {result && (
                      <div className={`jv-fix-result ${result.applied ? "ok" : "skip"}`}>
                        <div className="jv-fix-result-msg">
                          <CheckCircle2 size={13} />
                          <span>{result.message}</span>
                        </div>
                        <div className="jv-fix-result-meta">
                          {result.requires_reboot && (
                            <span className="jv-tag reboot">重启后生效</span>
                          )}
                          {result.ledger_entry_id && (
                            <button
                              type="button"
                              className="jv-link-btn"
                              onClick={() => onOpenLedger(result.ledger_entry_id)}
                            >
                              账本 <span className="jv-mono">{result.ledger_entry_id}</span> · 查看 / 回滚
                              <ChevronRight size={12} />
                            </button>
                          )}
                        </div>
                      </div>
                    )}

                    <div className="jv-finding-foot">
                      <button
                        type="button"
                        className="jv-link-btn muted"
                        aria-expanded={isOpen}
                        onClick={() =>
                          setExpanded((prev) => ({ ...prev, [f.id]: !prev[f.id] }))
                        }
                      >
                        {isOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                        {isOpen ? "收起实测证据" : "查看实测证据"}
                      </button>

                      {destination && onNavigate && (
                        <button type="button" className="jv-link-btn" onClick={() => onNavigate(destination)}>
                          前往{MODULE_BY_ID[destination].label} <ChevronRight size={12} />
                        </button>
                      )}
                      {f.fixable && f.fix_action_id && f.severity !== "ok" && (
                        <button
                          type="button"
                          className="jv-btn jv-btn-primary jv-btn-sm"
                          disabled={running || fixing || fixedNow || fixingActionId !== null}
                          onClick={() => onApplyFix(f)}
                        >
                          <Wrench size={12} />
                          {fixing ? "安全修复中..." : fixedNow ? "已修复" : "一键安全修复"}
                        </button>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </>
      )}

      {!report && !running && (
        <section className="jv-card jv-audit-intro">
          <div className="jv-card-head">
            <span className="jv-card-title">六大诊断维度</span>
            <span className="jv-card-sub">READ-ONLY PROBE</span>
          </div>
          <div className="jv-intro-grid">
            {DOMAIN_ORDER.map((d) => {
              const meta = DOMAIN_META[d];
              return (
                <div key={d} className="jv-intro-cell">
                  <meta.Icon size={15} />
                  <div>
                    <div className="jv-intro-name">{meta.label}</div>
                    <div className="jv-intro-code">{meta.code}</div>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}
    </div>
  );
};
