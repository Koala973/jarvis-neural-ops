import { PageHeader } from "./PageHeader";
import { RegistryHygieneTab } from "./RegistryHygieneTab";
import { SoftwareUninstallerTab } from "./SoftwareUninstallerTab";
import { getDiskSlimSummary, type BridgeMode } from "../lib/ipc";
import "../cleaner-deep.css";
import { MODULE_BY_ID } from "../lib/navigation";
import React, { useMemo, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  FileSearch,
  HardDrive,
  PackageMinus,
  ShieldCheck,
  Link2,
  Radar,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { formatBytes, formatDuration, formatEpoch } from "../lib/format";
import {
  CleanDeleteMode,
  CleanExecuteRequest,
  CleanExecuteResult,
  CleanRiskLevel,
  CleanScanResult,
  DiskSlimSummary,
  LargeFileScanResult,
} from "../types/protocol";

export interface CleanerPageProps {
  isMac?: boolean;
  bridgeMode?: BridgeMode;
  deleteMode: CleanDeleteMode;
  scanning: boolean;
  executing: boolean;
  scanResult: CleanScanResult | null;
  selectedIds: string[];
  executeResult: CleanExecuteResult | null;
  largeScanning: boolean;
  largeResult: LargeFileScanResult | null;
  onChangeMode: (mode: CleanDeleteMode) => void;
  onRunScan: () => void;
  onToggleCategory: (id: string) => void;
  onSelectGroup: (ids: string[], checked: boolean) => void;
  onExecuteClean: (req: CleanExecuteRequest) => void;
  onScanLargeFiles: (rootPath: string, minSizeMb: number, limit: number) => void;
  onNotify: (msg: string) => void;
  isElevated?: boolean;
  onRelaunchElevated?: () => void;
}

const MODE_LABELS: Record<
  CleanDeleteMode,
  { title: string; subtitle: string; danger?: boolean }
> = {
  dry_run: {
    title: "仅预览 (DryRun)",
    subtitle: "仅统计演练，不改动磁盘文件",
  },
  recycle_bin: {
    title: "移入回收站（默认）",
    subtitle: "可从 Windows 回收站随时恢复",
  },
  permanent: {
    title: "彻底删除 (Permanent)",
    subtitle: "不可恢复，高危确认后直接擦除",
    danger: true,
  },
};

const RISK_LABEL: Record<CleanRiskLevel, string> = {
  safe: "Safe · 安全",
  moderate: "Moderate · 中等",
  caution: "Caution · 谨慎",
};

const GROUP_NAMES = new Map([
  ["system", "系统临时缓存"], ["graphics", "图形与着色器缓存"],
  ["browser", "浏览器缓存"], ["dev", "开发工具缓存"], ["apps", "应用软件缓存"],
]);
const GROUP_ORDER = [...GROUP_NAMES.values(), "系统", "缓存", "浏览器", "开发工具", "常用软件"];

function groupName(group: string) {
  return GROUP_NAMES.get(group.trim().toLowerCase()) ?? (group.trim() || "其他");
}

const tabs = [
  { id: "categories", label: "缓存瘦身", icon: HardDrive, description: "查看系统空间占用，按分类预览并清理缓存。" },
  { id: "large", label: "大文件排行", icon: FileSearch, description: "指定目录与大小阈值，逐项确认要处理的文件。" },
  { id: "apps", label: "强力卸载与痕迹清除", icon: PackageMinus, description: "通过官方卸载器移除软件，再检查残留文件与注册表键。" },
  { id: "registry", label: "安全注册表体检", icon: ShieldCheck, description: "核对缺失目标，按需清理失效项。" },
] as const;

const exampleDisk: DiskSlimSummary = {
  hiberfil_bytes: 6 * 1024 ** 3, pagefile_bytes: 4 * 1024 ** 3,
  winsxs_bytes: 12.3 * 1024 ** 3, downloads_installers_bytes: 2450 * 1024 ** 2,
  downloads_installers_count: 9, hibernation_enabled: true,
};

function DiskOverview({ demo, isMac }: { demo: boolean; isMac: boolean }) {
  const [data, setData] = useState<DiskSlimSummary | null>(demo ? exampleDisk : null);
  const [error, setError] = useState("");
  const [refresh, setRefresh] = useState(0);
  React.useEffect(() => {
    if (demo) return;
    let live = true;
    setError("");
    setData(null);
    getDiskSlimSummary().then(({ payload }) => {
      if (live) setData(payload);
    }).catch(e => {
      if (live) setError("无法读取系统空间占用 · " + String(e));
    });
    return () => { live = false; };
  }, [demo, refresh]);
  const stats = isMac
    ? ([
        ["系统盘总容量", "Macintosh HD", data?.total_bytes, "APFS 根卷总容量"],
        ["系统盘可用空间", "Available", data?.available_bytes, "实时可用余量"],
        [
          "下载目录安装包",
          ".dmg / .pkg",
          data?.downloads_installers_bytes,
          data ? data.downloads_installers_count + " 个 · 核对后再删除旧安装包" : "核对后再删除旧安装包",
        ],
      ] as const)
    : ([
        ["休眠文件", "hiberfil.sys", data?.hiberfil_bytes, data?.hibernation_enabled === false ? "休眠已关闭，无需手动处理" : "关闭休眠会影响快速启动"],
        ["虚拟内存", "pagefile.sys", data?.pagefile_bytes, "建议保留系统自动管理"],
        ["系统组件存储", "WinSxS", data?.winsxs_bytes, "使用系统磁盘清理，切勿手动删除"],
        ["下载目录安装包", ".exe / .msi", data?.downloads_installers_bytes, data ? data.downloads_installers_count + " 个 · 核对后再删除旧版本" : "核对后再删除旧版本"],
      ] as const);
  return (
    <section className="jv-card" aria-label="系统空间大户概览">
      <div className="jv-card-head">
        <span className="jv-card-title">系统空间大户{demo && " · 离线演示"}</span>
        <span className="deep-muted">仅供参考，不计入缓存清理</span>
        {!demo && <button className="jv-btn jv-btn-sm jv-btn-outline" disabled={!data && !error}
          onClick={() => setRefresh(value => value + 1)}>{!data && !error ? "读取中…" : "刷新"}</button>}
      </div>
      {error && <div className="deep-error" role="alert">{error}</div>}
      <div className="deep-disk">
        {stats.map(([title, file, size, hint]) => (
          <div key={file}>
            <div>{title} <span className="deep-muted jv-mono">{file}</span></div>
            <strong className="jv-stat-val">{size === undefined ? "—" : formatBytes(size)}</strong>
            <div className="deep-muted">{hint}</div>
          </div>
        ))}
      </div>
    </section>
  );
}

export const CleanerPage: React.FC<CleanerPageProps> = ({
  isMac = false,
  bridgeMode,
  deleteMode,
  scanning,
  executing,
  scanResult,
  selectedIds,
  executeResult,
  largeScanning,
  largeResult,
  onChangeMode,
  onRunScan,
  onToggleCategory,
  onSelectGroup,
  onExecuteClean,
  onScanLargeFiles,
  onNotify,
  isElevated,
  onRelaunchElevated,
}) => {
  const [subTab, setSubTab] = useState<typeof tabs[number]["id"]>("categories");
  // Keep the original app ID available after its uninstall entry disappears.
  const [appsOpened, setAppsOpened] = useState(false);
  const fileTab = subTab === "categories" || subTab === "large";
  const demo = bridgeMode !== "online";
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [confirmOpen, setConfirmOpen] = useState(false);
  // App owns the toast and its 3.2 s timeout. The scan result and toast
  // arrive in the same render. An empty notification clears the shared slot.
  const [scanToast, setScanToast] = useState<HTMLElement | null>(null);
  React.useLayoutEffect(() => {
    const toast = document.querySelector<HTMLElement>(".jv-shell > .jv-toast");
    const canClose = toast && !toast.querySelector("button:not(.deep-toast-close)") &&
      /扫描完成|透视完成/.test(toast.textContent ?? "");
    setScanToast(canClose ? toast : null);
  }, [scanResult, largeResult]);
  React.useEffect(() => {
    if (!confirmOpen) return;
    const close = (e: KeyboardEvent) => {
      if (e.key === "Escape") setConfirmOpen(false);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [confirmOpen]);

  const visibleTabs = useMemo(
    () => (isMac ? tabs.filter((t) => t.id !== "registry") : tabs),
    [isMac]
  );

  // Large File X-Ray state
  const [rootPath, setRootPath] = useState(() => (isMac ? "~" : "C:\\Users"));
  React.useEffect(() => {
    setRootPath((prev) => {
      if (isMac && prev === "C:\\Users") return "~";
      if (!isMac && prev === "~") return "C:\\Users";
      return prev;
    });
  }, [isMac]);
  const [minSizeMb, setMinSizeMb] = useState(100);
  const [limit, setLimit] = useState(50);
  const [selectedLargePaths, setSelectedLargePaths] = useState<string[]>([]);

  React.useEffect(() => {
    setSelectedLargePaths([]);
  }, [largeResult, largeScanning]);

  React.useLayoutEffect(() => {
    setConfirmOpen(false);
  }, [subTab, deleteMode, scanning, scanResult, selectedIds, largeScanning, largeResult, selectedLargePaths]);

  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds]);
  const extraSet = useMemo(
    () => new Set(selectedLargePaths),
    [selectedLargePaths]
  );

  const { groupedCategories, emptyCategories } = useMemo(() => {
    if (!scanResult) return { groupedCategories: [], emptyCategories: [] };
    const emptyCategories: CleanScanResult["categories"] = [];
    const map = new Map<string, typeof scanResult.categories>();
    for (const cat of scanResult.categories) {
      if (cat.total_bytes === 0) {
        emptyCategories.push(cat);
        continue;
      }
      const g = groupName(cat.group);
      const list = map.get(g) ?? [];
      list.push(cat);
      map.set(g, list);
    }
    const entries = Array.from(map.entries());
    entries.sort((a, b) => {
      const ia = GROUP_ORDER.indexOf(a[0]);
      const ib = GROUP_ORDER.indexOf(b[0]);
      const ra = ia === -1 ? 99 : ia;
      const rb = ib === -1 ? 99 : ib;
      return ra - rb || a[0].localeCompare(b[0]);
    });
    return { groupedCategories: entries, emptyCategories };
  }, [scanResult]);

  const selectedSummary = useMemo(() => {
    const cats =
      subTab === "categories" ? scanResult?.categories.filter((c) => c.total_bytes > 0 && selectedSet.has(c.id)) ?? [] : [];
    const extraEntries =
      subTab === "large" ? largeResult?.entries.filter((e) => extraSet.has(e.path)) ?? [] : [];
    const request: CleanExecuteRequest = {
      scan_id: subTab === "categories" ? (scanResult?.scan_id ?? null) : null,
      category_ids: cats.map(c => c.id),
      extra_paths: extraEntries.map(e => e.path),
      mode: deleteMode,
    };
    return {
      request,
      cats,
      extraEntries,
      categoryCount: cats.length,
      extraCount: extraEntries.length,
      totalFiles: cats.reduce((count, c) => count + c.file_count, extraEntries.length),
      totalBytes: subTab === "categories"
        ? cats.reduce((bytes, c) => bytes + c.total_bytes, 0)
        : extraEntries.reduce((bytes, e) => bytes + e.size_bytes, 0),
    };
  }, [deleteMode, extraSet, largeResult, scanResult, subTab, selectedSet]);

  const maxLargeBytes = useMemo(() => {
    if (!largeResult || largeResult.entries.length === 0) return 1;
    return Math.max(...largeResult.entries.map((e) => e.size_bytes), 1);
  }, [largeResult]);

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const toggleExtraPath = (path: string) => {
    setSelectedLargePaths((prev) =>
      prev.includes(path) ? prev.filter((p) => p !== path) : [...prev, path]
    );
  };

  const handleConfirmExecute = () => {
    setConfirmOpen(false);
    if (!confirmOpen || !canExecute) return;
    onExecuteClean(selectedSummary.request);
  };

  const canExecute =
    !executing &&
    !largeScanning && !scanning &&
    (selectedSummary.categoryCount > 0 || selectedSummary.extraCount > 0);

  const modeLabels = useMemo(
    () =>
      isMac
        ? {
            ...MODE_LABELS,
            recycle_bin: {
              title: "移入废纸篓（默认）",
              subtitle: "可从 macOS 废纸篓随时恢复",
            },
          }
        : MODE_LABELS,
    [isMac]
  );

  const outcome = executeResult && {
    dry_run: { bytes: "预演预计释放", verb: "预计处理", note: "预演结束，未删除任何文件" },
    recycle_bin: {
      bytes: isMac ? "移入废纸篓" : "移入回收站",
      verb: isMac ? "移入废纸篓" : "移入回收站",
      note: isMac ? "清倒废纸篓后才会释放磁盘空间" : "清空回收站后才会释放磁盘空间",
    },
    permanent: { bytes: "永久释放", verb: "永久删除", note: "已处理的文件已永久删除" },
  }[executeResult.mode];

  const permanent = deleteMode === "permanent";
  const actions = (
    <div className="deep-row deep-end deep-clean-actions">
      <div className="jv-mode-group" role="radiogroup" aria-label="清理删除模式">
        {(["dry_run", "recycle_bin", "permanent"] as const).map(m => (
          <button key={m} type="button" role="radio" aria-checked={deleteMode === m}
            className={`jv-mode-btn ${deleteMode === m ? "active" : ""} ${modeLabels[m].danger ? "danger" : ""}`}
            disabled={executing} onClick={() => onChangeMode(m)} title={modeLabels[m].subtitle}>
            {modeLabels[m].title}
          </button>
        ))}
      </div>
      {permanent && <strong className="deep-error">不可恢复 · 需二次确认</strong>}
      <button type="button" className={`jv-btn ${permanent ? "jv-btn-danger" : "jv-btn-primary"}`}
        disabled={!canExecute} onClick={() => setConfirmOpen(true)}>
        {permanent ? <ShieldAlert size={14} /> : <Trash2 size={14} />}
        {executing ? "正在处理…" : permanent ? "执行彻底删除" : deleteMode === "dry_run" ? "执行预览" : "执行清理"}
        {subTab === "large" && ` (${selectedSummary.extraCount} 个大文件)`}
      </button>
    </div>
  );

  return (
    <div className="jv-page deep-cleaner">
      {scanToast && createPortal(
        <button type="button" className="deep-toast-close" aria-label="关闭提示" onClick={() => onNotify("")}>×</button>,
        scanToast
      )}
      <PageHeader
        code={MODULE_BY_ID.cleaner.headerCode}
        title="深度清理"
        description={tabs.find(tab => tab.id === subTab)?.description}
        badge={!fileTab && demo && <span className="jv-badge moderate">离线演示 · 不修改系统</span>}
        actions={subTab === "categories" &&
          <button type="button" className="jv-btn jv-btn-primary" disabled={scanning || executing} onClick={onRunScan}>
            <Radar size={14} /> {scanning ? "并发扫描中..." : "一键并发扫描"}
          </button>
        }
      />
      <div className="jv-tabs" role="tablist" aria-label="深度清理">
        {visibleTabs.map(({ id, label, icon: Icon }) => (
          <button key={id} type="button" role="tab" aria-selected={subTab === id}
            className={`jv-tab ${subTab === id ? "active" : ""}`} onClick={() => {
              if (id === "apps") setAppsOpened(true);
              setSubTab(id);
            }}>
            <Icon size={15} />{label}
            {id === "categories" && scanResult && ` (${scanResult.categories.length})`}
            {id === "large" && largeResult && ` (${largeResult.entries.length})`}
          </button>
        ))}
      </div>
      {subTab === "categories" && <DiskOverview key={bridgeMode} demo={demo} isMac={isMac} />}
      {isElevated === false && (fileTab || !demo) && (
        <div className="jv-card jv-permission">
          普通权限下可能跳过部分系统目录或注册表项。
          {onRelaunchElevated && <button type="button" className="jv-btn jv-btn-outline jv-btn-sm"
            onClick={onRelaunchElevated}>以管理员提权重启</button>}
        </div>
      )}

      {appsOpened && <div hidden={subTab !== "apps"}>
        <SoftwareUninstallerTab key={bridgeMode} demo={demo} />
      </div>}
      <div hidden={subTab !== "registry"} className="deep-registry">
        <RegistryHygieneTab key={bridgeMode} demo={demo} />
      </div>

      {/* Post-Clean Structured Battle Report */}
      {fileTab && executeResult && (
        <section className="jv-card" aria-label="清理执行战报">
          <div className="jv-card-head">
            <span className="jv-card-title">
              <CheckCircle2 size={14} color="var(--jv-safe-ink)" /> 清理执行战报 ·{" "}
              {MODE_LABELS[executeResult.mode].title} · {outcome?.note}
            </span>
            <span className="jv-card-sub">
              耗时 {formatDuration(executeResult.duration_ms)}
            </span>
          </div>

          <div className="jv-summary-strip" style={{ marginBottom: "10px" }}>
            <div className="jv-stat-box">
              <span className="jv-stat-label">
                {outcome?.bytes}
              </span>
              <span className="jv-stat-val" style={{ color: "var(--jv-safe-ink)" }}>
                {formatBytes(executeResult.total_freed_bytes)}
              </span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">{outcome?.verb}文件数</span>
              <span className="jv-stat-val">
                {executeResult.total_deleted_files.toLocaleString()}
              </span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">受权限/年龄/占用跳过</span>
              <span
                className="jv-stat-val"
                style={{
                  color:
                    executeResult.total_skipped_files > 0
                      ? "var(--jv-amber-ink)"
                      : "var(--jv-ink)",
                }}
              >
                {executeResult.total_skipped_files.toLocaleString()}
              </span>
            </div>
            <div className="jv-stat-box">
              <span className="jv-stat-label">执行类目数</span>
              <span className="jv-stat-val">{executeResult.outcomes.length}</span>
            </div>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
            {executeResult.outcomes.map((o) => (
              <div
                key={o.category_id}
                style={{
                  padding: "8px 10px",
                  background: "var(--jv-surface-muted)",
                  boxShadow: "inset 0 0 0 1px var(--jv-line-2)",
                  fontSize: "12px",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    gap: "12px",
                    flexWrap: "wrap",
                  }}
                >
                  <strong className="jv-mono">{o.category_id}</strong>
                  <span className="jv-mono" style={{ color: "var(--jv-ink-2)" }}>
                    {outcome?.bytes} {formatBytes(o.freed_bytes)} · {outcome?.verb} {o.deleted_files} 项 · 跳过{" "}
                    {o.skipped_files} 项
                  </span>
                </div>
                {o.errors.length > 0 && (
                  <div
                    style={{
                      marginTop: "5px",
                      color: "var(--jv-amber-ink)",
                      fontFamily: "var(--jv-mono)",
                      fontSize: "11px",
                    }}
                  >
                    {o.errors.slice(0, 3).map((err, i) => (
                      <div key={i}>▸ {err}</div>
                    ))}
                  </div>
                )}
              </div>
            ))}
          </div>
        </section>
      )}

      {/* SUBTAB 1: Category Cleaner */}
      {subTab === "categories" && (
        <>
          <section className="jv-card">
            <div className="jv-summary-strip">
              <div className="jv-stat-box">
                <span className="jv-stat-label">已扫描可释放总量</span>
                <span className="jv-stat-val">
                  {scanResult ? formatBytes(scanResult.total_bytes) : "--"}
                </span>
              </div>
              <div className="jv-stat-box">
                <span className="jv-stat-label">已选预计处理</span>
                <span className="jv-stat-val" style={{ color: "var(--jv-red-ink)" }}>
                  {formatBytes(selectedSummary.totalBytes)}
                </span>
              </div>
              <div className="jv-stat-box">
                <span className="jv-stat-label">已选项目</span>
                <span className="jv-stat-val">
                  {selectedSummary.categoryCount} 分类
                </span>
              </div>
              <div className="jv-stat-box">
                <span className="jv-stat-label">上次扫描耗时</span>
                <span className="jv-stat-val">
                  {scanResult ? formatDuration(scanResult.duration_ms) : "未扫描"}
                </span>
              </div>
            </div>
            {actions}
          </section>

          {!scanResult ? (
            <section className="jv-card" style={{ padding: "36px 20px", textAlign: "center" }}>
              <div style={{ fontSize: "14px", fontWeight: 600, marginBottom: "6px" }}>
                尚未执行分类深度扫描
              </div>
              <div style={{ color: "var(--jv-ink-3)", marginBottom: "14px" }}>
                点击上方「一键并发扫描」，按安全分级汇总系统、缓存、浏览器与开发工具残留。
              </div>
              <button
                type="button"
                className="jv-btn jv-btn-primary"
                disabled={scanning}
                onClick={onRunScan}
              >
                <Radar size={14} /> 立即开始深度扫描
              </button>
            </section>
          ) : (
            groupedCategories.map(([group, cats]) => {
              const ids = cats.map((c) => c.id);
              const allChecked = ids.every((id) => selectedSet.has(id));
              return (
                <section key={group} className="jv-group-block">
                  <div className="jv-group-head">
                    <span className="jv-group-name">
                      {group} ({cats.length})
                    </span>
                    <button
                      type="button"
                      className="jv-btn jv-btn-outline jv-btn-sm"
                      onClick={() => onSelectGroup(ids, !allChecked)}
                    >
                      {allChecked ? "取消本组勾选" : "全选本组"}
                    </button>
                  </div>

                  <div className="jv-cat-grid">
                    {cats.map((cat) => {
                      const checked = selectedSet.has(cat.id);
                      const expanded = !!expandedIds[cat.id];
                      return (
                        <article
                          key={cat.id}
                          className={`jv-card jv-cat-card ${checked ? "selected" : ""}`}
                        >
                          <div className="jv-cat-top">
                            <label className="jv-cat-check">
                              <input
                                type="checkbox"
                                checked={checked}
                                onChange={() => onToggleCategory(cat.id)}
                              />
                              <div style={{ minWidth: 0 }}>
                                <div className="jv-cat-title">{cat.name}</div>
                                <div className="jv-cat-desc">{cat.description}</div>
                              </div>
                            </label>
                            <span className={`jv-badge ${cat.risk}`}>
                              {RISK_LABEL[cat.risk]}
                            </span>
                          </div>

                          <div className="jv-cat-metrics">
                            <span className="jv-mono" style={{ fontWeight: 700, fontSize: "13px" }}>
                              {formatBytes(cat.total_bytes)}
                            </span>
                            <span className="jv-mono" style={{ color: "var(--jv-ink-3)" }}>
                              {cat.file_count.toLocaleString()} 文件
                            </span>
                            <span
                              className="jv-mono"
                              style={{
                                display: "inline-flex",
                                alignItems: "center",
                                gap: "4px",
                                color:
                                  cat.skipped_reparse_count > 0
                                    ? "var(--jv-amber-ink)"
                                    : "var(--jv-ink-3)",
                              }}
                              title="为防止误删联接点/符号链接目标，所有 Reparse Point 均严格跳过"
                            >
                              <Link2 size={11} /> 跳过符号链接 {cat.skipped_reparse_count}
                            </span>

                            <button
                              type="button"
                              className="jv-btn jv-btn-outline jv-btn-sm"
                              onClick={() => toggleExpand(cat.id)}
                            >
                              {expanded ? (
                                <ChevronDown size={12} />
                              ) : (
                                <ChevronRight size={12} />
                              )}
                              明细 ({cat.top_items.length})
                            </button>
                          </div>

                          {expanded && (
                            <div className="jv-top-items">
                              {cat.top_items.length === 0 ? (
                                <span style={{ color: "var(--jv-ink-3)" }}>
                                  当前分类无大体积样本明细
                                </span>
                              ) : (
                                cat.top_items.map((item) => (
                                  <div key={item.path} className="jv-top-item-row">
                                    <span className="jv-path-clip" title={item.path}>
                                      {item.path}
                                    </span>
                                    <span style={{ color: "var(--jv-ink)", flex: "none" }}>
                                      {formatBytes(item.size_bytes)}
                                    </span>
                                  </div>
                                ))
                              )}
                            </div>
                          )}
                        </article>
                      );
                    })}
                  </div>
                </section>
              );
            })
          )}
          {emptyCategories.length > 0 && (
            <details key={scanResult?.scan_id} className="jv-card deep-empty">
              <summary>未检出占用项 ({emptyCategories.length})</summary>
              {emptyCategories.map(cat => (
                <label key={cat.id} className="deep-row deep-muted" title={cat.description}>
                  <input type="checkbox" disabled />
                  {groupName(cat.group)} · {cat.name} · 0 B · {cat.file_count} 文件
                  {cat.skipped_reparse_count > 0 && ` · 跳过符号链接 ${cat.skipped_reparse_count}`}
                </label>
              ))}
            </details>
          )}
        </>
      )}

      {/* SUBTAB 2: Large File X-Ray */}
      {subTab === "large" && (
        <>
          <section className="jv-card">
            <div className="jv-large-controls">
              <div className="jv-field" style={{ flex: "1 1 280px" }}>
                <label htmlFor="jv-large-root">扫描根目录</label>
                <input
                  id="jv-large-root"
                  className="jv-input"
                  value={rootPath}
                  onChange={(e) => setRootPath(e.target.value)}
                  placeholder="例如 C:\Users 或 D:\"
                />
              </div>

              <div className="jv-field" style={{ width: "130px" }}>
                <label htmlFor="jv-large-min">最小阈值 (MB)</label>
                <input
                  id="jv-large-min"
                  type="number"
                  min={1}
                  max={102400}
                  className="jv-input"
                  value={minSizeMb}
                  onChange={(e) =>
                    setMinSizeMb(Math.max(1, Number(e.target.value) || 100))
                  }
                />
              </div>

              <div className="jv-field" style={{ width: "110px" }}>
                <label htmlFor="jv-large-limit">展示条数</label>
                <input
                  id="jv-large-limit"
                  type="number"
                  min={5}
                  max={500}
                  className="jv-input"
                  value={limit}
                  onChange={(e) =>
                    setLimit(Math.max(5, Math.min(500, Number(e.target.value) || 50)))
                  }
                />
              </div>

              <button
                type="button"
                className="jv-btn jv-btn-primary"
                disabled={largeScanning}
                onClick={() => onScanLargeFiles(rootPath, minSizeMb, limit)}
              >
                <FileSearch size={14} />
                {largeScanning ? "透视扫描中..." : "开始大文件透视"}
              </button>
            </div>

            <div className="deep-row" style={{ marginTop: "10px" }}>
              {["C:\\Users", "C:\\", "D:\\", "E:\\"].map((preset) => (
                <button
                  key={preset}
                  type="button"
                  className="jv-btn jv-btn-outline jv-btn-sm"
                  onClick={() => setRootPath(preset)}
                >
                  {preset}
                </button>
              ))}
            </div>
            {actions}
          </section>

          {largeResult ? (
            <section className="jv-card">
              <div className="jv-card-head">
                <span className="jv-card-title">
                  大文件排行 · {largeResult.root_path}
                </span>
                <span className="jv-card-sub">
                  扫描 {largeResult.scanned_files.toLocaleString()} 文件 · 耗时{" "}
                  {formatDuration(largeResult.duration_ms)}
                </span>
              </div>

              <div className="jv-table-wrap">
                <table className="jv-table">
                  <thead>
                    <tr>
                      <th style={{ width: "36px" }}>选</th>
                      <th>文件路径</th>
                      <th style={{ width: "86px" }}>类型</th>
                      <th style={{ width: "160px" }}>大小占比</th>
                      <th style={{ width: "148px" }}>修改时间</th>
                      <th style={{ width: "76px" }}>操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {largeResult.entries.length === 0 ? (
                      <tr>
                        <td colSpan={6} style={{ textAlign: "center", color: "var(--jv-ink-3)" }}>
                          未找到大于 {minSizeMb} MB 的文件
                        </td>
                      </tr>
                    ) : (
                      largeResult.entries.map((entry) => {
                        const pct = (entry.size_bytes / maxLargeBytes) * 100;
                        return (
                          <tr key={entry.path}>
                            <td>
                              <input
                                type="checkbox"
                                style={{ accentColor: "var(--jv-red-ink)", cursor: "pointer" }}
                                checked={extraSet.has(entry.path)}
                                onChange={() => toggleExtraPath(entry.path)}
                              />
                            </td>
                            <td className="jv-mono" style={{ maxWidth: "460px", wordBreak: "break-all" }}>
                              {entry.path}
                            </td>
                            <td>
                              <span className="jv-badge neutral">
                                {entry.extension || "FILE"}
                              </span>
                            </td>
                            <td>
                              <div className="jv-mono" style={{ fontWeight: 600, marginBottom: "4px" }}>
                                {formatBytes(entry.size_bytes)}
                              </div>
                              <div className="jv-bar-track">
                                <div
                                  className="jv-bar-fill accent"
                                  style={{ width: `${Math.max(4, pct)}%` }}
                                />
                              </div>
                            </td>
                            <td className="jv-mono" style={{ color: "var(--jv-ink-3)" }}>
                              {formatEpoch(entry.modified_epoch_secs)}
                            </td>
                            <td>
                              <button
                                type="button"
                                className="jv-btn jv-btn-outline jv-btn-sm"
                                onClick={() => {
                                  navigator.clipboard?.writeText(entry.path).catch(() => {});
                                  onNotify("已复制文件路径到剪贴板");
                                }}
                                title="复制路径"
                              >
                                <Copy size={12} />
                              </button>
                            </td>
                          </tr>
                        );
                      })
                    )}
                  </tbody>
                </table>
              </div>
            </section>
          ) : (
            <section className="jv-card" style={{ padding: "32px 20px", textAlign: "center" }}>
              <div style={{ fontWeight: 600, marginBottom: "6px" }}>
                输入目录与 MB 阈值即可快速定位超大体积文件
              </div>
              <div style={{ color: "var(--jv-ink-3)" }}>
                支持定位镜像、虚拟磁盘、录制母带与模型权重文件，系统禁区路径自动规避。
              </div>
            </section>
          )}
        </>
      )}

      {/* Pre-Clean Secondary Confirmation Modal */}
      {confirmOpen && (
        <div
          className="jv-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="清理前二次确认"
          onClick={() => setConfirmOpen(false)}
        >
          <div className="jv-modal" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
              {deleteMode === "permanent" ? (
                <ShieldAlert size={20} color="var(--jv-red-ink)" />
              ) : (
                <AlertTriangle size={20} color="var(--jv-amber-ink)" />
              )}
              <strong style={{ fontSize: "16px", fontFamily: "var(--jv-display)", letterSpacing: "0.06em" }}>
                确认{modeLabels[deleteMode].title}
              </strong>
            </div>

            <ul className="jv-clean-list" aria-label="待处理清单">
              {selectedSummary.cats.map(c => <li key={c.id}>{groupName(c.group)} · {c.name}</li>)}
              {selectedSummary.extraEntries.map(e => <li key={e.path}>{e.path}</li>)}
            </ul>

            {deleteMode === "permanent" && (
              <div
                style={{
                  padding: "10px 12px",
                  background: "rgba(224, 74, 58, 0.14)",
                  boxShadow: "inset 2px 0 0 var(--jv-red-ink), inset 0 0 0 1px rgba(224, 74, 58, 0.42)",
                  color: "var(--jv-ink)",
                  fontSize: "12.5px",
                }}
              >
                <strong style={{ color: "var(--jv-red-ink)" }}>彻底删除后无法恢复。</strong>
                文件将绕过{isMac ? " macOS 废纸篓" : " Windows 回收站"}，请核对上方清单后再确认。
              </div>
            )}

            <div className="jv-kv-grid" style={{ padding: "10px 12px", background: "var(--jv-surface-muted)" }}>
              {subTab === "categories" && <>
                <span className="jv-kv-k">勾选分类数</span>
                <span className="jv-kv-v">{selectedSummary.categoryCount} 项</span>
              </>}
              <span className="jv-kv-k">{subTab === "large" ? "勾选大文件数" : "预计处理文件"}</span>
              <span className="jv-kv-v">{selectedSummary.totalFiles.toLocaleString()} 个</span>
              <span className="jv-kv-k">预计处理大小</span>
              <span className="jv-kv-v" style={{ color: "var(--jv-red-ink)", fontWeight: 700 }}>
                {formatBytes(selectedSummary.totalBytes)}
              </span>
            </div>

            <div style={{ display: "flex", justifyContent: "flex-end", gap: "10px" }}>
              <button
                type="button"
                className="jv-btn jv-btn-outline"
                onClick={() => setConfirmOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className={`jv-btn ${
                  deleteMode === "permanent" ? "jv-btn-danger" : "jv-btn-primary"
                }`}
                disabled={!canExecute}
                onClick={handleConfirmExecute}
              >
                {deleteMode === "permanent" ? "确认永久删除" : "确认开始执行"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
