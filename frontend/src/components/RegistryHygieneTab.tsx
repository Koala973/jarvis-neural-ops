import { useEffect, useRef, useState, type ReactNode } from "react";
import { ShieldCheck, Trash2 } from "lucide-react";
import { cleanRegistryEntries, scanRegistryHygiene } from "../lib/ipc";
import type {
  RegistryCleanResult, RegistryHygieneCategory, RegistryHygieneEntry,
} from "../types/protocol";

const categories: Record<RegistryHygieneCategory, string> = {
  orphaned_uninstall: "失效卸载项",
  broken_startup_run: "僵尸启动项",
  stale_app_paths: "失效应用路径",
};
const risks = { safe: "低风险", moderate: "中风险", caution: "谨慎" };
const win = "Software\\Microsoft\\Windows\\CurrentVersion\\";
const examples: RegistryHygieneEntry[] = [
  {
    id: "demo-uninstall", category: "orphaned_uninstall", hive: "HKLM",
    key_path: win + "Uninstall\\Atlas Notes", value_name: null,
    display_name: "Atlas Notes", missing_target: "C:\\Program Files\\Atlas Notes\\uninstall.exe",
    reason: "安装目录与卸载程序均不存在", requires_admin: true, risk: "moderate",
  },
  {
    id: "demo-startup", category: "broken_startup_run", hive: "HKCU",
    key_path: win + "Run", value_name: "LeafSync",
    display_name: "LeafSync", missing_target: "C:\\Users\\Demo\\AppData\\Local\\LeafSync\\sync.exe",
    reason: "启动命令指向的程序已移除", requires_admin: false, risk: "safe",
  },
  {
    id: "demo-path", category: "stale_app_paths", hive: "HKCU",
    key_path: win + "App Paths\\PixelView.exe", value_name: null,
    display_name: "PixelView", missing_target: "C:\\Tools\\PixelView\\PixelView.exe",
    reason: "应用路径指向的文件不存在", requires_admin: false, risk: "safe",
  },
];

export function CleanupReview({ title, children, action, onCancel, onConfirm, disabled }: {
  title: string;
  children: ReactNode;
  action: string;
  disabled?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  return (
    <dialog ref={dialog} className="jv-modal deep-dialog" aria-label={title} onCancel={onCancel}>
      <strong>{title}</strong>
      {children}
      <div className="deep-row deep-end">
        <button className="jv-btn jv-btn-outline" onClick={onCancel}>取消</button>
        <button className="jv-btn jv-btn-danger" disabled={disabled} onClick={onConfirm}>{action}</button>
      </div>
    </dialog>
  );
}

export function CleanupReceipt({ demo, result, children }: {
  demo: boolean;
  result: Pick<RegistryCleanResult, "skipped_count" | "ledger_entry_ids" | "errors">;
  children: ReactNode;
}) {
  return (
    <div className="deep-note" role="status">
      <strong>{demo && "离线演示 · "}{children} · 跳过 {result.skipped_count} 项</strong>
      {result.ledger_entry_ids.length > 0 && (
        <div>{demo ? "模拟账本" : "安全账本"} ID · <span className="jv-mono">{result.ledger_entry_ids.join("、")}</span></div>
      )}
      {result.errors.map((error, index) => <div key={index} className="deep-error">{error}</div>)}
    </div>
  );
}

function pathOf(item: RegistryHygieneEntry) {
  return item.hive + "\\" + item.key_path +
    (item.value_name === null ? "（整键）" : " · 值名 " + (item.value_name || "（默认）"));
}

export function RegistryHygieneTab({ demo }: { demo: boolean }) {
  const [entries, setEntries] = useState<RegistryHygieneEntry[] | null>(null);
  const [selected, setSelected] = useState(new Set<string>());
  const [busy, setBusy] = useState<"scan" | "clean" | null>(null);
  const [error, setError] = useState("");
  const [review, setReview] = useState(false);
  const [result, setResult] = useState<RegistryCleanResult | null>(null);
  const checked = entries?.filter(item => selected.has(item.id)) ?? [];

  function toggle(items: RegistryHygieneEntry[], add: boolean) {
    const next = new Set(selected);
    for (const { id } of items) {
      if (add) next.add(id);
      else next.delete(id);
    }
    setSelected(next);
  }

  async function scan() {
    setBusy("scan");
    setError("");
    setResult(null);
    setEntries(null);
    setSelected(new Set());
    try {
      setEntries(demo ? examples : (await scanRegistryHygiene()).payload.entries);
    } catch (e) {
      setError("扫描失败 · " + String(e));
    } finally {
      setBusy(null);
    }
  }

  async function clean() {
    setReview(false);
    if (!checked.length || busy) return;
    setBusy("clean");
    setError("");
    try {
      const ids = checked.map(item => item.id);
      setResult(demo ? {
        cleaned_count: ids.length, skipped_count: 0, ledger_entry_ids: ids, errors: [],
      } : (await cleanRegistryEntries(ids)).payload);
    } catch (e) {
      setError("清理状态未确认，请重新扫描 · " + String(e));
    } finally {
      // The result contains counts, not the IDs of individual successes.
      setEntries(null);
      setSelected(new Set());
      setBusy(null);
    }
  }

  return (
    <>
      <section className="jv-card deep-stack">
        <div className="deep-row deep-safe"><ShieldCheck size={17} /><strong>仅扫描 3 类高确定性失效项</strong></div>
        <div>失效卸载项 / 僵尸启动项 / 失效应用路径。绝不盲扫 COM/CLSID 核心键。每次清理前自动备份原始数据到安全账本，支持一键回滚。</div>
        <div className="deep-row">
          <button className="jv-btn jv-btn-primary" disabled={!!busy} onClick={scan}>
            {busy === "scan" ? "扫描中…" : "扫描失效注册表"}
          </button>
          {entries && <span className="deep-grow">{entries.length ? "已选 " + checked.length + " / " + entries.length + " 项" : "未发现失效项"}</span>}
          {!!entries?.length && (
            <button className="jv-btn jv-btn-danger" disabled={!checked.length || !!busy} onClick={() => setReview(true)}>
              <Trash2 size={14} />{busy === "clean" ? "清理中…" : "清理所选"}
            </button>
          )}
        </div>
        {error && <div role="alert" className="deep-error">{error}</div>}
        {result && (
          <CleanupReceipt demo={demo} result={result}>
            已清理 {result.cleaned_count} 项{result.ledger_entry_ids.length > 0 && " · 可在安全账本回滚"}
          </CleanupReceipt>
        )}
      </section>
      {(Object.keys(categories) as RegistryHygieneCategory[]).map(category => {
        const items = entries?.filter(entry => entry.category === category);
        if (!items?.length) return null;
        const all = items.every(entry => selected.has(entry.id));
        return (
          <section key={category} className="jv-card">
            <div className="deep-row">
              <span className="jv-card-title deep-grow">{categories[category]} · {items.length}</span>
              <button className="jv-btn jv-btn-outline jv-btn-sm" disabled={!!busy} onClick={() => toggle(items, !all)}>
                {all ? "取消本组勾选" : "全选本组"}
              </button>
            </div>
            {items.map(item => (
              <label key={item.id} className="deep-item">
                <input type="checkbox" checked={selected.has(item.id)} disabled={!!busy}
                  onChange={event => toggle([item], event.target.checked)} />
                <span className="deep-grow">
                  <span className="deep-row">
                    <strong>{item.display_name}</strong>
                    <span className={"jv-badge " + item.risk}>{risks[item.risk]}</span>
                    <span className={item.requires_admin ? "deep-warn" : "deep-muted"}>{item.requires_admin ? "需管理员权限" : "无需提权"}</span>
                  </span>
                  <span className="deep-path">{pathOf(item)}</span>
                  <span className="deep-muted">缺失目标 · {item.missing_target} · {item.reason}</span>
                </span>
              </label>
            ))}
          </section>
        );
      })}
      {review && (
        <CleanupReview title={(demo ? "离线演示 · " : "") + "确认清理 " + checked.length + " 个失效项"}
          action="确认清理" onCancel={() => setReview(false)} onConfirm={clean}>
          <ul className="jv-clean-list">{checked.map(item => <li key={item.id}>{pathOf(item)}</li>)}</ul>
          <span className="deep-warn">{demo ? "仅模拟清理，不修改注册表。" : "清理前会备份到安全账本。请确认目标未临时脱机。"}</span>
        </CleanupReview>
      )}
    </>
  );
}
