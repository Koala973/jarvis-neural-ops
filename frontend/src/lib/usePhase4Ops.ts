import { useCallback, useEffect, useRef, useState } from "react";
import {
  addGameWhitelist as rpcAddGameWhitelist,
  applyGameGpuPolicy as rpcApplyGameGpuPolicy,
  BridgeMode,
  getGameState as rpcGetGameState,
  IpcError,
  pollGameGuardNow as rpcPollGameGuardNow,
  removeGameProfile as rpcRemoveGameProfile,
  removeGameWhitelist as rpcRemoveGameWhitelist,
  restoreGameSession as rpcRestoreGameSession,
  scanGameLibrary as rpcScanGameLibrary,
  setGameGuard as rpcSetGameGuard,
  TypedRpcResult,
  upsertGameProfile as rpcUpsertGameProfile,
} from "./ipc";
import {
  createMockGameState,
  mockAddGameWhitelist,
  mockApplyGameGpuPolicy,
  mockPollGameGuardNow,
  mockRemoveGameProfile,
  mockRemoveGameWhitelist,
  mockRestoreGameSession,
  mockScanGameLibrary,
  mockSetGameGuard,
  mockUpsertGameProfile,
} from "./mockData";
import { soundEngine } from "./sound";
import {
  CoreActivityState,
  GameActionResult,
  GameGuardMode,
  GameGuardSnapshot,
  GameProfile,
  GameScanReport,
} from "../types/protocol";

export interface Phase4Deps {
  bridgeMode: BridgeMode;
  setActivityState: (state: CoreActivityState) => void;
  bumpScan: () => void;
  bumpImpulse: () => void;
  notify: (msg: string) => void;
  onLatency: (ms: number) => void;
  onDaemonUnreachable: () => void;
  /** Game actions write ledger entries; let the shell refresh ledger/tuner views. */
  onSystemChanged: () => void;
}

export interface Phase4Ops {
  gameState: GameGuardSnapshot | null;
  gameLoaded: boolean;
  gameLoading: boolean;
  gameBusyKey: string | null;
  lastScan: GameScanReport | null;
  lastGameAction: GameActionResult | null;
  /** GPU/FSO policies pushed during this UI session, keyed by game id. */
  gpuApplied: Record<string, GameActionResult>;
  loadGame: () => Promise<void>;
  refreshGame: (silent?: boolean) => Promise<void>;
  setGuard: (enabled: boolean, mode: GameGuardMode, exitGraceSecs: number) => Promise<void>;
  toggleGuard: () => Promise<void>;
  scanLibrary: () => Promise<void>;
  upsertProfile: (profile: GameProfile, mask?: bigint) => Promise<boolean>;
  removeProfile: (id: string) => Promise<void>;
  applyGpuPolicy: (gameId: string) => Promise<void>;
  addWhitelist: (processName: string) => Promise<boolean>;
  removeWhitelist: (processName: string) => Promise<void>;
  pollNow: () => Promise<void>;
  restoreSession: () => Promise<void>;
}

const DEMO_LATENCY_MS = 320;

class StaleBridgeModeError extends Error {
  constructor() {
    super("stale bridge mode");
  }
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export function usePhase4Ops(deps: Phase4Deps): Phase4Ops {
  const {
    bridgeMode,
    setActivityState,
    bumpScan,
    bumpImpulse,
    notify,
    onLatency,
    onDaemonUnreachable,
    onSystemChanged,
  } = deps;

  const [gameState, setGameState] = useState<GameGuardSnapshot | null>(null);
  const [gameLoaded, setGameLoaded] = useState(false);
  const [gameLoading, setGameLoading] = useState(false);
  const [gameBusyKey, setGameBusyKey] = useState<string | null>(null);
  const [lastScan, setLastScan] = useState<GameScanReport | null>(null);
  const [lastGameAction, setLastGameAction] = useState<GameActionResult | null>(null);
  const [gpuApplied, setGpuApplied] = useState<Record<string, GameActionResult>>({});

  const online = bridgeMode === "online";
  const modeGenRef = useRef(0);
  const busyRef = useRef(false);
  const loadingGenRef = useRef<number | null>(null);
  const fetchSeqRef = useRef(0);
  const stateRef = useRef<GameGuardSnapshot | null>(null);
  stateRef.current = gameState;

  // Switching between demo and live data must never mix the two sources.
  useEffect(() => {
    modeGenRef.current += 1;
    busyRef.current = false;
    loadingGenRef.current = null;
    setGameState(null);
    setGameLoaded(false);
    setGameLoading(false);
    setGameBusyKey(null);
    setLastScan(null);
    setLastGameAction(null);
    setGpuApplied({});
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
          if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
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

  /** Fetch a snapshot and commit it only if the bridge mode has not changed meanwhile. */
  const fetchState = useCallback(
    async (delayMs: number): Promise<GameGuardSnapshot> => {
      const gen = modeGenRef.current;
      const seq = ++fetchSeqRef.current;
      const snap = await invoke(rpcGetGameState, createMockGameState, delayMs);
      if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
      // A newer fetch was issued meanwhile (e.g. after a mutation): never let an
      // older snapshot overwrite it.
      if (seq === fetchSeqRef.current) setGameState(snap);
      return snap;
    },
    [invoke]
  );

  const loadGame = useCallback(async () => {
    const gen = modeGenRef.current;
    if (loadingGenRef.current === gen) return;
    loadingGenRef.current = gen;
    setGameLoading(true);
    try {
      await fetchState(220);
      setGameLoaded(true);
    } catch (err) {
      if (err instanceof StaleBridgeModeError) return;
      fail(err, "读取游戏调度状态失败");
      // Mark loaded so the lazy loader does not spin; the page offers a retry.
      setGameLoaded(true);
    } finally {
      if (loadingGenRef.current === gen) {
        loadingGenRef.current = null;
        setGameLoading(false);
      }
    }
  }, [fail, fetchState]);

  const refreshGame = useCallback(
    async (silent = false) => {
      // Background refreshes yield to in-flight mutations, which refetch themselves.
      if (silent && busyRef.current) return;
      if (!silent) setGameLoading(true);
      try {
        await fetchState(silent ? 0 : 200);
        setGameLoaded(true);
      } catch (err) {
        if (!silent) fail(err, "读取游戏调度状态失败");
      } finally {
        if (!silent) setGameLoading(false);
      }
    },
    [fail, fetchState]
  );

  const refreshAfterWrite = useCallback(async () => {
    try {
      await fetchState(0);
    } catch (err) {
      if (err instanceof StaleBridgeModeError) throw err;
      notify("操作已返回，但状态刷新失败 · 当前显示可能过期，请手动刷新");
    }
  }, [fetchState, notify]);

  /** Shared wrapper for every mutating game action that returns GameActionResult. */
  const runAction = useCallback(
    async (
      key: string,
      activity: CoreActivityState,
      live: () => Promise<TypedRpcResult<GameActionResult>>,
      demo: () => GameActionResult,
      fallbackError: string,
      onDone?: (result: GameActionResult) => void
    ): Promise<GameActionResult | null> => {
      if (busyRef.current) return null;
      busyRef.current = true;
      const gen = modeGenRef.current;
      setGameBusyKey(key);
      setActivityState(activity);
      bumpImpulse();
      soundEngine.playClick();
      try {
        const result = await invoke(live, demo);
        if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
        setLastGameAction(result);
        onDone?.(result);
        if (result.ok) soundEngine.playComplete();
        else soundEngine.playAlert();
        notify(result.message);
        await refreshAfterWrite();
        if (result.ledger_entry_id || result.checkpoint_id) onSystemChanged();
        return result;
      } catch (err) {
        fail(err, fallbackError);
        return null;
      } finally {
        if (gen === modeGenRef.current) {
          busyRef.current = false;
          setGameBusyKey(null);
        }
        setActivityState("idle");
      }
    },
    [bumpImpulse, fail, refreshAfterWrite, invoke, notify, onSystemChanged, setActivityState]
  );

  const setGuard = useCallback(
    async (enabled: boolean, mode: GameGuardMode, exitGraceSecs: number) => {
      await runAction(
        "guard",
        "tuning",
        () => rpcSetGameGuard(enabled, mode, exitGraceSecs),
        () => mockSetGameGuard(enabled, mode, exitGraceSecs),
        "切换游戏守护失败"
      );
    },
    [runAction]
  );

  const toggleGuard = useCallback(async () => {
    let snap = stateRef.current;
    if (!snap) {
      try {
        snap = await fetchState(160);
        setGameLoaded(true);
      } catch (err) {
        fail(err, "读取游戏调度状态失败");
        return;
      }
    }
    await setGuard(!snap.guard_enabled, snap.mode, snap.exit_grace_secs);
  }, [fail, fetchState, setGuard]);

  const scanLibrary = useCallback(async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    const gen = modeGenRef.current;
    setGameBusyKey("scan");
    setActivityState("scanning");
    bumpScan();
    soundEngine.playScan();
    try {
      const report = await invoke(rpcScanGameLibrary, mockScanGameLibrary, 900);
      if (gen !== modeGenRef.current) throw new StaleBridgeModeError();
      setLastScan(report);
      soundEngine.playComplete();
      notify(
        `游戏库扫描完成：发现 ${report.discovered_count} 款，新增入库 ${report.added_count} 款，当前共 ${report.total_library_count} 款`
      );
      await refreshAfterWrite();
      setGameLoaded(true);
    } catch (err) {
      fail(err, "扫描游戏库失败");
    } finally {
      if (gen === modeGenRef.current) {
        busyRef.current = false;
        setGameBusyKey(null);
      }
      setActivityState("idle");
    }
  }, [bumpScan, fail, refreshAfterWrite, invoke, notify, setActivityState]);

  const upsertProfile = useCallback(
    async (profile: GameProfile, mask?: bigint) => {
      let payload = profile;
      if (mask !== undefined && mask > BigInt(Number.MAX_SAFE_INTEGER)) {
        // JSON.rawJSON emits an unquoted integer token for Rust's Option<u64>.
        const raw = (JSON as JSON & { rawJSON?: (s: string) => unknown }).rawJSON;
        if (!online || !raw) {
          notify("当前环境无法无损写入 64 位掩码，已取消保存");
          return false;
        }
        const exact = raw(mask.toString());
        const wire = { ...profile, toJSON: () => ({ ...profile, custom_core_mask: exact }) };
        payload = wire;
      } else if (profile.custom_core_mask !== null && !Number.isSafeInteger(profile.custom_core_mask)) {
        notify("高位掩码回读精度未知，请在配置策略中重新输入完整掩码");
        return false;
      }
      const result = await runAction(
        `profile:${profile.id}`,
        "tuning",
        () => rpcUpsertGameProfile(payload),
        () => mockUpsertGameProfile(profile),
        "保存游戏策略失败"
      );
      return result?.ok ?? false;
    },
    [runAction, online, notify]
  );

  const removeProfile = useCallback(
    async (id: string) => {
      await runAction(
        `remove:${id}`,
        "tuning",
        () => rpcRemoveGameProfile(id),
        () => mockRemoveGameProfile(id),
        "移除游戏失败"
      );
    },
    [runAction]
  );

  const applyGpuPolicy = useCallback(
    async (gameId: string) => {
      await runAction(
        `gpu:${gameId}`,
        "tuning",
        () => rpcApplyGameGpuPolicy(gameId),
        () => mockApplyGameGpuPolicy(gameId),
        "下发 GPU/FSO 策略失败",
        (result) => {
          if (result.ok) setGpuApplied((prev) => ({ ...prev, [gameId]: result }));
        }
      );
    },
    [runAction]
  );

  const addWhitelist = useCallback(
    async (processName: string) => {
      const result = await runAction(
        "whitelist:add",
        "tuning",
        () => rpcAddGameWhitelist(processName),
        () => mockAddGameWhitelist(processName),
        "添加白名单失败"
      );
      return result?.ok ?? false;
    },
    [runAction]
  );

  const removeWhitelist = useCallback(
    async (processName: string) => {
      await runAction(
        `whitelist:${processName}`,
        "tuning",
        () => rpcRemoveGameWhitelist(processName),
        () => mockRemoveGameWhitelist(processName),
        "移除白名单失败"
      );
    },
    [runAction]
  );

  const pollNow = useCallback(async () => {
    await runAction(
      "poll",
      "scanning",
      rpcPollGameGuardNow,
      mockPollGameGuardNow,
      "游戏守护巡检失败"
    );
  }, [runAction]);

  const restoreSession = useCallback(async () => {
    await runAction(
      "restore",
      "tuning",
      rpcRestoreGameSession,
      mockRestoreGameSession,
      "恢复游戏会话失败"
    );
  }, [runAction]);

  return {
    gameState,
    gameLoaded,
    gameLoading,
    gameBusyKey,
    lastScan,
    lastGameAction,
    gpuApplied,
    loadGame,
    refreshGame,
    setGuard,
    toggleGuard,
    scanLibrary,
    upsertProfile,
    removeProfile,
    applyGpuPolicy,
    addWhitelist,
    removeWhitelist,
    pollNow,
    restoreSession,
  };
}
