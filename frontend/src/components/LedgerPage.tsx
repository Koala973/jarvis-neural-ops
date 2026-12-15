import { PageHeader } from "./PageHeader";
import { MODULE_BY_ID } from "../lib/navigation";
import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  BookCheck,
  History,
  LifeBuoy,
  RefreshCw,
  RotateCcw,
  X,
} from "lucide-react";
import { formatStampMs } from "../lib/format";
import {
  LedgerCategory,
  LedgerCheckpoint,
  LedgerEntry,
  LedgerSnapshot,
  LedgerStatus,
  RollbackOutcome,
} from "../types/protocol";

interface LedgerPageProps {
  snapshot: LedgerSnapshot | null;
  loading: boolean;
  busyKey: string | null;
  lastRollback: RollbackOutcome | null;
  focusEntryId: string | null;
  onRefresh: () => void;
  onRollbackEntry: (entryId: string) => void;
  onRollbackCheckpoint: (checkpointId: string) => void;
}

type StatusFilter = "all" | "active" | "rolled_back" | "failed";

const CATEGORY_LABEL: Record<LedgerCategory, string> = {
  registry: "注册表",
  power_plan: "电源方案",
  service: "系统服务",
  startup_item: "启动项",
  memory: "内存",
  process: "进程调度",
  cleaner: "深度清理",
  scene_preset: "场景预设",
  game_session: "游戏会话",
  gpu_preference: "显卡偏好",
  computer_use: "桌面操控",
};

const STATUS_META: Record<LedgerStatus, { label: string; badge: string }> = {
  pending: { label: "待执行", badge: "neutral" },
  applied: { label: "已生效", badge: "safe" },
  rolled_back: { label: "已回滚", badge: "moderate" },
  failed: { label: "失败", badge: "caution" },
};

const canRollback = (e: LedgerEntry) => e.reversible && e.status === "applied";

export const LedgerPage: React.FC<LedgerPageProps> = ({
  snapshot,
  loading,
  busyKey,
  lastRollback,
  focusEntryId,
  onRefresh,
  onRollbackEntry,
  onRollbackCheckpoint,
}) => {
  const [filter, setFilter] = useState<StatusFilter>("all");
  const [confirmCp, setConfirmCp] = useState<LedgerCheckpoint | null>(null);
  React.useEffect(() => {
    if (!confirmCp) return;
    const close = (e: KeyboardEvent) => {
      if (e.key === "Escape") setConfirmCp(null);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [confirmCp]);

  const [crashDismissed, setCrashDismissed] = useState(false);
  const focusRef = useRef<HTMLElement | null>(null);

  const entries = useMemo(
    () => [...(snapshot?.entries ?? [])].sort((a, b) => b.timestamp_ms - a.timestamp_ms),
    [snapshot]
  );

  const entryById = useMemo(() => {
    const map = new Map<string, LedgerEntry>();
    for (const e of entries) map.set(e.id, e);
    return map;
  }, [entries]);

  const stats = useMemo(
    () => ({
      total: entries.length,
      active: entries.filter(canRollback).length,
      checkpoints: snapshot?.checkpoints.length ?? 0,
      session: entries.filter((e) => e.session_id === snapshot?.session_id).length,
    }),
    [entries, snapshot]
  );

  const filtered = useMemo(
    () =>
      entries.filter((e) => {
        if (filter === "active") return canRollback(e);
        if (filter === "rolled_back") return e.status === "rolled_back";
        if (filter === "failed") return e.status === "failed";
        return true;
      }),
    [entries, filter]
  );

  const checkpoints = useMemo(
    () =>
      [...(snapshot?.checkpoints ?? [])].sort((a, b) => b.created_at_ms - a.created_at_ms),
    [snapshot]
  );

  const crash = snapshot?.last_crash_recovery ?? null;
  const showCrash = !!crash?.had_unclean_shutdown && !crashDismissed;
  const recoveredSession = crash?.had_unclean_shutdown ? crash.previous_session_id : null;

  useEffect(() => {
    if (focusEntryId && focusRef.current) {
      focusRef.current.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  }, [focusEntryId, snapshot]);

  const busy = busyKey !== null;

  const cpActiveCount = (cp: LedgerCheckpoint) =>
    cp.entry_ids.filter((id) => {
      const e = entryById.get(id);
      return e ? canRollback(e) : false;
    }).length;

  return (
    <div className="jv-page">
      <PageHeader
        code={MODULE_BY_ID.ledger.headerCode}
        title="安全账本"
        description="每一次系统改动先记账再执行 · 单条回滚 · 检查点整组逆序回滚 · 异常退出后自动崩溃自愈"
        actions={
          <button
            type="button"
            className="jv-btn jv-btn-outline jv-btn-sm"
            disabled={loading}
            onClick={onRefresh}
          >
            <RefreshCw size={12} /> {loading ? "读取中..." : "刷新账本"}
          </button>
        }
      />

      {!snapshot ? (
        <div className="jv-card jv-empty">
          <History size={16} />
          <span>{loading ? "正在读取安全账本…" : "尚未读取账本，点击右上角「刷新账本」。"}</span>
        </div>
      ) : (
        <>
          {/* Status strip */}
          <section className="jv-card jv-ledger-strip" aria-label="账本状态">
            <div className="jv-stat-box jv-ledger-session">
              <span className="jv-stat-label">当前会话</span>
              <span className="jv-mono jv-session-id" title={snapshot.session_id}>
                {snapshot.session_id}
              </span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">总记录</span>
              <span className="jv-stat-val">{stats.total}</span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">本会话</span>
              <span className="jv-stat-val">{stats.session}</span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">可回滚</span>
              <span className="jv-stat-val" style={{ color: "var(--jv-safe-ink)" }}>
                {stats.active}
              </span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">检查点</span>
              <span className="jv-stat-val">{stats.checkpoints}</span>
            </div>
          </section>

          {/* Crash self-healing report */}
          {showCrash && crash && (
            <section className="jv-card jv-crash-card" role="alert" aria-label="崩溃自愈报告">
              <div className="jv-card-head">
                <span className="jv-card-title">
                  <LifeBuoy size={13} /> 崩溃自愈报告
                </span>
                <button
                  type="button"
                  className="jv-icon-btn"
                  aria-label="收起崩溃自愈报告"
                  onClick={() => setCrashDismissed(true)}
                >
                  <X size={13} />
                </button>
              </div>
              <div className="jv-crash-body">
                <div className="jv-crash-figures">
                  <div>
                    <span className="jv-stat-label">自动还原</span>
                    <span className="jv-stat-val" style={{ color: "var(--jv-safe-ink)" }}>
                      {crash.recovered_count}
                    </span>
                  </div>
                  <div>
                    <span className="jv-stat-label">还原失败</span>
                    <span
                      className="jv-stat-val"
                      style={{ color: crash.failed_count > 0 ? "var(--jv-red-ink)" : undefined }}
                    >
                      {crash.failed_count}
                    </span>
                  </div>
                  <div className="jv-crash-session">
                    <span className="jv-stat-label">异常会话</span>
                    <span className="jv-mono">{crash.previous_session_id ?? "--"}</span>
                  </div>
                </div>
                {crash.messages.length > 0 && (
                  <ul className="jv-crash-log">
                    {crash.messages.map((m, i) => (
                      <li key={i}>{m}</li>
                    ))}
                  </ul>
                )}
              </div>
            </section>
          )}

          {/* Last rollback outcome */}
          {lastRollback && (
            <div className={`jv-hint-strip ${lastRollback.errors.length > 0 ? "danger" : ""}`}>
              <span>
                回滚结果：已回滚 <b>{lastRollback.rolled_back_ids.length}</b> 项
                {lastRollback.skipped_ids.length > 0 &&
                  ` · 跳过 ${lastRollback.skipped_ids.length} 项（不可逆或已回滚）`}
                {lastRollback.errors.length > 0 && ` · 失败 ${lastRollback.errors.length} 项`}
              </span>
              {lastRollback.errors.length > 0 && (
                <span className="jv-hint-errors">{lastRollback.errors.join("；")}</span>
              )}
            </div>
          )}

          {/* Checkpoints */}
          <section className="jv-group-block" aria-label="检查点">
            <div className="jv-group-head">
              <span className="jv-group-name">检查点 Checkpoints</span>
              <span className="jv-card-sub">场景切换与批量操作自动创建</span>
            </div>
            {checkpoints.length === 0 ? (
              <div className="jv-card jv-empty">
                <BookCheck size={16} />
                <span>暂无检查点。切换场景预设时会自动创建。</span>
              </div>
            ) : (
              <div className="jv-cp-grid">
                {checkpoints.map((cp) => {
                  const active = cpActiveCount(cp);
                  const rolling = busyKey === `cp:${cp.id}`;
                  return (
                    <div
                      key={cp.id}
                      className={`jv-card jv-cp-card ${cp.rolled_back ? "done" : ""}`}
                    >
                      <div className="jv-cp-top">
                        <span className="jv-cp-name" title={cp.name}>
                          {cp.name}
                        </span>
                        <span className={`jv-badge ${cp.rolled_back ? "moderate" : "safe"}`}>
                          {cp.rolled_back ? "已回滚" : "可回滚"}
                        </span>
                      </div>
                      <div className="jv-cp-meta">
                        <span className="jv-mono">{cp.id}</span>
                        <span>{formatStampMs(cp.created_at_ms)}</span>
                      </div>
                      <div className="jv-cp-foot">
                        <span>
                          {cp.entry_ids.length} 项改动 · {active} 项生效中
                        </span>
                        <button
                          type="button"
                          className="jv-btn jv-btn-outline jv-btn-sm"
                          disabled={busy || cp.rolled_back || active === 0}
                          onClick={() => setConfirmCp(cp)}
                        >
                          <RotateCcw size={12} />
                          {rolling ? "回滚中..." : "整组逆序回滚"}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* Timeline */}
          <section className="jv-group-block" aria-label="事务时间轴">
            <div className="jv-group-head">
              <span className="jv-group-name">事务时间轴</span>
              <div className="jv-chip-group">
                {(
                  [
                    ["all", "全部", stats.total],
                    ["active", "可回滚", stats.active],
                    ["rolled_back", "已回滚", entries.filter((e) => e.status === "rolled_back").length],
                    ["failed", "失败", entries.filter((e) => e.status === "failed").length],
                  ] as [StatusFilter, string, number][]
                ).map(([id, label, n]) => (
                  <button
                    key={id}
                    type="button"
                    className={`jv-filter-chip ${filter === id ? "active" : ""}`}
                    onClick={() => setFilter(id)}
                  >
                    {label}
                    <span className="jv-filter-count">{n}</span>
                  </button>
                ))}
              </div>
            </div>

            {filtered.length === 0 ? (
              <div className="jv-card jv-empty">
                <History size={16} />
                <span>当前筛选下没有账本记录。</span>
              </div>
            ) : (
              <ol className="jv-timeline">
                {filtered.map((e) => {
                  const st = STATUS_META[e.status];
                  const focused = e.id === focusEntryId;
                  const recovered =
                    recoveredSession !== null &&
                    e.session_id === recoveredSession &&
                    e.auto_restore_on_crash &&
                    e.status === "rolled_back";
                  const rolling = busyKey === `entry:${e.id}`;
                  return (
                    <li
                      key={e.id}
                      ref={focused ? (el) => { focusRef.current = el; } : undefined}
                      className={`jv-tl-item ${e.status} ${focused ? "focused" : ""}`}
                    >
                      <div className="jv-tl-time">
                        <span>{formatStampMs(e.timestamp_ms).slice(6)}</span>
                        <small>{formatStampMs(e.timestamp_ms).slice(0, 5)}</small>
                      </div>
                      <span className="jv-tl-node" aria-hidden="true" />
                      <div className="jv-card jv-tl-card">
                        <div className="jv-tl-head">
                          <div className="jv-tl-tags">
                            <span className="jv-tag cat">{CATEGORY_LABEL[e.category] ?? e.category}</span>
                            {recovered && <span className="jv-tag crash">崩溃自愈</span>}
                            {!recovered && e.auto_restore_on_crash && e.status === "applied" && (
                              <span className="jv-tag guard">崩溃保护</span>
                            )}
                            {e.session_id !== snapshot.session_id && (
                              <span className="jv-tag">历史会话</span>
                            )}
                            {e.checkpoint_id && (
                              <span className="jv-tag mono" title="所属检查点">
                                {e.checkpoint_id}
                              </span>
                            )}
                          </div>
                          <span className={`jv-badge ${st.badge}`}>{st.label}</span>
                        </div>

                        <div className="jv-tl-title">{e.title}</div>
                        <div className="jv-tl-target" title={e.target}>
                          {e.target}
                        </div>

                        <div className="jv-tl-diff">
                          <span className="jv-diff-old" title={e.previous_value ?? "无"}>
                            {e.previous_value ?? "—"}
                          </span>
                          <ArrowRight size={12} className="jv-compare-arrow" />
                          <span className="jv-diff-new" title={e.applied_value}>
                            {e.applied_value}
                          </span>
                        </div>

                        {e.error && (
                          <div className="jv-tl-error">
                            <AlertTriangle size={12} /> {e.error}
                          </div>
                        )}

                        <div className="jv-tl-foot">
                          <span className="jv-mono jv-tl-id">{e.id}</span>
                          {canRollback(e) ? (
                            <button
                              type="button"
                              className="jv-btn jv-btn-outline jv-btn-sm"
                              disabled={busy}
                              onClick={() => onRollbackEntry(e.id)}
                            >
                              <RotateCcw size={12} />
                              {rolling ? "回滚中..." : "一键回滚"}
                            </button>
                          ) : (
                            <span className="jv-tl-note">
                              {!e.reversible
                                ? "不可逆操作 · 仅记录"
                                : e.status === "rolled_back"
                                  ? "已恢复原值"
                                  : e.status === "failed"
                                    ? "执行失败，未改动系统"
                                    : "等待执行"}
                            </span>
                          )}
                        </div>
                      </div>
                    </li>
                  );
                })}
              </ol>
            )}
          </section>
        </>
      )}

      {confirmCp && (
        <div
          className="jv-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="确认整组回滚"
          onClick={() => setConfirmCp(null)}
        >
          <div className="jv-modal" onClick={(ev) => ev.stopPropagation()}>
            <div className="jv-card-title">
              <RotateCcw size={13} /> 确认整组逆序回滚
            </div>
            <p className="jv-modal-text">
              将按创建顺序的<b>倒序</b>还原检查点「{confirmCp.name}」中仍在生效的{" "}
              <b>{cpActiveCount(confirmCp)}</b> 项改动，已回滚或不可逆的条目会自动跳过。
            </p>
            <div className="jv-modal-list">
              {[...confirmCp.entry_ids].reverse().map((id) => {
                const e = entryById.get(id);
                if (!e) return null;
                return (
                  <div key={id} className="jv-modal-row">
                    <span className="jv-cell-clip">{e.title}</span>
                    <span className={`jv-badge ${STATUS_META[e.status].badge}`}>
                      {canRollback(e) ? "将回滚" : STATUS_META[e.status].label}
                    </span>
                  </div>
                );
              })}
            </div>
            <div className="jv-modal-actions">
              <button
                type="button"
                className="jv-btn jv-btn-outline jv-btn-sm"
                onClick={() => setConfirmCp(null)}
              >
                取消
              </button>
              <button
                type="button"
                className="jv-btn jv-btn-danger jv-btn-sm"
                onClick={() => {
                  const id = confirmCp.id;
                  setConfirmCp(null);
                  onRollbackCheckpoint(id);
                }}
              >
                <RotateCcw size={12} /> 确认回滚
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
