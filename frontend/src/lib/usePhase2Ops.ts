import { useCallback, useEffect, useRef, useState } from "react";
import {
  applyAuditFix as rpcApplyAuditFix,
  applyScenePreset as rpcApplyScenePreset,
  BridgeMode,
  getLedger as rpcGetLedger,
  getTunerState as rpcGetTunerState,
  IpcError,
  purgeMemory as rpcPurgeMemory,
  rollbackCheckpoint as rpcRollbackCheckpoint,
  rollbackLedgerEntry as rpcRollbackLedgerEntry,
  runAudit as rpcRunAudit,
  setPowerPlan as rpcSetPowerPlan,
  setProcessSuppressed as rpcSetProcessSuppressed,
  setStartupItemEnabled as rpcSetStartupItemEnabled,
  TypedRpcResult,
} from "./ipc";
import {
  createMockAuditReport,
  createMockLedgerSnapshot,
  createMockTunerSnapshot,
  mockApplyAuditFix,
  mockApplyScenePreset,
  mockPurgeMemory,
  mockRollbackCheckpoint,
  mockRollbackLedgerEntry,
  mockSetPowerPlan,
  mockSetProcessSuppressed,
  mockSetStartupItemEnabled,
} from "./mockData";
import { soundEngine } from "./sound";
import {
  AuditFinding,
  AuditFixResult,
  AuditReport,
  CoreActivityState,
  LedgerSnapshot,
  MemoryPurgeResult,
  RollbackOutcome,
  ScenePresetId,
  TunerActionResult,
  TunerSnapshot,
} from "../types/protocol";

export interface Phase2Deps {
  bridgeMode: BridgeMode;
  setActivityState: (state: CoreActivityState) => void;
  bumpScan: () => void;
  bumpImpulse: () => void;
  notify: (msg: string) => void;
  onLatency: (ms: number) => void;
  onDaemonUnreachable: () => void;
}

export interface Phase2Ops {
  auditReport: AuditReport | { error: string } | null;
  auditRunning: boolean;
  fixingActionId: string | null;
  fixResults: Record<string, AuditFixResult>;
  runAudit: () => Promise<void>;
  applyAuditFix: (finding: AuditFinding) => Promise<void>;

  tunerState: TunerSnapshot | null;
  tunerLoading: boolean;
  tunerBusyKey: string | null;
  lastPurge: MemoryPurgeResult | null;
  lastTunerAction: TunerActionResult | null;
  refreshTuner: (silent?: boolean) => Promise<void>;
  setPowerPlan: (guid: string) => Promise<void>;
  purgeMemory: (includeStandby: boolean) => Promise<void>;
  setStartupItemEnabled: (id: string, enabled: boolean) => Promise<void>;
  setProcessSuppressed: (pid: number, suppressed: boolean) => Promise<void>;
  applyScenePreset: (preset: ScenePresetId) => Promise<void>;

  ledger: LedgerSnapshot | null;
  ledgerLoading: boolean;
  ledgerBusyKey: string | null;
  lastRollback: RollbackOutcome | null;
  refreshLedger: (silent?: boolean) => Promise<void>;
  rollbackLedgerEntry: (entryId: string) => Promise<void>;
  rollbackCheckpoint: (checkpointId: string) => Promise<void>;
}

const DEMO_LATENCY_MS = 360;

class StaleBridgeModeError extends Error {
  constructor() {
    super("stale bridge mode");
  }
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function describeRollback(out: RollbackOutcome): string {
  const parts = [`已回滚 ${out.rolled_back_ids.length} 项`];
  if (out.skipped_ids.length > 0) parts.push(`跳过 ${out.skipped_ids.length} 项`);
  if (out.errors.length > 0) parts.push(`失败 ${out.errors.length} 项`);
  return parts.join("，");
}

export function usePhase2Ops(deps: Phase2Deps): Phase2Ops {
  const {
    bridgeMode,
    setActivityState,
    bumpScan,
    bumpImpulse,
    notify,
    onLatency,
    onDaemonUnreachable,
  } = deps;

  const [auditReport, setAuditReport] = useState<AuditReport | { error: string } | null>(null);
  const [auditRunning, setAuditRunning] = useState(false);
  const [fixingActionId, setFixingActionId] = useState<string | null>(null);
  const [fixResults, setFixResults] = useState<Record<string, AuditFixResult>>({});

  const [tunerState, setTunerState] = useState<TunerSnapshot | null>(null);
  const [tunerLoading, setTunerLoading] = useState(false);
  const [tunerBusyKey, setTunerBusyKey] = useState<string | null>(null);
  const [lastPurge, setLastPurge] = useState<MemoryPurgeResult | null>(null);
  const [lastTunerAction, setLastTunerAction] = useState<TunerActionResult | null>(null);

  const [ledger, setLedger] = useState<LedgerSnapshot | null>(null);
  const [ledgerLoading, setLedgerLoading] = useState(false);
  const [ledgerBusyKey, setLedgerBusyKey] = useState<string | null>(null);
  const [lastRollback, setLastRollback] = useState<RollbackOutcome | null>(null);

  const online = bridgeMode === "online";
  const busyRef = useRef(false);
  const auditSeq = useRef(0);
  const modeGenRef = useRef(0);

  // Switching between demo and live data must never mix the two sources.
  useEffect(() => {
    modeGenRef.current += 1;
    busyRef.current = false;
    auditSeq.current++;
    setAuditRunning(false);
    setAuditReport(null);
    setFixResults({});
    setTunerState(null);
    setLastPurge(null);
    setLastTunerAction(null);
    setLedger(null);
    setLastRollback(null);
  }, [bridgeMode]);

  /** Route a call to the daemon when online, or to the offline demo engine. */
  const invoke = useCallback(
    async <T,>(
      live: () => Promise<TypedRpcResult<T>>,
      demo: () => T,
      demoDelayMs = DEMO_LATENCY_MS
    ): Promise<T> => {
      const gen = modeGenRef.current;
      if (online) {
        try {
          const { payload, latencyMs } = await live();
          if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
          onLatency(latencyMs);
          return payload;
        } catch (err) {
          if (err instanceof StaleBridgeModeError) throw err;
          if (err instanceof IpcError && (err.status === 503 || err.status === 0)) {
            onDaemonUnreachable();
          }
          throw err;
        }
      }
      await sleep(demoDelayMs);
      if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
      return demo();
    },
    [online, onDaemonUnreachable, onLatency]
  );

  const fail = useCallback(
    (err: unknown, fallback: string) => {
      if (err instanceof StaleBridgeModeError) return;
      soundEngine.playAlert();
      notify(err instanceof Error && err.message ? err.message : fallback);
    },
    [notify]
  );

  // ── Ledger ────────────────────────────────────────────────────────────────
  const refreshLedger = useCallback(
    async (silent = false) => {
      if (!silent) setLedgerLoading(true);
      try {
        const snap = await invoke(rpcGetLedger, createMockLedgerSnapshot, silent ? 0 : 180);
        setLedger(snap);
      } catch (err) {
        if (!silent) fail(err, "读取安全账本失败");
      } finally {
        if (!silent) setLedgerLoading(false);
      }
    },
    [fail, invoke]
  );

  // ── Tuner ─────────────────────────────────────────────────────────────────
  const refreshTuner = useCallback(
    async (silent = false) => {
      if (!silent) setTunerLoading(true);
      try {
        const snap = await invoke(rpcGetTunerState, createMockTunerSnapshot, silent ? 0 : 220);
        setTunerState(snap);
      } catch (err) {
        if (!silent) fail(err, "读取调优状态失败");
      } finally {
        if (!silent) setTunerLoading(false);
      }
    },
    [fail, invoke]
  );

  /** Shared wrapper for every mutating tuner action. */
  const runTunerAction = useCallback(
    async (
      key: string,
      live: () => Promise<TypedRpcResult<TunerActionResult>>,
      demo: () => TunerActionResult,
      fallbackError: string
    ) => {
      if (busyRef.current) return;
      busyRef.current = true;
      setTunerBusyKey(key);
      setActivityState("tuning");
      bumpImpulse();
      soundEngine.playClick();
      try {
        const result = await invoke(live, demo);
        setLastTunerAction(result);
        if (result.ok) {
          soundEngine.playComplete();
        } else {
          soundEngine.playAlert();
        }
        notify(result.message);
        await Promise.all([refreshTuner(true), refreshLedger(true)]);
      } catch (err) {
        fail(err, fallbackError);
      } finally {
        busyRef.current = false;
        setTunerBusyKey(null);
        setActivityState("idle");
      }
    },
    [bumpImpulse, fail, invoke, notify, refreshLedger, refreshTuner, setActivityState]
  );

  const setPowerPlan = useCallback(
    (guid: string) =>
      runTunerAction(
        `plan:${guid}`,
        () => rpcSetPowerPlan(guid),
        () => mockSetPowerPlan(guid),
        "切换电源方案失败"
      ),
    [runTunerAction]
  );

  const setStartupItemEnabled = useCallback(
    (id: string, enabled: boolean) =>
      runTunerAction(
        `startup:${id}`,
        () => rpcSetStartupItemEnabled(id, enabled),
        () => mockSetStartupItemEnabled(id, enabled),
        "修改启动项失败"
      ),
    [runTunerAction]
  );

  const setProcessSuppressed = useCallback(
    (pid: number, suppressed: boolean) =>
      runTunerAction(
        `proc:${pid}`,
        () => rpcSetProcessSuppressed(pid, suppressed),
        () => mockSetProcessSuppressed(pid, suppressed),
        "修改进程调度失败"
      ),
    [runTunerAction]
  );

  const applyScenePreset = useCallback(
    (preset: ScenePresetId) =>
      runTunerAction(
        `scene:${preset}`,
        () => rpcApplyScenePreset(preset),
        () => mockApplyScenePreset(preset),
        "切换场景失败"
      ),
    [runTunerAction]
  );

  const purgeMemory = useCallback(
    async (includeStandby: boolean) => {
      if (busyRef.current) return;
      busyRef.current = true;
      setTunerBusyKey("purge");
      setActivityState("tuning");
      bumpImpulse();
      soundEngine.playScan();
      try {
        const result = await invoke(
          () => rpcPurgeMemory(includeStandby),
          () => mockPurgeMemory(includeStandby),
          620
        );
        setLastPurge(result);
        const mb = Math.round(result.reclaimed_bytes / (1024 * 1024)).toLocaleString();
        if (includeStandby && !result.standby_purged) {
          soundEngine.playAlert();
          notify("部分完成 · 回收 " + mb + " MB，Standby 未清空，请检查管理员权限。" + result.note);
        } else {
          soundEngine.playComplete();
          notify("内存释放完成 · 回收 " + mb + " MB");
        }
        await Promise.all([refreshTuner(true), refreshLedger(true)]);
      } catch (err) {
        fail(err, "内存释放失败");
      } finally {
        busyRef.current = false;
        setTunerBusyKey(null);
        setActivityState("idle");
      }
    },
    [bumpImpulse, fail, invoke, notify, refreshLedger, refreshTuner, setActivityState]
  );

  // ── Audit ─────────────────────────────────────────────────────────────────
  const runAudit = useCallback(async (silent = false) => {
    if (auditRunning && !silent) return;
    const seq = ++auditSeq.current;
    setAuditRunning(true);
    if (silent) {
      setFixResults({});
      setAuditReport(null);
    } else {
      setActivityState("auditing");
      bumpScan();
      soundEngine.playScan();
    }
    try {
      const report = await invoke(rpcRunAudit, createMockAuditReport, 1400);
      if (seq !== auditSeq.current) return;
      setAuditReport(report);
      setFixResults({});
      if (silent) return;
      soundEngine.playComplete();
      const issues = report.warn_count + report.critical_count;
      notify(
        `六维体检完成：健康评分 ${report.health_score}，${
          issues > 0 ? `发现 ${issues} 个需处理问题` : "未发现需处理问题"
        }`
      );
    } catch (err) {
      if (seq !== auditSeq.current) return;
      // A failed attempt is settled too. The shell only auto-loads null reports.
      setAuditReport({ error: err instanceof Error ? err.message : "体检失败" });
      if (!silent) fail(err, "系统体检失败");
    } finally {
      if (seq === auditSeq.current) {
        setAuditRunning(false);
        if (!silent) setActivityState("idle");
      }
    }
  }, [auditRunning, bumpScan, fail, invoke, notify, setActivityState]);

  const applyAuditFix = useCallback(
    async (finding: AuditFinding) => {
      const actionId = finding.fix_action_id;
      if (!actionId || fixingActionId) return;
      setFixingActionId(actionId);
      setActivityState("tuning");
      bumpImpulse();
      soundEngine.playClick();
      try {
        const result = await invoke(
          () => rpcApplyAuditFix(actionId),
          () => mockApplyAuditFix(actionId),
          520
        );
        setFixResults((prev) => ({ ...prev, [finding.id]: result }));
        if (result.applied) soundEngine.playComplete();
        notify(result.message);
        await Promise.all([refreshLedger(true), refreshTuner(true), result.applied && runAudit(true)]);
      } catch (err) {
        fail(err, "安全修复失败");
      } finally {
        setFixingActionId(null);
        setActivityState("idle");
      }
    },
    [bumpImpulse, fail, fixingActionId, runAudit, invoke, notify, refreshLedger, refreshTuner, setActivityState]
  );

  // ── Rollback ──────────────────────────────────────────────────────────────
  const runRollback = useCallback(
    async (
      key: string,
      live: () => Promise<TypedRpcResult<RollbackOutcome>>,
      demo: () => RollbackOutcome
    ) => {
      if (ledgerBusyKey) return;
      setLedgerBusyKey(key);
      setActivityState("tuning");
      bumpImpulse();
      soundEngine.playClick();
      try {
        const out = await invoke(live, demo, 420);
        setLastRollback(out);
        if (out.errors.length > 0) soundEngine.playAlert();
        else soundEngine.playComplete();
        notify(describeRollback(out));
        await Promise.all([refreshLedger(true), refreshTuner(true), out.rolled_back_ids.length > 0 && runAudit(true)]);
      } catch (err) {
        fail(err, "回滚失败");
      } finally {
        setLedgerBusyKey(null);
        setActivityState("idle");
      }
    },
    [bumpImpulse, fail, invoke, ledgerBusyKey, runAudit, notify, refreshLedger, refreshTuner, setActivityState]
  );

  const rollbackLedgerEntry = useCallback(
    (entryId: string) =>
      runRollback(
        `entry:${entryId}`,
        () => rpcRollbackLedgerEntry(entryId),
        () => mockRollbackLedgerEntry(entryId)
      ),
    [runRollback]
  );

  const rollbackCheckpoint = useCallback(
    (checkpointId: string) =>
      runRollback(
        `cp:${checkpointId}`,
        () => rpcRollbackCheckpoint(checkpointId),
        () => mockRollbackCheckpoint(checkpointId)
      ),
    [runRollback]
  );

  return {
    auditReport,
    auditRunning,
    fixingActionId,
    fixResults,
    runAudit,
    applyAuditFix,
    tunerState,
    tunerLoading,
    tunerBusyKey,
    lastPurge,
    lastTunerAction,
    refreshTuner,
    setPowerPlan,
    purgeMemory,
    setStartupItemEnabled,
    setProcessSuppressed,
    applyScenePreset,
    ledger,
    ledgerLoading,
    ledgerBusyKey,
    lastRollback,
    refreshLedger,
    rollbackLedgerEntry,
    rollbackCheckpoint,
  };
}
