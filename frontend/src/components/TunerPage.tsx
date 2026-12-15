import { Switch } from "./Switch";
import { PageHeader } from "./PageHeader";
import { MODULE_BY_ID } from "../lib/navigation";
import React, { useMemo, useState } from "react";
import {
  BatteryCharging,
  ChevronRight,
  Cpu,
  Leaf,
  Lock,
  MemoryStick,
  Moon,
  RefreshCw,
  Rocket,
  Scale,
  Search,
  ShieldCheck,
  Target,
} from "lucide-react";
import { formatBytes } from "../lib/format";
import { callDaemonRpc } from "../lib/ipc";
import {
  MemoryPurgeResult,
  ScenePresetId,
  TunerActionResult,
  TunerSnapshot,
} from "../types/protocol";

interface TunerPageProps {
  isElevated?: boolean;
  snapshot: TunerSnapshot | null;
  loading: boolean;
  busyKey: string | null;
  lastPurge: MemoryPurgeResult | null;
  lastAction: TunerActionResult | null;
  onRefresh: () => void;
  onApplyScene: (preset: ScenePresetId) => void;
  onSetPowerPlan: (guid: string) => void;
  onPurgeMemory: (includeStandby: boolean) => void;
  onToggleStartup: (id: string, enabled: boolean) => void;
  onToggleSuppress: (pid: number, suppressed: boolean) => void;
  onOpenLedger: (entryId: string | null) => void;
}

const SCENES: {
  id: ScenePresetId;
  code: string;
  name: string;
  en: string;
  desc: string;
  Icon: React.ComponentType<{ size?: number }>;
}[] = [
  {
    id: "balanced",
    code: "01",
    name: "均衡",
    en: "BALANCED",
    desc: "日常默认 · 平衡电源方案，解除后台抑制",
    Icon: Scale,
  },
  {
    id: "focus",
    code: "02",
    name: "专注",
    en: "FOCUS",
    desc: "后台非核心进程 EcoQoS 降级，并释放冗余工作集内存",
    Icon: Target,
  },
  {
    id: "performance",
    code: "03",
    name: "性能",
    en: "PERFORMANCE",
    desc: "切换高性能/卓越性能电源方案，并执行内存与 Standby 释放",
    Icon: Rocket,
  },
  {
    id: "quiet",
    code: "04",
    name: "静音",
    en: "QUIET",
    desc: "节能电源档压低功耗与风扇，重负载降级",
    Icon: Moon,
  },
];

function splitLocation(location: string): { hive: string; rest: string } {
  const idx = location.indexOf("\\");
  if (idx <= 0) return { hive: location || "--", rest: "" };
  const hive = location.slice(0, idx).toUpperCase();
  const tail = location.slice(idx + 1);
  const short = tail.includes("WOW6432Node") ? "WOW6432Node · Run" : tail.split("\\").pop() ?? tail;
  return { hive, rest: short };
}

function matchScene(snapshot: TunerSnapshot): ScenePresetId | null {
  const suppressed = snapshot.suppressed_pids.length > 0 || snapshot.processes.some(p => p.suppressed);
  // Focus leaves the power plan unchanged. Performance does not undo EcoQoS.
  if (suppressed && snapshot.active_scene === "focus") return "focus";
  const plan = snapshot.power_plans.find((p) => p.active);
  if (!plan) return null;
  const presets = [
    ["performance", /^(e9a42b02-d5df-448d-aa00-03f14749eb61|8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c|高性能|卓越性能|ultimate performance|high performance)$/i],
    ["quiet", /^(a1841308-3541-4fab-bc81-f71556f20b4a|节能|省电|power saver)$/i],
    ["balanced", /^(381b4222-f694-41f0-9685-ff5bb260df2e|平衡|均衡|balanced)$/i],
  ] as const;
  const preset = presets.find(([, re]) => re.test(plan.guid.trim().replace(/[{}]/g, "")))
    ?? presets.find(([, re]) => re.test(plan.name.trim()));
  if (preset?.[0] === "balanced" && suppressed) return "focus";
  return preset?.[0] ?? null;
}

function startupSource(command: string) {
  const path = /^\s*(?:"([^"]+)"|(.+?\.(?:exe|cmd|bat|com|ps1|vbs))(?=\s|$))/i.exec(command);
  return (path?.[1] ?? path?.[2] ?? "").split(/[\\/]/).slice(-2).join(" / ");
}

const PlanGuid: React.FC<{ guid: string }> = ({ guid }) => {
  const [feedback, setFeedback] = useState("");
  React.useEffect(() => {
    if (!feedback) return;
    const timer = window.setTimeout(() => setFeedback(""), 1800);
    return () => window.clearTimeout(timer);
  }, [feedback]);
  return (
    <button type="button" className="jv-plan-guid" title={`${guid} · 点击复制`}
      aria-label={`复制电源方案 GUID ${guid}`}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(guid);
          setFeedback("已复制");
        } catch {
          setFeedback("复制失败");
        }
      }}>
      {feedback || `${guid.slice(0, 8)}…${guid.slice(-4)}`}
    </button>
  );
};

export const TunerPage: React.FC<TunerPageProps> = ({
  isElevated,
  snapshot,
  loading,
  busyKey,
  lastPurge,
  lastAction,
  onRefresh,
  onApplyScene,
  onSetPowerPlan,
  onPurgeMemory,
  onToggleStartup,
  onToggleSuppress,
  onOpenLedger,
}) => {
  const [tab, setTab] = useState<"startup" | "process">("startup");
  const [includeStandby, setIncludeStandby] = useState(true);
  const [startupQuery, setStartupQuery] = useState("");
  const [procQuery, setProcQuery] = useState("");

  const busy = busyKey !== null;
  const [daemonAdmin, setDaemonAdmin] = useState<boolean>();
  React.useEffect(() => {
    if (!snapshot || isElevated !== undefined) return;
    let current = true;
    setDaemonAdmin(undefined);
    void callDaemonRpc({ type: "get_status" }).then(({ response }) => {
      if (current && response.type === "status") setDaemonAdmin(response.payload.is_elevated);
    }).catch(() => { /* No live daemon in demo mode. */ });
    return () => { current = false; };
  }, [snapshot, isElevated]);
  const admin = isElevated ?? daemonAdmin;
  const matched = snapshot && matchScene(snapshot);
  const activePlan = snapshot?.power_plans.find(p => p.active);

  const memUsed = snapshot
    ? Math.max(0, snapshot.memory_total_bytes - snapshot.memory_available_bytes)
    : 0;
  const memPct =
    snapshot && snapshot.memory_total_bytes > 0
      ? (memUsed / snapshot.memory_total_bytes) * 100
      : 0;

  const startupItems = useMemo(() => {
    const q = startupQuery.trim().toLowerCase();
    const list = snapshot?.startup_items ?? [];
    if (!q) return list;
    return list.filter(
      (s) =>
        s.name.toLowerCase().includes(q) ||
        s.command.toLowerCase().includes(q) ||
        s.location.toLowerCase().includes(q)
    );
  }, [snapshot, startupQuery]);

  const processes = useMemo(() => {
    const q = procQuery.trim().toLowerCase();
    const list = [...(snapshot?.processes ?? [])].sort(
      (a, b) => b.memory_bytes - a.memory_bytes
    );
    if (!q) return list;
    return list.filter(
      (p) => p.name.toLowerCase().includes(q) || String(p.pid).includes(q)
    );
  }, [procQuery, snapshot]);

  const enabledStartup = snapshot?.startup_items.filter((s) => s.enabled).length ?? 0;
  const suppressedCount = snapshot?.suppressed_pids.length ?? 0;

  return (
    <div className="jv-page">
      <PageHeader
        code={MODULE_BY_ID.tuner.headerCode}
        title="设备调优"
        description="场景预设 · 电源方案 · 内存释放 · 启动项与后台进程治理 —— 每一步先记账后执行，可随时回滚"
        actions={
          <div className="jv-header-actions">
            {snapshot && (
              <span className="jv-mono-chip">
                <ShieldCheck size={12} /> 保护规则 {snapshot.protected_rule_count} 条
              </span>
            )}
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              disabled={loading}
              onClick={onRefresh}
            >
              <RefreshCw size={12} /> {loading ? "读取中..." : "刷新状态"}
            </button>
          </div>
        }
      />

      {!snapshot ? (
        <div className="jv-card jv-empty">
          <RefreshCw size={16} />
          <span>{loading ? "正在读取本机调优状态…" : "尚未读取调优状态，点击右上角「刷新状态」。"}</span>
        </div>
      ) : (
        <>
          {!matched && (
            <div className="jv-hint-strip">
              {activePlan ? `当前为自定义方案 · ${activePlan.name}` : "未读取到活动电源方案"} · 已抑制 {suppressedCount} 个进程
            </div>
          )}
          <section className="jv-scene-grid" aria-label="场景预设">
            {SCENES.map((s) => {
              const active = matched === s.id;
              const switching = busyKey === `scene:${s.id}`;
              return (
                <button
                  key={s.id}
                  type="button"
                  className={`jv-scene-card ${active ? "active" : ""}`}
                  disabled={busy}
                  aria-pressed={active}
                  onClick={() => onApplyScene(s.id)}
                >
                  <div className="jv-scene-top">
                    <span className="jv-scene-icon">
                      <s.Icon size={16} />
                    </span>
                    <span className="jv-scene-code">
                      {s.code} · {s.en}
                    </span>
                  </div>
                  <div className="jv-scene-name">
                    {s.name}
                    {active && <span className="jv-badge safe">当前匹配</span>}
                  </div>
                  <div className="jv-scene-desc">{s.desc}</div>
                  <div className="jv-scene-foot">
                    {switching ? "切换中，正在写入检查点…" : active ? `${activePlan?.name ?? "电源方案未知"} · 抑制 ${suppressedCount} 个进程` : "点击一键切换"}
                  </div>
                </button>
              );
            })}
          </section>

          {lastAction?.checkpoint_id && (
            <div className="jv-hint-strip">
              <span>
                {lastAction.message}
                <span className="jv-mono"> · 检查点 {lastAction.checkpoint_id}</span>
              </span>
              <button
                type="button"
                className="jv-link-btn"
                onClick={() => onOpenLedger(lastAction.ledger_entry_id)}
              >
                前往安全账本回滚 <ChevronRight size={12} />
              </button>
            </div>
          )}

          {/* Dual control columns */}
          <div className="jv-tuner-cols">
            <section className="jv-card" aria-label="电源方案">
              <div className="jv-card-head">
                <span className="jv-card-title">
                  <BatteryCharging size={13} /> 电源方案
                </span>
                <span className="jv-card-sub">{snapshot.power_plans.length} PLANS</span>
              </div>
              <div className="jv-plan-list">
                {snapshot.power_plans.map((p) => (
                  <div key={p.guid} className={`jv-plan-row ${p.active ? "active" : ""}`}>
                    <span className="jv-plan-mark" aria-hidden="true" />
                    <div className="jv-plan-info">
                      <span className="jv-plan-name">{p.name}</span>
                      <PlanGuid guid={p.guid} />
                    </div>
                    {p.active ? (
                      <span className="jv-badge safe">当前</span>
                    ) : (
                      <button
                        type="button"
                        className="jv-btn jv-btn-outline jv-btn-sm"
                        disabled={busy}
                        onClick={() => onSetPowerPlan(p.guid)}
                      >
                        {busyKey === `plan:${p.guid}` ? "切换中..." : "切换"}
                      </button>
                    )}
                  </div>
                ))}
                {snapshot.power_plans.length === 0 && (
                  <div className="jv-muted-line">未读取到电源方案</div>
                )}
              </div>
            </section>

            <section className="jv-card" aria-label="内存释放">
              <div className="jv-card-head">
                <span className="jv-card-title">
                  <MemoryStick size={13} /> 内存与 Standby 释放
                </span>
                <span className="jv-card-sub">{memPct.toFixed(0)}% USED</span>
              </div>

              <div className="jv-mem-figures">
                <div>
                  <span className="jv-stat-label">已用</span>
                  <span className="jv-mem-num">{formatBytes(memUsed)}</span>
                </div>
                <div>
                  <span className="jv-stat-label">可用</span>
                  <span className="jv-mem-num safe">
                    {formatBytes(snapshot.memory_available_bytes)}
                  </span>
                </div>
                <div>
                  <span className="jv-stat-label">总量</span>
                  <span className="jv-mem-num">{formatBytes(snapshot.memory_total_bytes)}</span>
                </div>
              </div>
              <div className="jv-bar-track jv-bar-lg">
                <div
                  className={`jv-bar-fill ${memPct >= 85 ? "accent" : memPct >= 70 ? "warn" : ""}`}
                  style={{ width: `${Math.min(100, memPct)}%` }}
                />
              </div>

              <div className="jv-mem-actions">
                <div>
                  <label className="jv-inline-toggle">
                    <Switch size="sm" checked={includeStandby} onChange={setIncludeStandby} ariaLabel="含 Standby 深度释放" />
                    含 Standby 深度释放
                  </label>
                  <div className={`jv-standby-note ${admin ? "jv-safe-ink" : "jv-muted-line"}`}>
                    {admin ? "管理员守护已在线，可直接执行" : admin === false ? "守护权限不足，深度释放需管理员" : "深度释放需管理员权限"}
                  </div>
                </div>
                <button
                  type="button"
                  className="jv-btn jv-btn-primary jv-btn-sm"
                  disabled={busy}
                  onClick={() => onPurgeMemory(includeStandby)}
                >
                  <Leaf size={12} />
                  {busyKey === "purge"
                    ? "释放中..."
                    : includeStandby
                      ? "深度释放内存"
                      : "清理工作集"}
                </button>
              </div>

              {lastPurge && (
                <div className="jv-purge-result">
                  <div className="jv-purge-head">
                    <span className="jv-purge-num">
                      +{Math.round(lastPurge.reclaimed_bytes / (1024 * 1024)).toLocaleString()}
                      <small> MB</small>
                    </span>
                    <span className="jv-purge-sub">
                      {formatBytes(lastPurge.before_available_bytes)} →{" "}
                      {formatBytes(lastPurge.after_available_bytes)} 可用 · 裁剪{" "}
                      {lastPurge.trimmed_processes} 个进程
                      {lastPurge.standby_purged ? " · Standby 已清空" : ""}
                    </span>
                  </div>
                  <p className="jv-purge-note">{lastPurge.note}</p>
                </div>
              )}
            </section>
          </div>

          {/* Governance tabs */}
          <div className="jv-tabs" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={tab === "startup"}
              className={`jv-tab ${tab === "startup" ? "active" : ""}`}
              onClick={() => setTab("startup")}
            >
              启动项管理 ({enabledStartup}/{snapshot.startup_items.length})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "process"}
              className={`jv-tab ${tab === "process" ? "active" : ""}`}
              onClick={() => setTab("process")}
            >
              后台进程治理 EcoQoS ({suppressedCount} 抑制)
            </button>
          </div>

          {tab === "startup" ? (
            <section className="jv-card" aria-label="启动项管理">
              <div className="jv-table-toolbar">
                <div className="jv-search">
                  <Search size={13} />
                  <input
                    className="jv-search-input"
                    placeholder="搜索启动项名称、命令或注册表位置"
                    value={startupQuery}
                    onChange={(e) => setStartupQuery(e.target.value)}
                  />
                </div>
                <span className="jv-card-sub">禁用前自动备份原注册表值至账本，可随时还原</span>
              </div>
              <div className="jv-table-wrap">
                <table className="jv-table jv-table-fixed jv-startup-table">
                  <colgroup>
                    <col style={{ width: "18%" }} />
                    <col style={{ width: "146px" }} />
                    <col />
                    <col style={{ width: "76px" }} />
                  </colgroup>
                  <thead>
                    <tr>
                      <th>名称</th>
                      <th>位置</th>
                      <th>启动命令</th>
                      <th>启用</th>
                    </tr>
                  </thead>
                  <tbody>
                    {startupItems.map((s) => {
                      const loc = splitLocation(s.location);
                      const source = startupSource(s.command);
                      return (
                        <tr key={s.id} className={s.enabled ? "" : "is-off"}>
                          <td>
                            <div className="jv-cell-main" title={s.name}>
                              {s.name}
                            </div>
                            {s.requires_admin && (
                              <span className="jv-tag admin">需管理员</span>
                            )}
                          </td>
                          <td title={s.location}>
                            <div className="jv-cell-loc">
                              <span className={`jv-hive ${loc.hive === "HKLM" ? "lm" : "cu"}`}>
                                {loc.hive}
                              </span>
                              <span className="jv-cell-clip">{loc.rest}</span>
                            </div>
                          </td>
                          <td title={s.command}>
                            {source && <span className="jv-cell-clip jv-startup-source">{source}</span>}
                            <span className="jv-cell-clip jv-mono">{s.command}</span>
                          </td>
                          <td title={s.enabled ? "已启用" : "已禁用"}>
                            <Switch
                              checked={s.enabled}
                              disabled={busy}
                              ariaLabel={`${s.enabled ? "禁用" : "启用"}启动项 ${s.name}`}
                              onChange={(next) => onToggleStartup(s.id, next)}
                            />
                          </td>
                        </tr>
                      );
                    })}
                    {startupItems.length === 0 && (
                      <tr>
                        <td colSpan={4} className="jv-muted-line">
                          没有匹配的启动项
                        </td>
                      </tr>
                    )}
                  </tbody>
                </table>
              </div>
            </section>
          ) : (
            <section className="jv-card" aria-label="后台进程治理">
              <div className="jv-table-toolbar">
                <div className="jv-search">
                  <Search size={13} />
                  <input
                    className="jv-search-input"
                    placeholder="搜索进程名或 PID"
                    value={procQuery}
                    onChange={(e) => setProcQuery(e.target.value)}
                  />
                </div>
                <span className="jv-card-sub">
                  EcoQoS 只降低调度优先级与能耗，不终止进程；受保护进程禁止抑制
                </span>
              </div>
              <div className="jv-table-wrap">
                <table className="jv-table jv-table-fixed">
                  <colgroup>
                    <col style={{ width: "72px" }} />
                    <col style={{ width: "22%" }} />
                    <col style={{ width: "96px" }} />
                    <col style={{ width: "72px" }} />
                    <col />
                    <col style={{ width: "84px" }} />
                  </colgroup>
                  <thead>
                    <tr>
                      <th>PID</th>
                      <th>进程</th>
                      <th>内存</th>
                      <th>CPU</th>
                      <th>保护状态</th>
                      <th>EcoQoS</th>
                    </tr>
                  </thead>
                  <tbody>
                    {processes.map((p) => (
                      <tr key={p.pid} className={p.suppressed ? "is-eco" : ""}>
                        <td className="jv-mono">{p.pid}</td>
                        <td>
                          <div className="jv-cell-main" title={p.name}>
                            <Cpu size={11} /> {p.name}
                          </div>
                        </td>
                        <td className="jv-mono">{formatBytes(p.memory_bytes)}</td>
                        <td className="jv-mono">{p.cpu_usage_pct.toFixed(1)}%</td>
                        <td>
                          {p.protected ? (
                            <div className="jv-protect" title={p.protection_reason ?? undefined}>
                              <span className="jv-badge caution">
                                <Lock size={10} /> 受保护
                              </span>
                              <span className="jv-cell-clip">
                                {p.protection_reason ?? "系统关键进程"}
                              </span>
                            </div>
                          ) : p.suppressed ? (
                            <span className="jv-badge moderate">
                              <Leaf size={10} /> 效率模式
                            </span>
                          ) : (
                            <span className="jv-badge neutral">可治理</span>
                          )}
                        </td>
                        <td>
                          <Switch
                            checked={p.suppressed}
                            disabled={busy || p.protected}
                            ariaLabel={
                              p.protected
                                ? `${p.name} 受保护，禁止抑制`
                                : `${p.suppressed ? "解除" : "启用"} ${p.name} 的 EcoQoS 抑制`
                            }
                            onChange={(next) => onToggleSuppress(p.pid, next)}
                          />
                        </td>
                      </tr>
                    ))}
                    {processes.length === 0 && (
                      <tr>
                        <td colSpan={6} className="jv-muted-line">
                          没有匹配的进程
                        </td>
                      </tr>
                    )}
                  </tbody>
                </table>
              </div>
            </section>
          )}
        </>
      )}
    </div>
  );
};
