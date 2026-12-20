import React, { useMemo, useState } from "react";
import {
  Ban,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  Loader2,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import { AiApprovalStatus, AiPendingApproval, CleanRiskLevel } from "../types/protocol";

interface AiApprovalCardProps {
  approval: AiPendingApproval;
  busy: boolean;
  locked: boolean;
  onResolve: (approvalId: string, approve: boolean) => void;
  onOpenLedger: (entryId: string) => void;
  onSwitchToRecycleBin?: (approval: AiPendingApproval) => void;
}

const RISK_LABEL: Record<CleanRiskLevel, string> = {
  safe: "安全",
  moderate: "中等",
  caution: "谨慎",
};

const STATUS_LABEL: Record<AiApprovalStatus, string> = {
  pending: "待确认",
  approved: "执行中",
  executed: "已执行",
  rejected: "已跳过",
  failed: "执行失败",
  uncertain: "结果未知",
  expired: "已失效",
};

const DESKTOP_TOOLS = new Set(["cu_open_windows_settings", "cu_operate_ui_control", "cu_manage_window"]);

// Keep these display names aligned with jarvis-computer-use/src/settings.rs.
const SETTINGS_PAGES = new Map([
  ["ms-settings:display-advanced", "高级显示设置（刷新率）"],
  ["ms-settings:display-advancedgraphics", "图形设置（HAGS 与每应用 GPU）"],
  ["ms-settings:display", "屏幕分辨率与缩放"],
  ["ms-settings:gaming-gamemode", "Windows 游戏模式"],
  ["ms-settings:gaming-gamedvr", "游戏录制与截图"],
  ["ms-settings:powersleep", "电源与睡眠"],
  ["ms-settings:startupapps", "开机启动应用"],
  ["ms-settings:windowsdefender", "Windows 安全中心与内核隔离"],
  ["ms-settings:delivery-optimization", "传递优化"],
  ["ms-settings:easeofaccess-keyboard", "键盘辅助功能（粘滞键与筛选键）"],
  ["ms-settings:storagepolicies", "存储感知与临时文件策略"],
  ["ms-settings:network-status", "网络与 Internet 状态"],
]);

const DESKTOP_ACTIONS = new Map([
  ["invoke", "点击"], ["toggle", "切换开关"], ["select", "选择"], ["focus", "聚焦"],
  ["minimize", "最小化"], ["maximize", "最大化"], ["restore", "还原"], ["close_settings", "关闭设置窗口"],
]);

function desktopTarget(args: Record<string, unknown> | null) {
  const { uri, process_name, window_title, hwnd_hex, control_name, action } = args ?? {};
  return [
    typeof uri === "string" && uri && `打开 ${SETTINGS_PAGES.get(uri) ?? uri}`,
    typeof process_name === "string" && process_name && `进程 ${process_name}`,
    typeof window_title === "string" && window_title && `窗口「${window_title}」`,
    typeof hwnd_hex === "string" && hwnd_hex && `句柄 ${hwnd_hex}`,
    typeof control_name === "string" && control_name && `控件「${control_name}」`,
    typeof action === "string" && action && (DESKTOP_ACTIONS.get(action) ?? action),
  ].filter(Boolean).join(" · ") || "无法识别操作目标，请核对调用参数";
}

function cleanApprovalDescription(desc: string): string {
  return desc.replace(/\s*操作参数为\s*\{[\s\S]*$/, "").trim();
}

function prettyJson(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

export const AiApprovalCard: React.FC<AiApprovalCardProps> = ({
  approval,
  busy,
  locked,
  onResolve,
  onOpenLedger,
  onSwitchToRecycleBin,
}) => {
  const [showArgs, setShowArgs] = useState(false);
  const args = useMemo(() => prettyJson(approval.arguments_json), [approval.arguments_json]);
  const parsedArgs = useMemo(() => {
    try {
      return JSON.parse(approval.arguments_json) as Record<string, unknown>;
    } catch {
      return null;
    }
  }, [approval.arguments_json]);
  const cleanDesc = useMemo(
    () => (approval.description ? cleanApprovalDescription(approval.description) : ""),
    [approval.description]
  );
  const isPermanentClean =
    approval.tool_name === "execute_clean" && parsedArgs?.mode === "permanent";
  const categoryCount = Array.isArray(parsedArgs?.category_ids)
    ? parsedArgs.category_ids.length
    : null;
  const pending = approval.status === "pending";
  const isDesktop = DESKTOP_TOOLS.has(approval.tool_name);
  const RiskIcon = approval.risk === "safe" ? ShieldCheck : ShieldAlert;

  return (
    <article
      className={`jv-approval risk-${approval.risk} status-${approval.status}`}
      aria-label={`审批：${approval.title}`}
    >
      <div className="jv-approval-top">
        <div className="jv-approval-tags">
          {isDesktop && <span className="jv-tag jv-cu-badge">桌面实景代办</span>}
          <span className={`jv-badge ${approval.risk}`}>
            <RiskIcon size={11} /> {RISK_LABEL[approval.risk]}
          </span>
          <span className="jv-tag mono">{approval.tool_name}</span>
          <span className={`jv-tag ${approval.reversible ? "crash" : "reboot"}`}>
            {approval.reversible ? (
              <>
                <RotateCcw size={10} /> 可回滚
              </>
            ) : (
              "不可回滚"
            )}
          </span>
        </div>
        <span className={`jv-approval-status ${approval.status}`}>
          {busy && <Loader2 size={11} className="jv-spin" />}
          {busy ? "处理中" : STATUS_LABEL[approval.status]}
        </span>
      </div>

      <div className="jv-approval-title">{approval.title}</div>
      {isDesktop && <div className="jv-cu-target">{desktopTarget(parsedArgs)}</div>}
      {cleanDesc && (
        <p className="jv-approval-desc">
          {cleanDesc}
          {categoryCount !== null && `（共 ${categoryCount} 个缓存分类）`}
        </p>
      )}

      <button
        type="button"
        className="jv-approval-args-toggle"
        aria-expanded={showArgs}
        onClick={() => setShowArgs((v) => !v)}
      >
        {showArgs ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        调用参数
      </button>
      {showArgs && <pre className="jv-approval-args">{args}</pre>}

      {pending ? (
        <div className="jv-approval-actions">
          <button
            type="button"
            className="jv-btn jv-btn-primary jv-btn-sm"
            disabled={busy || locked}
            onClick={() => onResolve(approval.id, true)}
          >
            <CheckCircle2 size={12} /> {isDesktop ? "确认代办并执行" : "确认执行并记账"}
          </button>
          {isPermanentClean && onSwitchToRecycleBin && (
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              disabled={busy || locked}
              onClick={() => onSwitchToRecycleBin(approval)}
            >
              <RotateCcw size={12} /> 改用移入回收站
            </button>
          )}
          <button
            type="button"
            className="jv-btn jv-btn-outline jv-btn-sm"
            disabled={busy || locked}
            onClick={() => onResolve(approval.id, false)}
          >
            <Ban size={12} /> 跳过 / 不执行
          </button>
          <span className="jv-approval-hint">确认前不会对系统做任何修改</span>
        </div>
      ) : (
        <div className={`jv-approval-result ${approval.status}`}>
          <span className="jv-approval-result-msg">
            {approval.status === "executed" ? (
              <CheckCircle2 size={13} />
            ) : approval.status === "failed" || approval.status === "uncertain" ? (
              <CircleAlert size={13} />
            ) : (
              <Ban size={13} />
            )}
            <span>
              {approval.result_message ??
                (approval.status === "rejected"
                  ? "已拒绝，未对系统做任何修改。"
                  : approval.status === "uncertain"
                    ? "执行超时或中断，结果未知，请重新探测核实后再操作。"
                    : approval.status === "expired"
                      ? "审批已过期或目标窗口已变化，请重新探测并发起新审批。"
                      : STATUS_LABEL[approval.status])}
            </span>
          </span>
          {approval.ledger_entry_id && (
            <button
              type="button"
              className="jv-link-btn"
              onClick={() => onOpenLedger(approval.ledger_entry_id!)}
            >
              安全账本 · {approval.ledger_entry_id} →
            </button>
          )}
        </div>
      )}
    </article>
  );
};
