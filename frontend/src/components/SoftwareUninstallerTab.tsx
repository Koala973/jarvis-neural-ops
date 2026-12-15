import { useEffect, useMemo, useState } from "react";
import { FileSearch, LockKeyhole, RefreshCw, Trash2 } from "lucide-react";
import { formatBytes } from "../lib/format";
import { cleanAppLeftovers, launchAppUninstaller, listInstalledApps, scanAppLeftovers } from "../lib/ipc";
import type { AppLeftoverCleanResult, AppLeftoverItem, AppLeftoverReport, InstalledAppEntry } from "../types/protocol";
import { CleanupReceipt, CleanupReview } from "./RegistryHygieneTab";

function sampleApp(name: string, publisher: string, sizeMb: number, reason: string | null): InstalledAppEntry {
  const location = "C:\\Program Files\\" + name;
  return {
    id: name, name, publisher, version: "3.2.1", install_location: location,
    estimated_size_kb: sizeMb * 1024, uninstall_string: location + "\\uninstall.exe",
    quiet_uninstall_string: "", registry_hive: "HKLM", registry_key: name,
    is_protected: !!reason, protected_reason: reason,
  };
}

const samples = [
  sampleApp("Atlas Studio", "Atlas Labs", 2360, null),
  sampleApp("LeafSync", "Leaf Software", 155, null),
  sampleApp("Microsoft Visual C++ 2015–2022", "Microsoft Corporation", 22, "多个程序依赖的运行库"),
  sampleApp("NVIDIA 图形驱动程序", "NVIDIA Corporation", 820, "显示设备驱动"),
  sampleApp("Cindy", "Cindy", 374, "当前工作环境"),
  sampleApp("Jarvis.D", "Jarvis", 62, "正在运行的清理工具"),
];

function demoReport(app: InstalledAppEntry): AppLeftoverReport {
  const items = [
    { kind: "dir", path: "C:\\Users\\Demo\\AppData\\Local\\" + app.name,
      size_bytes: 198 * 1024 ** 2, reason: "软件专属缓存目录", requires_admin: false },
    { kind: "file", path: "C:\\ProgramData\\" + app.name + "\\install.log",
      size_bytes: 87312, reason: "安装日志", requires_admin: true },
    { kind: "registry", path: "HKCU\\Software\\" + app.name,
      size_bytes: 0, reason: "用户配置键", requires_admin: false },
  ];
  return { app_id: app.id, app_name: app.name, duration_ms: 128, items, total_file_bytes: bytes(items) };
}

function bytes(items: AppLeftoverItem[]) {
  return items.reduce((sum, item) => sum + item.size_bytes, 0);
}

function canUninstall(app: InstalledAppEntry) {
  return !app.is_protected && !!(app.uninstall_string || app.quiet_uninstall_string);
}

function itemType(item: AppLeftoverItem) {
  switch (item.kind) {
    case "file": return "文件";
    case "dir": return "目录";
    case "registry": return "注册表键";
    default: return null;
  }
}

function LeftoverList({ demo, report, busy, onClean }: {
  demo: boolean;
  report: AppLeftoverReport;
  busy: boolean;
  onClean: (items: AppLeftoverItem[], permanent: boolean) => void;
}) {
  const [selected, setSelected] = useState(() => report.items.filter(item => itemType(item) && item.path));
  const [permanent, setPermanent] = useState(false);
  const [review, setReview] = useState(false);
  const [uninstalled, setUninstalled] = useState(false);
  const keys = selected.filter(item => item.kind === "registry").length;
  const files = selected.length - keys;
  const total = bytes(selected.filter(item => item.kind !== "registry"));
  if (!report.items.length) return <div className="deep-note">未发现残留痕迹</div>;
  return (
    <div className="deep-note">
      <strong>{report.app_name} · 已选 {selected.length} / {report.items.length} 项 · {formatBytes(total)}</strong>
      {report.items.map((item, index) => (
        <label className="deep-item" key={index}>
          <input type="checkbox" disabled={busy || !itemType(item) || !item.path} checked={selected.includes(item)}
            onChange={event => setSelected(event.target.checked ? [...selected, item] : selected.filter(other => other !== item))} />
          <span className="jv-badge neutral">{itemType(item) ?? "不支持"}</span>
          <span className="deep-grow">
            <span className="deep-path">{item.path}</span>
            <span className="deep-muted">{item.reason}</span>
            {item.requires_admin && <span className="deep-warn"> · 需管理员权限</span>}
          </span>
          {item.kind !== "registry" && <span className="jv-mono">{formatBytes(item.size_bytes)}</span>}
        </label>
      ))}
      <div className="deep-row">
        {files > 0 && (
          <select className="jv-input" aria-label="残留文件处理方式" disabled={busy}
            value={permanent ? "permanent" : "recycle_bin"} onChange={event => setPermanent(event.target.value === "permanent")}>
            <option value="recycle_bin">移入回收站（推荐）</option>
            <option value="permanent">永久删除</option>
          </select>
        )}
        {keys > 0 && <span className="deep-warn">注册表键不进入回收站</span>}
        <button className="jv-btn jv-btn-danger" disabled={busy || !selected.length} onClick={() => { setUninstalled(false); setReview(true); }}>
          <Trash2 size={14} />{busy ? "清理中…" : "清理所选残留"}
        </button>
      </div>
      {review && (
        <CleanupReview title={(demo ? "离线演示 · " : "") + "确认清理 " + report.app_name + " 的残留"}
          disabled={!demo && !uninstalled} action={files && permanent ? "确认永久删除" : "确认清理"} onCancel={() => setReview(false)}
          onConfirm={() => { setReview(false); onClean(selected, !!files && permanent); }}>
          <div>残留可能包含安装目录和个人设置。删除目录会一并移除其中的全部文件。</div>
          <ul className="jv-clean-list">{selected.map((item, i) => <li key={i}>{itemType(item)} · {item.path}</li>)}</ul>
          {files > 0 && <strong className={permanent ? "deep-error" : "deep-muted"}>
            {files} 个文件或目录 · {formatBytes(total)} · {permanent ? "永久删除，无法恢复" : "移入回收站，清空后释放空间"}
          </strong>}
          {keys > 0 && <span className="deep-warn">直接删除 {keys} 个注册表键，无法通过回收站恢复。</span>}
          {!demo && <label className="deep-item">
            <input type="checkbox" checked={uninstalled} onChange={e => setUninstalled(e.target.checked)} />
            我已确认软件卸载完成，所选内容不再需要
          </label>}
        </CleanupReview>
      )}
    </div>
  );
}

export function SoftwareUninstallerTab({ demo }: { demo: boolean }) {
  const [apps, setApps] = useState<InstalledAppEntry[]>([]);
  const [reload, setReload] = useState(0);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("all");
  const [sort, setSort] = useState("size");
  const [busy, setBusy] = useState<"load" | "launch" | "scan" | "clean" | null>("load");
  const [active, setActive] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [report, setReport] = useState<AppLeftoverReport | null>(null);
  const [receipt, setReceipt] = useState<{ result: AppLeftoverCleanResult; recycled: boolean } | null>(null);

  useEffect(() => {
    let live = true;
    setBusy("load");
    setActive("");
    setReport(null);
    setError("");
    setApps([]);
    async function load() {
      try {
        const data = demo ? samples : (await listInstalledApps()).payload.apps;
        if (live) setApps(data);
      } catch (e) {
        if (live) setError("读取软件列表失败 · " + String(e));
      } finally {
        if (live) setBusy(null);
      }
    }
    void load();
    return () => { live = false; };
  }, [demo, reload]);

  const visible = useMemo(() => {
    const term = query.trim().toLowerCase();
    return apps.filter(app => {
      if (filter === "locked" && !app.is_protected) return false;
      if (filter === "available" && !canUninstall(app)) return false;
      return (app.name + " " + app.publisher).toLowerCase().includes(term);
    }).sort((a, b) => sort === "size" ? b.estimated_size_kb - a.estimated_size_kb : a.name.localeCompare(b.name, "zh-CN"));
  }, [apps, query, filter, sort]);

  async function run(app: InstalledAppEntry, action: "launch" | "scan") {
    if (busy || app.is_protected || (action === "launch" && !canUninstall(app))) return;
    setBusy(action);
    setActive(app.id);
    setError("");
    setNotice("");
    setReport(null);
    setReceipt(null);
    try {
      if (action === "launch") {
        if (!demo) await launchAppUninstaller(app.id);
        setNotice((demo ? "离线演示 · 模拟启动。" : "已启动官方卸载器。") + "卸载完成后点击右侧「扫描残留痕迹」。");
      } else {
        const data = demo ? demoReport(app) : (await scanAppLeftovers(app.id)).payload;
        if (data.app_id !== app.id) throw new Error("扫描结果与所选软件不匹配");
        setReport(data);
      }
    } catch (e) {
      setError((action === "launch" ? "启动失败" : "扫描失败") + " · " + String(e));
    } finally {
      setBusy(null);
    }
  }

  async function clean(app: InstalledAppEntry, items: AppLeftoverItem[], permanent: boolean) {
    if (busy || app.is_protected || report?.app_id !== app.id || !items.length) return;
    const files = items.filter(item => item.kind === "file" || item.kind === "dir");
    const keys = items.filter(item => item.kind === "registry").map(item => item.path);
    setBusy("clean");
    try {
      const result = demo ? {
        deleted_files: files.filter(item => item.kind === "file").length,
        deleted_dirs: files.filter(item => item.kind === "dir").length,
        deleted_registry_keys: keys.length, freed_bytes: bytes(files),
        skipped_count: 0, ledger_entry_ids: ["demo-app-001"], errors: [],
      } : (await cleanAppLeftovers(report.app_name, files.map(item => item.path), keys, permanent ? "permanent" : "recycle_bin")).payload;
      setReceipt({ result, recycled: !permanent && files.length > 0 });
    } catch (e) {
      setError("清理状态未确认，请重新扫描 · " + String(e));
    } finally {
      setReport(null);
      setBusy(null);
    }
  }

  return (
    <section className="jv-card deep-stack">
      <div className="deep-row">
        <input type="search" className="jv-input deep-grow" aria-label="搜索软件或发布商" placeholder="搜索软件名称或发布商"
          value={query} disabled={!!busy} onChange={e => setQuery(e.target.value)} />
        <select className="jv-input" aria-label="软件筛选" value={filter} disabled={!!busy} onChange={e => setFilter(e.target.value)}>
          <option value="all">全部</option><option value="available">可卸载</option><option value="locked">受保护锁定</option>
        </select>
        <select className="jv-input" aria-label="软件排序" value={sort} disabled={!!busy} onChange={e => setSort(e.target.value)}>
          <option value="size">体积从大到小</option><option value="name">按名称排序</option>
        </select>
        <button className="jv-btn jv-btn-outline" disabled={!!busy} onClick={() => setReload(value => value + 1)}>
          <RefreshCw size={13} />刷新列表
        </button>
      </div>
      <div className="deep-muted">{busy === "load" ? "读取中…" : visible.length + " / " + apps.length + " 款软件"} · 请先运行官方卸载，等待卸载完成后再扫描残留。体积为安装时估算值。</div>
      {!active && error && <div className="deep-error" role="alert">{error}</div>}
      {!busy && !error && !visible.length && <div className="deep-note">未找到匹配的软件</div>}
      <div>
        {visible.map(app => (
          <article key={app.id} className="deep-app">
            <div className="deep-row">
              <div className="deep-grow">
                <div className="deep-row">
                  <strong>{app.name}</strong>
                  {app.is_protected && <span className="jv-badge safe"><LockKeyhole size={11} /> 已保护</span>}
                </div>
                <div className="deep-muted">{app.publisher || "未知发布商"} {app.version && " · " + app.version}</div>
                {app.is_protected ? <div className="deep-safe">{app.protected_reason || "系统保护策略已锁定"}</div>
                  : !canUninstall(app) && <div className="deep-warn">未登记卸载命令</div>}
              </div>
              <span className="jv-mono">{app.estimated_size_kb ? formatBytes(app.estimated_size_kb * 1024) : "未知大小"}</span>
              <button className="jv-btn jv-btn-outline jv-btn-sm" disabled={!!busy || !canUninstall(app)} onClick={() => run(app, "launch")}>
                {active === app.id && busy === "launch" ? "正在启动…" : "运行官方卸载"}
              </button>
              <button className="jv-btn jv-btn-outline jv-btn-sm" disabled={!!busy || app.is_protected} onClick={() => run(app, "scan")}>
                <FileSearch size={13} />{active === app.id && busy === "scan" ? "扫描中…" : "扫描残留痕迹"}
              </button>
            </div>
            {active === app.id && !app.is_protected && <>
              {error && <div role="alert" className="deep-error">{error}</div>}
              {notice && <div role="status" className="deep-note">{notice}</div>}
              {report && <LeftoverList demo={demo} report={report} busy={!!busy} onClean={(items, permanent) => clean(app, items, permanent)} />}
              {receipt && (
                <CleanupReceipt demo={demo} result={receipt.result}>
                  {receipt.recycled ? "清空回收站后可释放" : "已释放"} {formatBytes(receipt.result.freed_bytes)} · 文件 {receipt.result.deleted_files} · 目录 {receipt.result.deleted_dirs} · 注册表键 {receipt.result.deleted_registry_keys}
                </CleanupReceipt>
              )}
            </>}
          </article>
        ))}
      </div>
    </section>
  );
}
