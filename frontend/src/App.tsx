import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Loader2,
  X,
  Command,
  Compass,
  Palette,
} from "lucide-react";
import "./styles.css";
import { AiConsolePage } from "./components/AiConsolePage";
import { AuditPage } from "./components/AuditPage";
import { BootBriefing } from "./components/BootBriefing";
import { CleanerPage } from "./components/CleanerPage";
import { CommandPalette, PaletteCommand } from "./components/CommandPalette";
import { DynamicIsland, GRADE_LABEL_ZH } from "./components/DynamicIsland";
import { GamePage } from "./components/GamePage";
import { LedgerPage } from "./components/LedgerPage";
import { OverviewPage } from "./components/OverviewPage";
import { RadialMenu, RadialSectorAction } from "./components/RadialMenu";
import { SettingsPage } from "./components/SettingsPage";
import { TunerPage } from "./components/TunerPage";
import {
  BridgeMode,
  callDaemonRpc,
  IpcError,
  probeBridgeHealth,
  relaunchElevated as rpcRelaunchElevated,
} from "./lib/ipc";
import {
  createMockCleanExecute,
  createMockCleanerScan,
  createMockLargeFileScan,
  createMockStatus,
  createMockTelemetry,
} from "./lib/mockData";
import {
  COCKPIT_GROUPS,
  COCKPIT_MODULES,
  CockpitPage,
  isCockpitPage,
} from "./lib/navigation";
import {
  cmdPaletteShortcut,
  detectIsMac,
  modShortcut,
  radialShortcut,
} from "./lib/platform";
import { soundEngine } from "./lib/sound";
import { useAmbientWeather } from "./lib/useAmbientWeather";
import { usePhase2Ops } from "./lib/usePhase2Ops";
import { usePhase3Ops } from "./lib/usePhase3Ops";
import { usePhase4Ops } from "./lib/usePhase4Ops";
import {
  CleanDeleteMode,
  CleanExecuteRequest,
  CleanExecuteResult,
  CleanScanResult,
  CoreActivityState,
  DaemonStatus,
  DEFAULT_JARVIS_CONFIG,
  JarvisConfig,
  LargeFileScanResult,
  ScenePresetId,
  TelemetrySnapshot,
  ThemeGrade,
} from "./types/protocol";

const LOCAL_CONFIG_KEY = "jarvis.cockpit.config.v1";
const RAIL_COLLAPSED_KEY = "jarvis.cockpit.rail_collapsed.v1";
const COMPACT_RAIL_BREAKPOINT = 1160;

function normalizeTheme(theme: unknown): ThemeGrade {
  return theme === "paper" ? "paper" : "obsidian";
}

function loadStoredConfig(): JarvisConfig {
  try {
    const raw = window.localStorage.getItem(LOCAL_CONFIG_KEY);
    if (!raw) return DEFAULT_JARVIS_CONFIG;
    const parsed = JSON.parse(raw) as Partial<JarvisConfig>;
    return {
      ...DEFAULT_JARVIS_CONFIG,
      ...parsed,
      theme: normalizeTheme(parsed.theme),
      effects: {
        ...DEFAULT_JARVIS_CONFIG.effects,
        ...(parsed.effects ?? {}),
      },
    };
  } catch {
    return DEFAULT_JARVIS_CONFIG;
  }
}

function saveStoredConfig(cfg: JarvisConfig): void {
  try {
    window.localStorage.setItem(LOCAL_CONFIG_KEY, JSON.stringify(cfg));
  } catch {
    // Ignore storage quota restrictions
  }
}

function loadStoredRailCollapsed(): boolean {
  try {
    return window.localStorage.getItem(RAIL_COLLAPSED_KEY) === "1";
  } catch {
    return false;
  }
}

function saveStoredRailCollapsed(collapsed: boolean): void {
  try {
    window.localStorage.setItem(RAIL_COLLAPSED_KEY, collapsed ? "1" : "0");
  } catch {
    // Ignore storage quota restrictions
  }
}

const GRADE_ORDER: ThemeGrade[] = ["obsidian", "paper"];
const THEME_COLOR: Record<ThemeGrade, string> = {
  obsidian: "#000000",
  paper: "#eaeef2",
};

const ADMIN_DISMISSED_KEY = "jarvis.admin-warning.dismissed";

function initialPageFromUrl(): CockpitPage {
  try {
    const p = new URLSearchParams(window.location.search).get("page");
    if (isCockpitPage(p)) {
      return p;
    }
  } catch {
    // Ignore invalid URL search
  }
  return "overview";
}

function initialThemeOverride(): ThemeGrade | null {
  try {
    const t = new URLSearchParams(window.location.search).get("theme");
    if (t === "obsidian" || t === "paper") return t;
    if (t === "dim") return "obsidian";
  } catch {
    // Ignore
  }
  return null;
}

export const App: React.FC = () => {
  const [config, setConfig] = useState<JarvisConfig>(() => {
    const base = loadStoredConfig();
    const override = initialThemeOverride();
    return override ? { ...base, theme: override } : base;
  });
  const [activePage, setActivePage] = useState<CockpitPage>(() => initialPageFromUrl());
  const [bridgeMode, setBridgeMode] = useState<BridgeMode>("demo");
  const [hostPlatform, setHostPlatform] = useState<string | null>(null);
  const [bridgeProbed, setBridgeProbed] = useState(false);
  const [latencyMs, setLatencyMs] = useState<number | null>(null);
  const [savingConfig, setSavingConfig] = useState(false);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [relaunchBusy, setRelaunchBusy] = useState(false);

  // Collapsible navigation rail (persisted + responsive <= 1160px auto-compact with manual session override)
  const [railCollapsed, setRailCollapsed] = useState<boolean>(() => {
    if (typeof window !== "undefined" && window.innerWidth <= COMPACT_RAIL_BREAKPOINT) {
      return true;
    }
    return loadStoredRailCollapsed();
  });
  const wasCompactViewportRef = useRef<boolean>(
    typeof window !== "undefined" ? window.innerWidth <= COMPACT_RAIL_BREAKPOINT : false
  );

  // Core visual & dialog focus state (no manual form selector)
  const [activityState, setActivityState] = useState<CoreActivityState>("idle");
  const [impulseTick, setImpulseTick] = useState(0);
  const [scanTick, setScanTick] = useState(0);
  const [dialogFocusSignal, setDialogFocusSignal] = useState(0);

  // Overlays
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [radialOpen, setRadialOpen] = useState(false);
  const [bootVisible, setBootVisible] = useState<boolean>(() => {
    try {
      const qs = new URLSearchParams(window.location.search);
      if (qs.get("noboot") === "1" || qs.has("page")) return false;
    } catch {
      // Ignore
    }
    return loadStoredConfig().effects.boot_briefing;
  });
  const [toast, setToast] = useState<string | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  // Live / Demo telemetry & daemon status
  const [{ telemetry, live }, setSample] = useState<{ telemetry: TelemetrySnapshot; live: boolean }>(
    () => ({ telemetry: createMockTelemetry(), live: false })
  );
  const [cpuHistory, setCpuHistory] = useState<number[]>([]);
  const [status, setStatus] = useState<DaemonStatus>(() =>
    createMockStatus("idle", false)
  );

  const [hasLiveStatus, setHasLiveStatus] = useState(false);
  // A successful health probe can precede the first actual telemetry and status RPCs.
  const awaitingSample = !bridgeProbed || (bridgeMode === "online" && (!live || !hasLiveStatus));
  const [warningDismissed, setWarningDismissed] = useState(() => {
    try {
      return window.sessionStorage.getItem(ADMIN_DISMISSED_KEY) === "1";
    } catch {
      return false;
    }
  });
  const dismissWarning = () => {
    setWarningDismissed(true);
    try {
      window.sessionStorage.setItem(ADMIN_DISMISSED_KEY, "1");
    } catch {
      // Keep the in-memory dismissal if the webview blocks storage.
    }
  };
  const daemonStatus = hasLiveStatus ? status : null;
  const isMac = detectIsMac(hostPlatform ?? daemonStatus?.platform);
  const kbdPalette = cmdPaletteShortcut(isMac);
  const kbdRadial = radialShortcut(isMac);
  const kbdRail = modShortcut(isMac, "B");
  const kbdDialog = modShortcut(isMac, "J");
  useEffect(() => {
    if (bridgeMode !== "online") setHasLiveStatus(false);
  }, [bridgeMode]);

  // Cleaner states
  const [deleteMode, setDeleteMode] = useState<CleanDeleteMode>(
    () => loadStoredConfig().default_delete_mode
  );
  const [scanning, setScanning] = useState(false);
  const [executing, setExecuting] = useState(false);
  const [scanResult, setScanResult] = useState<CleanScanResult | null>(null);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [executeResult, setExecuteResult] = useState<CleanExecuteResult | null>(
    null
  );
  const [largeScanning, setLargeScanning] = useState(false);
  const [largeResult, setLargeResult] = useState<LargeFileScanResult | null>(
    null
  );

  // Optional zero-privacy ambient weather (default OFF, never calls geolocation)
  const ambientWeather = useAmbientWeather();

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
    }
    toastTimerRef.current = window.setTimeout(() => {
      setToast(null);
    }, 3200);
  }, []);

  const toggleRailCollapsed = useCallback(() => {
    soundEngine.playClick();
    setRailCollapsed((prev) => {
      const next = !prev;
      saveStoredRailCollapsed(next);
      return next;
    });
  }, []);

  // Auto-compact rail when crossing <= 1160px; allow manual override in current session
  useEffect(() => {
    const onResize = () => {
      const isCompact = window.innerWidth <= COMPACT_RAIL_BREAKPOINT;
      if (isCompact !== wasCompactViewportRef.current) {
        wasCompactViewportRef.current = isCompact;
        if (isCompact) {
          setRailCollapsed(true);
        } else {
          setRailCollapsed(loadStoredRailCollapsed());
        }
      }
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  // P0 Safety Fix: Clear cleaner scan/selection/results immediately on bridgeMode transition
  // so demo categories can never be executed against real machine files.
  useEffect(() => {
    setScanResult(null);
    setSelectedIds([]);
    setExecuteResult(null);
    setLargeResult(null);
  }, [bridgeMode]);

  // Sync optical theme, ambient particles, reduced motion, and sound engine onto document root
  useEffect(() => {
    const root = document.documentElement;
    const effectiveTheme = config.theme;
    root.setAttribute("data-theme", effectiveTheme);
    document.title = "JARVIS";
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", THEME_COLOR[effectiveTheme]);
    root.setAttribute(
      "data-particles",
      config.effects.ambient_particles ? "on" : "off"
    );
    root.setAttribute(
      "data-reduced-motion",
      config.effects.reduced_motion ? "true" : "false"
    );
    soundEngine.setEnabled(config.effects.ui_sounds);
    saveStoredConfig(config);
  }, [config]);

  // Close overlays immediately if their effect toggle is turned off
  useEffect(() => {
    if (!config.effects.command_palette) setPaletteOpen(false);
  }, [config.effects.command_palette]);

  useEffect(() => {
    if (!config.effects.radial_menu) setRadialOpen(false);
  }, [config.effects.radial_menu]);

  useEffect(() => {
    if (!config.effects.boot_briefing) setBootVisible(false);
  }, [config.effects.boot_briefing]);

  // Helper to update config locally and persist to daemon when online
  const handleUpdateConfig = useCallback(
    async (next: JarvisConfig) => {
      soundEngine.playToggle(true);
      setConfig(next);
      setDeleteMode(next.default_delete_mode);

      if (bridgeMode !== "online") {
        return;
      }
      setSavingConfig(true);
      try {
        const { response, latencyMs: rtt } = await callDaemonRpc({
          type: "update_config",
          payload: next,
        });
        setLatencyMs(rtt);
        if (response.type === "config") {
          setConfig(response.payload);
        }
      } catch (err) {
        if (err instanceof IpcError && err.status === 503) {
          setBridgeMode("bridge_only");
        }
        showToast("配置已本地生效（守护同步稍后重试）");
      } finally {
        setSavingConfig(false);
      }
    },
    [bridgeMode, showToast]
  );

  const cycleTheme = useCallback(() => {
    const nextIdx = (GRADE_ORDER.indexOf(config.theme) + 1) % GRADE_ORDER.length;
    const nextTheme = GRADE_ORDER[nextIdx];
    void handleUpdateConfig({ ...config, theme: nextTheme });
    setImpulseTick((t) => t + 1);
    showToast(`光学色阶已切换至 ${GRADE_LABEL_ZH[nextTheme]} · ${nextTheme.toUpperCase()}`);
  }, [config, handleUpdateConfig, showToast]);

  // Initial bridge probe + periodic reconnect check
  const syncLiveBootstrap = useCallback(async () => {
    const probe = await probeBridgeHealth();
    if (probe.health?.platform) {
      setHostPlatform(probe.health.platform);
    }
    setBridgeMode(probe.mode);
    setBridgeProbed(true);

    if (probe.mode !== "online") {
      setLatencyMs(null);
      return;
    }

    try {
      const [cfgRes, statusRes, telRes] = await Promise.all([
        callDaemonRpc({ type: "get_config" }),
        callDaemonRpc({ type: "get_status" }),
        callDaemonRpc({ type: "get_telemetry" }),
      ]);
      setLatencyMs(telRes.latencyMs);
      if (cfgRes.response.type === "config") {
        const themeOverride = initialThemeOverride();
        const mergedCfg = themeOverride
          ? { ...cfgRes.response.payload, theme: themeOverride }
          : cfgRes.response.payload;
        setConfig(mergedCfg);
        setDeleteMode(mergedCfg.default_delete_mode);
      }
      if (statusRes.response.type === "status") {
        setStatus(statusRes.response.payload);
        if (statusRes.response.payload.platform) {
          setHostPlatform(statusRes.response.payload.platform);
        }
        setHasLiveStatus(true);
      }
      if (telRes.response.type === "telemetry") {
        const snap = telRes.response.payload;
        setSample({ telemetry: snap, live: true });
        setCpuHistory([snap.cpu_usage_pct]);
      }
    } catch {
      const recheck = await probeBridgeHealth();
      setBridgeMode(recheck.mode);
    }
  }, []);

  useEffect(() => {
    void syncLiveBootstrap();
  }, [syncLiveBootstrap]);

  // Auto-reconnect probe when not online
  useEffect(() => {
    if (bridgeMode === "online") return;
    const id = window.setInterval(() => {
      void syncLiveBootstrap();
    }, 5000);
    return () => window.clearInterval(id);
  }, [bridgeMode, syncLiveBootstrap]);

  // Live / Demo telemetry polling respecting high_freq_telemetry
  const pollIntervalMs = config.effects.high_freq_telemetry
    ? Math.max(500, config.telemetry_interval_ms)
    : 4000;

  useEffect(() => {
    let active = true;
    const tick = async () => {
      if (document.hidden) return;
      if (bridgeMode === "online") {
        try {
          const [telRes, statusRes] = await Promise.all([
            callDaemonRpc({ type: "get_telemetry" }),
            callDaemonRpc({ type: "get_status" }),
          ]);
          if (!active) return;
          setLatencyMs(telRes.latencyMs);
          if (telRes.response.type === "telemetry") {
            const snap = telRes.response.payload;
            setSample({ telemetry: snap, live: true });
            setCpuHistory((prev) => [...prev.slice(-29), snap.cpu_usage_pct]);
            if (snap.cpu_usage_pct >= 90 && activityState === "idle") {
              setActivityState("alert");
            } else if (snap.cpu_usage_pct < 85 && activityState === "alert") {
              setActivityState("idle");
            }
          }
          if (statusRes.response.type === "status") {
            setStatus(statusRes.response.payload);
            setHasLiveStatus(true);
          }
        } catch (err) {
          if (!active) return;
          if (err instanceof IpcError && (err.status === 503 || err.status === 0)) {
            const probe = await probeBridgeHealth();
            if (active) setBridgeMode(probe.mode);
          }
        }
      } else {
        const mockTel = createMockTelemetry();
        setSample({ telemetry: mockTel, live: false });
        setCpuHistory((prev) => [...prev.slice(-29), mockTel.cpu_usage_pct]);
        setStatus((prev) =>
          createMockStatus(activityState, prev.autostart_task_installed)
        );
      }
    };

    const timer = window.setInterval(() => {
      void tick();
    }, pollIntervalMs);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [activityState, bridgeMode, pollIntervalMs]);

  // Cleaner RPC actions
  const runCleanerScan = useCallback(async () => {
    if (scanning) return;
    soundEngine.playScan();
    setScanning(true);
    setActivityState("scanning");
    setScanTick((t) => t + 1);
    setExecuteResult(null);

    try {
      if (bridgeMode === "online") {
        const { response, latencyMs: rtt } = await callDaemonRpc({
          type: "scan_cleaner",
        });
        setLatencyMs(rtt);
        if (response.type === "clean_scan") {
          setScanResult(response.payload);
          setSelectedIds(
            response.payload.categories
              .filter((c) => c.default_selected)
              .map((c) => c.id)
          );
          soundEngine.playComplete();
          showToast(
            `深度扫描完成，发现 ${response.payload.categories.length} 个清理分类`
          );
        }
      } else {
        await new Promise((r) => setTimeout(r, 420));
        const mock = createMockCleanerScan();
        setScanResult(mock);
        setSelectedIds(
          mock.categories.filter((c) => c.default_selected).map((c) => c.id)
        );
        soundEngine.playComplete();
        showToast("演示态深度扫描完成（已勾选推荐安全项）");
      }
    } catch (err) {
      soundEngine.playAlert();
      showToast(err instanceof Error ? err.message : "深度扫描失败");
    } finally {
      setScanning(false);
      setActivityState("idle");
    }
  }, [bridgeMode, scanning, showToast]);

  const runLargeFileScan = useCallback(
    async (rootPath: string, minSizeMb: number, limit: number) => {
      if (largeScanning) return;
      soundEngine.playScan();
      setLargeScanning(true);
      setActivityState("scanning");
      setScanTick((t) => t + 1);

      try {
        if (bridgeMode === "online") {
          const { response, latencyMs: rtt } = await callDaemonRpc({
            type: "scan_large_files",
            payload: {
              root_path: rootPath,
              min_size_mb: minSizeMb,
              limit,
            },
          });
          setLatencyMs(rtt);
          if (response.type === "large_files") {
            setLargeResult(response.payload);
            soundEngine.playComplete();
            showToast(`大文件透视完成，命中 ${response.payload.entries.length} 个文件`);
          }
        } else {
          await new Promise((r) => setTimeout(r, 480));
          const mock = createMockLargeFileScan(rootPath, minSizeMb, limit);
          setLargeResult(mock);
          soundEngine.playComplete();
          showToast(`演示态透视完成，发现 ${mock.entries.length} 个大文件`);
        }
      } catch (err) {
        soundEngine.playAlert();
        showToast(err instanceof Error ? err.message : "大文件透视失败");
      } finally {
        setLargeScanning(false);
        setActivityState("idle");
      }
    },
    [bridgeMode, largeScanning, showToast]
  );

  const runExecuteClean = useCallback(
    async (req: CleanExecuteRequest) => {
      if (executing) return;
      soundEngine.playClick();
      setExecuting(true);
      setActivityState("cleaning");
      setImpulseTick((t) => t + 1);

      try {
        if (bridgeMode === "online") {
          const { response, latencyMs: rtt } = await callDaemonRpc({
            type: "execute_clean",
            payload: req,
          });
          setLatencyMs(rtt);
          if (response.type === "clean_result") {
            setExecuteResult(response.payload);
            soundEngine.playComplete();
            showToast("清理执行完成，战报已生成");
          }
        } else {
          await new Promise((r) => setTimeout(r, 460));
          const mock = createMockCleanExecute(req, scanResult);
          setExecuteResult(mock);
          soundEngine.playComplete();
          showToast("演示态清理执行完成，战报已生成");
        }
      } catch (err) {
        soundEngine.playAlert();
        showToast(err instanceof Error ? err.message : "清理执行失败");
      } finally {
        setExecuting(false);
        setActivityState("idle");
      }
    },
    [bridgeMode, executing, scanResult, showToast]
  );

  // P0 Safety Fix: Autostart install/uninstall also refreshes config so later theme updates never
  // send a stale autostart_enabled value that accidentally uninstalls the scheduled task.
  const handleAutostart = useCallback(
    async (install: boolean) => {
      setAutostartBusy(true);
      soundEngine.playClick();
      try {
        if (bridgeMode === "online") {
          const { response, latencyMs: rtt } = await callDaemonRpc({
            type: install ? "install_autostart_task" : "uninstall_autostart_task",
          });
          setLatencyMs(rtt);
          if (response.type === "ack") {
            showToast(response.payload.message);
          }
          const [st, cfgRes] = await Promise.all([
            callDaemonRpc({ type: "get_status" }),
            callDaemonRpc({ type: "get_config" }),
          ]);
          if (st.response.type === "status") {
            setStatus(st.response.payload);
            setHasLiveStatus(true);
          }
          if (cfgRes.response.type === "config") {
            const themeOverride = initialThemeOverride();
            const mergedCfg = themeOverride
              ? { ...cfgRes.response.payload, theme: themeOverride }
              : cfgRes.response.payload;
            setConfig(mergedCfg);
            setDeleteMode(mergedCfg.default_delete_mode);
          }
        } else {
          setStatus((prev) => ({
            ...prev,
            autostart_task_installed: install,
          }));
          setConfig((prev) => ({
            ...prev,
            autostart_enabled: install,
          }));
          showToast(
            install
              ? "演示态：已模拟安装 JarvisAuto 免 UAC 自启任务"
              : "演示态：已模拟卸载 JarvisAuto 自启任务"
          );
        }
      } catch (err) {
        soundEngine.playAlert();
        showToast(err instanceof Error ? err.message : "计划任务操作失败");
      } finally {
        setAutostartBusy(false);
      }
    },
    [bridgeMode, showToast]
  );

  // P0 Elevation Helper: Trigger UAC relaunch via daemon RPC and forward to subpages
  const relaunchingRef = useRef(false);
  const handleRelaunchElevated = useCallback(async () => {
    if (relaunchBusy) return;
    soundEngine.playClick();
    if (bridgeMode !== "online") {
      showToast("离线演示态下无法触发实机 UAC 提权，请先启动本地守护进程");
      return;
    }
    setRelaunchBusy(true);
    relaunchingRef.current = true;
    try {
      const { payload, latencyMs: rtt } = await rpcRelaunchElevated();
      setLatencyMs(rtt);
      soundEngine.playComplete();
      showToast(payload.message || "已请求管理员权限重启守护进程，请在 UAC 弹窗中确认");
    } catch (err) {
      relaunchingRef.current = false;
      soundEngine.playAlert();
      showToast(err instanceof Error ? err.message : "请求管理员提权失败");
    } finally {
      setRelaunchBusy(false);
    }
  }, [bridgeMode, relaunchBusy, showToast]);

  // Notify jarvis-ui bridge on window close so daemon & tray icon exit cleanly unless close_to_tray is enabled.
  useEffect(() => {
    if (bridgeMode !== "online") return;
    const onPageHide = () => {
      if (relaunchingRef.current) return;
      try {
        navigator.sendBeacon("/api/window-closed");
      } catch {
        // Ignore browser unload restrictions
      }
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [bridgeMode]);

  const bumpScan = useCallback(() => setScanTick((t) => t + 1), []);
  const bumpImpulse = useCallback(() => setImpulseTick((t) => t + 1), []);
  const handleDaemonUnreachable = useCallback(() => {
    void probeBridgeHealth().then((probe) => setBridgeMode(probe.mode));
  }, []);

  // Phase 2: system audit / device tuner / transactional ledger
  const ops = usePhase2Ops({
    bridgeMode,
    setActivityState,
    bumpScan,
    bumpImpulse,
    notify: showToast,
    onLatency: setLatencyMs,
    onDaemonUnreachable: handleDaemonUnreachable,
  });
  const [ledgerFocusId, setLedgerFocusId] = useState<string | null>(null);
  const {
    refreshTuner,
    refreshLedger,
    runAudit: runAuditOp,
    tunerState,
    tunerLoading,
    auditReport,
    auditRunning,
  } = ops;

  // Lazy-load audit on first visit; refresh ledger on every visit
  useEffect(() => {
    if (!bridgeProbed) return;
    if (activePage === "audit" && !auditReport && !auditRunning) void runAuditOp();
  }, [activePage, bridgeMode, bridgeProbed, auditReport, auditRunning, runAuditOp]);

  useEffect(() => {
    if (!bridgeProbed) return;
    if (activePage === "tuner" && !tunerState && !tunerLoading) void refreshTuner();
  }, [activePage, bridgeMode, bridgeProbed, refreshTuner, tunerLoading, tunerState]);

  useEffect(() => {
    if (!bridgeProbed) return;
    if (activePage === "ledger") void refreshLedger();
  }, [activePage, bridgeMode, bridgeProbed, refreshLedger]);

  useEffect(() => {
    if (activePage !== "ledger") setLedgerFocusId(null);
  }, [activePage]);

  // Phase 3: standalone AI cortex & dual-path voice
  const handleSystemChanged = useCallback(() => {
    void refreshLedger(true);
    void refreshTuner(true);
  }, [refreshLedger, refreshTuner]);

  const ai = usePhase3Ops({
    bridgeMode,
    voiceAnnouncer: config.effects.voice_announcer,
    setActivityState,
    bumpImpulse,
    notify: showToast,
    onLatency: setLatencyMs,
    onDaemonUnreachable: handleDaemonUnreachable,
    onSystemChanged: handleSystemChanged,
  });
  const [aiDrawerOpen, setAiDrawerOpen] = useState(false);
  const { aiLoaded, aiLoading, loadAi, sendAiMessage } = ai;

  useEffect(() => {
    if (activePage !== "ai") setAiDrawerOpen(false);
  }, [activePage]);

  // Phase 4: game resource scheduling (CPU topology / per-game policy / guard)
  const game = usePhase4Ops({
    bridgeMode,
    setActivityState,
    bumpScan,
    bumpImpulse,
    notify: showToast,
    onLatency: setLatencyMs,
    onDaemonUnreachable: handleDaemonUnreachable,
    onSystemChanged: handleSystemChanged,
  });
  const {
    gameState,
    gameLoaded,
    gameLoading,
    loadGame,
    refreshGame,
    scanLibrary,
    toggleGuard,
  } = game;

  // Background silent warm-up after bridgeProbed so Overview living core has real local context immediately
  useEffect(() => {
    if (!bridgeProbed) return;
    if (!aiLoaded && !aiLoading) void loadAi();
  }, [aiLoaded, aiLoading, bridgeMode, bridgeProbed, loadAi]);

  useEffect(() => {
    if (!bridgeProbed) return;
    if (!tunerState && !tunerLoading) void refreshTuner(true);
  }, [bridgeMode, bridgeProbed, refreshTuner, tunerLoading, tunerState]);

  useEffect(() => {
    if (!bridgeProbed) return;
    if (!gameLoaded && !gameLoading) void loadGame();
  }, [bridgeMode, bridgeProbed, gameLoaded, gameLoading, loadGame]);

  // Keep game guard state in sync even after leaving GamePage so stale "游戏守护中" never lingers
  const liveGuardArmed = Boolean(
    gameState?.guard_enabled ||
      gameState?.active_session ||
      status.active_state === "gaming"
  );
  useEffect(() => {
    if (!bridgeProbed || bridgeMode !== "online" || !gameLoaded || !liveGuardArmed) return;
    const intervalMs = activePage === "game" ? 5000 : 8000;
    const id = window.setInterval(() => {
      if (!document.hidden) void refreshGame(true);
    }, intervalMs);
    return () => window.clearInterval(id);
  }, [activePage, bridgeMode, bridgeProbed, gameLoaded, liveGuardArmed, refreshGame]);

  // Immediate reconcile whenever daemon status.active_state diverges from cached gameState.active_session
  useEffect(() => {
    if (!bridgeProbed || bridgeMode !== "online" || !gameLoaded) return;
    const daemonGaming = status.active_state === "gaming";
    const cachedGaming = Boolean(gameState?.active_session);
    if (daemonGaming !== cachedGaming) {
      void refreshGame(true);
    }
  }, [bridgeMode, bridgeProbed, gameLoaded, gameState?.active_session, refreshGame, status.active_state]);

  // Foreground tasks win; otherwise an active game session lights the gaming state.
  const displayActivity: CoreActivityState =
    activityState !== "idle"
      ? activityState
      : gameState?.active_session ||
          (bridgeMode === "online" && status.active_state === "gaming")
        ? "gaming"
        : "idle";

  const toggleVoiceAnnouncer = useCallback(() => {
    const next = !config.effects.voice_announcer;
    void handleUpdateConfig({
      ...config,
      effects: { ...config.effects, voice_announcer: next },
    });
    showToast(next ? "语音播报已开启：AI 新回复将自动朗读" : "语音播报已关闭");
  }, [config, handleUpdateConfig, showToast]);

  const openAiConfig = useCallback(() => {
    soundEngine.playClick();
    setActivePage("ai");
    setAiDrawerOpen(true);
  }, []);

  const replayBriefing = useCallback(() => {
    soundEngine.playScan();
    setBootVisible(true);
  }, []);

  const finishBoot = useCallback(() => setBootVisible(false), []);

  const navigate = useCallback((page: CockpitPage) => {
    soundEngine.playClick();
    setActivePage(page);
  }, []);

  const openLedger = useCallback((entryId: string | null) => {
    soundEngine.playClick();
    setActivePage("ledger");
    setLedgerFocusId(entryId);
  }, []);

  const focusOverviewDialog = useCallback(() => {
    soundEngine.playClick();
    setActivePage("overview");
    setDialogFocusSignal((prev) => Math.max(Date.now(), prev + 1));
  }, []);

  // One-click deep handoff to 02 AI Cortex (e.g. from BSOD crash forensics)
  const handleAskAi = useCallback(
    (prompt: string) => {
      const trimmed = prompt.trim();
      if (!trimmed) return;
      soundEngine.playClick();
      setActivePage("ai");
      void (async () => {
        if (!aiLoaded && !aiLoading) {
          await loadAi();
        }
        await sendAiMessage(trimmed, true);
      })();
    },
    [aiLoaded, aiLoading, loadAi, sendAiMessage]
  );

  // Global keyboard shortcuts (completely shielded while BootBriefing is visible)
  useEffect(() => {
    if (bootVisible) return;

    const onKeyDown = (e: KeyboardEvent) => {
      const keyLower = e.key.toLowerCase();

      // Ctrl+Shift+K / Cmd+Shift+K: Command Palette
      const primaryMod = isMac ? e.metaKey || e.ctrlKey : e.ctrlKey && !e.metaKey;
      if (primaryMod && e.shiftKey && !e.altKey && keyLower === "k") {
        if (!config.effects.command_palette) return;
        e.preventDefault();
        soundEngine.playClick();
        setRadialOpen(false);
        setPaletteOpen((v) => !v);
        return;
      }

      // Alt+Q / Option+Q: Radial Tactical Wheel
      if (e.altKey && !e.ctrlKey && !e.metaKey && keyLower === "q") {
        if (!config.effects.radial_menu) return;
        e.preventDefault();
        soundEngine.playClick();
        setPaletteOpen(false);
        setRadialOpen((v) => !v);
        return;
      }

      // Ctrl+B / Cmd+B: Toggle Collapsible Navigation Rail
      if (primaryMod && !e.shiftKey && !e.altKey && keyLower === "b") {
        e.preventDefault();
        toggleRailCollapsed();
        return;
      }

      // Ctrl+J / Cmd+J: Jump to Overview & focus central Jarvis dialog
      if (primaryMod && !e.shiftKey && !e.altKey && keyLower === "j") {
        e.preventDefault();
        setPaletteOpen(false);
        setRadialOpen(false);
        focusOverviewDialog();
        return;
      }

      // Alt+1..8: Direct module navigation aligned with COCKPIT_MODULES
      if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key >= "1" && e.key <= "8") {
        const idx = Number(e.key) - 1;
        const target = COCKPIT_MODULES[idx];
        if (target) {
          e.preventDefault();
          setPaletteOpen(false);
          setRadialOpen(false);
          if (target.id === "ledger") openLedger(null);
          else navigate(target.id);
        }
        return;
      }

      if (e.key === "Escape") {
        setPaletteOpen(false);
        setRadialOpen(false);
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    bootVisible,
    config.effects.command_palette,
    config.effects.radial_menu,
    focusOverviewDialog,
    isMac,
    navigate,
    openLedger,
    toggleRailCollapsed,
  ]);

  const quickDeepScan = useCallback(() => {
    setActivePage("cleaner");
    void runCleanerScan();
  }, [runCleanerScan]);

  const { runAudit, purgeMemory, applyScenePreset } = ops;

  const quickAudit = useCallback(() => {
    setActivePage("audit");
    void runAudit();
  }, [runAudit]);

  const quickPurge = useCallback(() => {
    setActivePage("tuner");
    void purgeMemory(true);
  }, [purgeMemory]);

  const quickScene = useCallback(
    (preset: ScenePresetId) => {
      setActivePage("tuner");
      void applyScenePreset(preset);
    },
    [applyScenePreset]
  );

  const quickGameScan = useCallback(() => {
    setActivePage("game");
    void scanLibrary();
  }, [scanLibrary]);

  const quickToggleGuard = useCallback(() => {
    setActivePage("game");
    void toggleGuard();
  }, [toggleGuard]);

  const guardOn = Boolean(gameState?.guard_enabled);
  const gameSessionActive = Boolean(gameState?.active_session) || displayActivity === "gaming";
  const pendingApprovalCount = useMemo(
    () =>
      ai.messages.reduce(
        (sum, m) => sum + m.approvals.filter((a) => a.status === "pending").length,
        0
      ),
    [ai.messages]
  );

  const paletteCommands = useMemo<PaletteCommand[]>(
    () => [
      ...COCKPIT_MODULES.map((mod) => ({
        id: `nav-${mod.id}`,
        label: `前往 · ${mod.code} ${mod.label}`,
        group: "NAVIGATION",
        shortcut: mod.shortcut,
        keywords: `${mod.code} ${mod.label} ${mod.keywords}`,
        run: () => (mod.id === "ledger" ? openLedger(null) : navigate(mod.id)),
      })),
      {
        id: "focus-core-dialog",
        label: "中枢 · 聚焦首页中央直连对话框",
        group: "COMMAND",
        shortcut: kbdDialog,
        keywords: "dialog chat core focus 对话 聚焦 中央",
        run: focusOverviewDialog,
      },
      {
        id: "toggle-rail",
        label: railCollapsed ? "导航 · 展开左侧导航栏" : "导航 · 收起左侧导航栏为紧凑图标轨",
        group: "COMMAND",
        shortcut: kbdRail,
        keywords: "rail sidebar collapse expand 导航栏 折叠 展开 折栏",
        run: toggleRailCollapsed,
      },
      {
        id: "act-audit",
        label: "执行 · 运行六维全机体检",
        group: "AUDIT",
        keywords: "audit run health bsod 体检 全机 六维 蓝屏 运行",
        run: quickAudit,
      },
      {
        id: "act-scan",
        label: "执行 · 一键并发深度清理扫描",
        group: "CLEANER",
        keywords: "scan cleaner deep 一键 扫描",
        run: quickDeepScan,
      },
      {
        id: "act-purge",
        label: "执行 · 一键释放内存（含 Standby）",
        group: "TUNER",
        keywords: "purge memory standby ram 释放 内存 清理",
        run: quickPurge,
      },
      ...(
        [
          ["balanced", "均衡 Balanced"],
          ["focus", "专注 Focus"],
          ["performance", "性能 Performance"],
          ["quiet", "静音 Quiet"],
        ] as [ScenePresetId, string][]
      ).map(([preset, label]) => ({
        id: `scene-${preset}`,
        label: `场景 · 切换至${label}`,
        group: "TUNER",
        keywords: `scene preset ${preset} 场景 预设 ${label}`,
        run: () => quickScene(preset),
      })),
      {
        id: "act-game-scan",
        label: "执行 · 扫描本机游戏库（Steam / Epic / WeGame）",
        group: "GAME GUARD",
        keywords: "game library scan steam epic wegame 游戏库 扫描 入库",
        run: quickGameScan,
      },
      {
        id: "act-game-guard",
        label: gameState
          ? guardOn
            ? "游戏 · 关闭游戏守护（切换为待命）"
            : "游戏 · 开启游戏守护（自动进退场调度）"
          : "游戏 · 开关游戏守护",
        group: "GAME GUARD",
        keywords: "game guard toggle armed standby 游戏 守护 开关 待命",
        run: quickToggleGuard,
      },
      {
        id: "ai-config",
        label: "AI · 打开 API 与双路语音配置",
        group: "AI CORTEX",
        keywords: "ai api key model provider stt tts 配置 密钥 模型 语音 识别 播报",
        run: openAiConfig,
      },
      {
        id: "toggle-voice",
        label: config.effects.voice_announcer
          ? "语音 · 关闭语音播报（立即停播）"
          : "语音 · 开启语音播报（AI 回复自动朗读）",
        group: "AI CORTEX",
        keywords: "voice announcer tts speak mute 语音 播报 朗读 静音 开关",
        run: toggleVoiceAnnouncer,
      },
      {
        id: "theme-obsidian",
        label: "色阶 · 切换至极夜纯黑（OBSIDIAN）",
        group: "OPTICS",
        keywords: "obsidian dark black 极夜 纯黑 黑",
        run: () => void handleUpdateConfig({ ...config, theme: "obsidian" }),
      },
      {
        id: "theme-paper",
        label: "色阶 · 切换至灰纸白（PAPER）",
        group: "OPTICS",
        keywords: "paper light silver 冷银 纸白 白",
        run: () => void handleUpdateConfig({ ...config, theme: "paper" }),
      },
      {
        id: "toggle-glass-core",
        label: config.effects.glass_core
          ? "核心 · 关闭 3D 玻璃核心（释放 WebGL 0 GPU）"
          : "核心 · 开启 3D 莫比乌斯玻璃核心",
        group: "EFFECTS",
        keywords: "glass core webgl gpu 玻璃 核心 开关",
        run: () =>
          void handleUpdateConfig({
            ...config,
            effects: {
              ...config.effects,
              glass_core: !config.effects.glass_core,
            },
          }),
      },
      {
        id: "replay-boot",
        label: "仪式 · 重播开机战术简报",
        group: "EFFECTS",
        keywords: "boot briefing 简报 重播 开机 自检",
        run: replayBriefing,
      },
    ],
    [
      config,
      focusOverviewDialog,
      gameState,
      guardOn,
      handleUpdateConfig,
      kbdDialog,
      kbdRail,
      navigate,
      openAiConfig,
      openLedger,
      quickAudit,
      quickDeepScan,
      quickGameScan,
      quickPurge,
      quickScene,
      quickToggleGuard,
      railCollapsed,
      replayBriefing,
      toggleRailCollapsed,
      toggleVoiceAnnouncer,
    ]
  );

  // 8-Direction Golden Tactical Wheel (N, NE, E, SE, S, SW, W, NW)
  const radialActions = useMemo<RadialSectorAction[]>(
    () => [
      {
        id: "r-overview",
        label: "总览驾驶舱",
        sub: "N · OVERVIEW",
        run: () => navigate("overview"),
      },
      {
        id: "r-ai",
        label: "AI 中枢",
        sub: "NE · CORTEX",
        run: () => navigate("ai"),
      },
      {
        id: "r-audit",
        label: "全机体检",
        sub: "E · AUDIT",
        run: quickAudit,
      },
      {
        id: "r-scan",
        label: "深度扫描",
        sub: "SE · CLEANER",
        run: quickDeepScan,
      },
      {
        id: "r-purge",
        label: "释放内存",
        sub: "S · PURGE",
        run: quickPurge,
      },
      {
        id: "r-guard",
        label: gameState ? (guardOn ? "关闭守护" : "开启守护") : "游戏守护",
        sub: gameState ? (guardOn ? "SW · GUARD ON" : "SW · GUARD OFF") : "SW · GUARD",
        run: quickToggleGuard,
      },
      {
        id: "r-ledger",
        label: "安全账本",
        sub: "W · LEDGER",
        run: () => openLedger(null),
      },
      {
        id: "r-theme",
        label: "切换色阶",
        sub: `${GRADE_LABEL_ZH[config.theme]} · ${config.theme.toUpperCase()}`,
        run: cycleTheme,
      },
    ],
    [
      config.theme,
      cycleTheme,
      gameState,
      guardOn,
      navigate,
      openLedger,
      quickAudit,
      quickDeepScan,
      quickPurge,
      quickToggleGuard,
    ]
  );

  const memPct =
    telemetry.memory_total_bytes > 0
      ? (telemetry.memory_used_bytes / telemetry.memory_total_bytes) * 100
      : 0;

  const connLabel =
    bridgeMode === "online"
      ? "实机守护在线"
      : bridgeMode === "bridge_only"
        ? "守护进程离线"
        : "离线演示态";

  return (
    <div className={`jv-shell ${railCollapsed ? "rail-collapsed" : ""}`}>
      {/* Left Navigation Rail (216px expanded <-> 60px compact icon rail) */}
      <nav className="jv-rail" aria-label="JARVIS 主导航">
        <div className="jv-rail-top">
          <div className="jv-brand">
            <div className="jv-brand-row">
              <button
                type="button"
                className="jv-brand-mark jv-brand-logo-btn"
                onClick={toggleRailCollapsed}
                aria-expanded={!railCollapsed}
                aria-label={railCollapsed ? "展开导航栏" : "收起导航栏"}
                title={railCollapsed ? undefined : `点击 Logo 收起导航栏 (${kbdRail})`}
              >
                <img
                  src="/jarvis-logo.png"
                  alt="JARVIS"
                  className="jv-brand-logo-img"
                  draggable={false}
                />
                {railCollapsed && (
                  <span
                    className={`jv-brand-mark-dot ${bridgeMode}`}
                    aria-label={connLabel}
                  />
                )}
                {railCollapsed && (
                  <span className="jv-rail-tooltip" role="tooltip">
                    <span className="jv-rail-tooltip-name">展开导航栏 · {connLabel}</span>
                    <span className="jv-kbd">{kbdRail}</span>
                  </span>
                )}
              </button>
              {!railCollapsed && (
                <div
                  className="jv-brand-text"
                  onClick={toggleRailCollapsed}
                  role="button"
                  tabIndex={-1}
                  title={`点击收起导航栏 (${kbdRail})`}
                  style={{ cursor: "pointer" }}
                >
                  <span className="jv-brand-title">JARVIS</span>
                  <span className="jv-brand-sub">v{status.version}</span>
                </div>
              )}
            </div>

            {!railCollapsed && (
              <div className="jv-conn-pill">
                <span className={`jv-conn-dot ${bridgeMode}`} />
                <span>{connLabel}</span>
              </div>
            )}
          </div>

          <div className="jv-nav-groups">
            {COCKPIT_GROUPS.map((group, groupIdx) => (
              <div key={group.id} className="jv-nav-group">
                {railCollapsed ? (
                  groupIdx > 0 && <div className="jv-nav-divider" aria-hidden="true" />
                ) : (
                  <div className="jv-nav-label">{group.label}</div>
                )}

                {group.modules.map((mod) => {
                  const Icon = mod.Icon;
                  const isActive = activePage === mod.id;
                  const hasAlertDot =
                    (mod.id === "ai" && pendingApprovalCount > 0) ||
                    (mod.id === "game" && gameSessionActive);

                  return (
                    <button
                      key={mod.id}
                      type="button"
                      className={`jv-nav-btn ${isActive ? "active" : ""}`}
                      aria-current={isActive ? "page" : undefined}
                      aria-label={`${mod.code} ${mod.label} (${mod.shortcut})`}
                      onClick={() =>
                        mod.id === "ledger" ? openLedger(null) : navigate(mod.id)
                      }
                    >
                      <span className="jv-nav-left">
                        <Icon size={16} strokeWidth={1.8} />
                        {!railCollapsed && <span className="jv-nav-name">{mod.label}</span>}
                      </span>

                      {!railCollapsed && (
                        <span className="jv-nav-right">
                          {hasAlertDot && <span className="jv-nav-live-dot" aria-hidden="true" />}
                          <span className="jv-nav-code">{mod.code}</span>
                        </span>
                      )}

                      {railCollapsed && hasAlertDot && (
                        <span className="jv-nav-compact-dot" aria-hidden="true" />
                      )}

                      {railCollapsed && (
                        <span className="jv-rail-tooltip" role="tooltip">
                          <span className="jv-rail-tooltip-code">{mod.code}</span>
                          <span className="jv-rail-tooltip-name">{mod.label}</span>
                          <span className="jv-kbd">{mod.shortcut}</span>
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            ))}
          </div>
        </div>

        <div className="jv-rail-footer">
          {railCollapsed ? (
            <div className="jv-rail-footer-compact">
              <button
                type="button"
                className="jv-rail-icon-act"
                onClick={cycleTheme}
                aria-label={`切换光学色阶（当前：${GRADE_LABEL_ZH[config.theme]}）`}
              >
                <Palette size={15} />
                <span className="jv-rail-tooltip" role="tooltip">
                  <span className="jv-rail-tooltip-name">
                    {GRADE_LABEL_ZH[config.theme]} · {config.theme.toUpperCase()}
                  </span>
                </span>
              </button>

              {config.effects.command_palette && (
                <button
                  type="button"
                  className="jv-rail-icon-act"
                  aria-label={`打开命令面板 (${kbdPalette})`}
                  onClick={() => {
                    soundEngine.playClick();
                    setRadialOpen(false);
                    setPaletteOpen(true);
                  }}
                >
                  <Command size={15} />
                  <span className="jv-rail-tooltip" role="tooltip">
                    <span className="jv-rail-tooltip-name">命令面板</span>
                    <span className="jv-kbd">{kbdPalette}</span>
                  </span>
                </button>
              )}

              {config.effects.radial_menu && (
                <button
                  type="button"
                  className="jv-rail-icon-act"
                  aria-label={`打开径向战术轮盘 (${kbdRadial})`}
                  onClick={() => {
                    soundEngine.playClick();
                    setPaletteOpen(false);
                    setRadialOpen(true);
                  }}
                >
                  <Compass size={15} />
                  <span className="jv-rail-tooltip" role="tooltip">
                    <span className="jv-rail-tooltip-name">径向轮盘</span>
                    <span className="jv-kbd">{kbdRadial}</span>
                  </span>
                </button>
              )}
            </div>
          ) : (
            <>
              <div>
                <div className="jv-nav-label" style={{ paddingLeft: 0 }}>
                  OPTICAL GRADE
                </div>
                <div className="jv-grade-switcher">
                  {GRADE_ORDER.map((g) => (
                    <button
                      key={g}
                      type="button"
                      className={`jv-grade-btn ${config.theme === g ? "active" : ""}`}
                      aria-pressed={config.theme === g}
                      title={`${GRADE_LABEL_ZH[g]} · ${g.toUpperCase()}`}
                      onClick={() => void handleUpdateConfig({ ...config, theme: g })}
                    >
                      {GRADE_LABEL_ZH[g]}
                    </button>
                  ))}
                </div>
              </div>

              <div className="jv-shortcut-row">
                {config.effects.command_palette && (
                  <button
                    type="button"
                    className="jv-shortcut-btn"
                    onClick={() => {
                      soundEngine.playClick();
                      setRadialOpen(false);
                      setPaletteOpen(true);
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                      <Command size={12} /> 命令面板
                    </span>
                    <span className="jv-kbd">{kbdPalette}</span>
                  </button>
                )}

                {config.effects.radial_menu && (
                  <button
                    type="button"
                    className="jv-shortcut-btn"
                    onClick={() => {
                      soundEngine.playClick();
                      setPaletteOpen(false);
                      setRadialOpen(true);
                    }}
                  >
                    <span style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
                      <Compass size={12} /> 径向轮盘
                    </span>
                    <span className="jv-kbd">{kbdRadial}</span>
                  </button>
                )}
              </div>
            </>
          )}
        </div>
      </nav>

      {/* Main Cockpit Surface */}
      <main className="jv-main">
        {!isMac && bridgeMode === "online" && daemonStatus && !daemonStatus.is_elevated && !warningDismissed && (
          <div className="jv-admin-warning" role="status">
            <AlertTriangle size={16} aria-hidden="true" />
            <span>
              <strong>未使用管理员权限启动，可能存在功能限制</strong>（如蓝屏转储读取、系统盘缓存清理、Standby 内存释放、HKLM 启动项与软件彻底卸载）
            </span>
            <button
              className="jv-btn jv-btn-sm jv-btn-outline"
              type="button"
              disabled={relaunchBusy}
              aria-busy={relaunchBusy}
              onClick={() => void handleRelaunchElevated()}
            >
              {relaunchBusy && <Loader2 size={12} className="jv-spin" />}
              {relaunchBusy ? "请求中…" : "以管理员重启"}
            </button>
            <button type="button" className="jv-icon-btn" aria-label="关闭管理员权限提示"
              onClick={dismissWarning}>
              <X size={14} />
            </button>
          </div>
        )}
        {bridgeProbed && bridgeMode !== "online" && (
          <div className="jv-offline-banner" role="status">
            <div>
              <strong>
                {bridgeMode === "bridge_only" ? "DAEMON OFFLINE" : "OFFLINE DEMO"}
              </strong>
              <span>
                {bridgeMode === "bridge_only"
                  ? "本地桥接已就绪，正在等待 jarvis-daemon 守护进程上线；当前展示演示数据，上线后将自动切换为实机数据。"
                  : "当前处于纯前端离线演示态（未连接 jarvis-ui 桥接服务），支持体验全部交互与演示扫描，后端在线后自动切回真实数据。"}
              </span>
            </div>
            <button
              type="button"
              className="jv-btn jv-btn-outline jv-btn-sm"
              onClick={() => void syncLiveBootstrap()}
            >
              立即重连
            </button>
          </div>
        )}

        <div className="jv-stage-viewport">
          <DynamicIsland
            visible={config.effects.dynamic_island && !awaitingSample}
            activePage={activePage}
            bridgeMode={bridgeMode}
            activityState={displayActivity}
            cpuPct={telemetry.cpu_usage_pct}
            memPct={memPct}
            theme={config.theme}
            forceCollapse={paletteOpen || radialOpen || bootVisible || aiDrawerOpen}
            onSelectPage={(page) =>
              page === "ledger" ? openLedger(null) : navigate(page)
            }
          />

          {activePage === "overview" && awaitingSample ? (
            <div className="jv-empty" role="status">
              <Loader2 size={14} className="jv-spin" /> 正在读取系统状态和硬件数据…
            </div>
          ) : activePage === "overview" ? (
            <OverviewPage
              isMac={isMac}
              telemetry={telemetry}
              cpuHistory={cpuHistory}
              status={status}
              bridgeMode={bridgeMode}
              latencyMs={latencyMs}
              theme={config.theme}
              glassCoreEnabled={config.effects.glass_core}
              dynamicIslandEnabled={config.effects.dynamic_island}
              voiceAnnouncer={config.effects.voice_announcer}
              reducedMotion={config.effects.reduced_motion}
              activityState={displayActivity}
              impulseTick={impulseTick}
              scanTick={scanTick}
              dialogFocusSignal={dialogFocusSignal}
              ai={ai}
              auditReport={
                ops.auditReport && "health_score" in ops.auditReport
                  ? ops.auditReport
                  : null
              }
              tunerState={ops.tunerState}
              gameState={game.gameState}
              weather={ambientWeather.weather}
              onEnableGlassCore={() =>
                void handleUpdateConfig({
                  ...config,
                  effects: { ...config.effects, glass_core: true },
                })
              }
              onQuickAudit={quickAudit}
              onQuickDeepScan={quickDeepScan}
              onQuickPurge={quickPurge}
              onQuickScene={quickScene}
              onQuickToggleGuard={quickToggleGuard}
              onNavigate={navigate}
              onOpenLedger={openLedger}
              notify={showToast}
            />
          ) : activePage === "ai" ? (
            <div
              className={`jv-ai-viewport ${
                config.effects.dynamic_island ? "" : "no-island"
              }`}
            >
              <AiConsolePage
                ops={ai}
                bridgeMode={bridgeMode}
                activityState={activityState}
                voiceAnnouncer={config.effects.voice_announcer}
                reducedMotion={config.effects.reduced_motion}
                drawerOpen={aiDrawerOpen}
                onDrawerOpenChange={setAiDrawerOpen}
                onToggleVoiceAnnouncer={toggleVoiceAnnouncer}
                onOpenLedger={openLedger}
                notify={showToast}
              />
            </div>
          ) : (
            <div
              className={`jv-workspace-scroll ${
                config.effects.dynamic_island ? "" : "no-island"
              }`}
            >
              {activePage === "cleaner" ? (
                <CleanerPage
                  isMac={isMac}
                  bridgeMode={bridgeMode}
                  deleteMode={deleteMode}
                  scanning={scanning}
                  executing={executing}
                  scanResult={scanResult}
                  selectedIds={selectedIds}
                  executeResult={executeResult}
                  largeScanning={largeScanning}
                  largeResult={largeResult}
                  isElevated={isMac ? undefined : status.is_elevated}
                  onRelaunchElevated={isMac ? undefined : () => void handleRelaunchElevated()}
                  onChangeMode={(m) => {
                    soundEngine.playClick();
                    setDeleteMode(m);
                  }}
                  onRunScan={() => void runCleanerScan()}
                  onToggleCategory={(id) => {
                    soundEngine.playClick();
                    setSelectedIds((prev) =>
                      prev.includes(id)
                        ? prev.filter((item) => item !== id)
                        : [...prev, id]
                    );
                  }}
                  onSelectGroup={(ids, checked) => {
                    soundEngine.playClick();
                    setSelectedIds((prev) => {
                      const next = new Set(prev);
                      ids.forEach((id) => {
                        if (checked) next.add(id);
                        else next.delete(id);
                      });
                      return Array.from(next);
                    });
                  }}
                  onExecuteClean={(req) => void runExecuteClean(req)}
                  onScanLargeFiles={(root, mb, lim) =>
                    void runLargeFileScan(root, mb, lim)
                  }
                  onNotify={showToast}
                />
              ) : activePage === "audit" ? (
                <AuditPage
                  isMac={isMac}
                  report={ops.auditReport}
                  running={ops.auditRunning}
                  fixingActionId={ops.fixingActionId}
                  fixResults={ops.fixResults}
                  bridgeMode={bridgeMode}
                  isElevated={isMac ? undefined : status.is_elevated}
                  onRelaunchElevated={isMac ? undefined : () => void handleRelaunchElevated()}
                  onNavigate={navigate}
                  onAskAi={handleAskAi}
                  notify={showToast}
                  onRunAudit={() => void ops.runAudit()}
                  onApplyFix={(f) => void ops.applyAuditFix(f)}
                  onOpenLedger={openLedger}
                />
              ) : activePage === "tuner" ? (
                <TunerPage
                  isElevated={Boolean(status?.is_elevated)}
                  snapshot={ops.tunerState}
                  loading={ops.tunerLoading}
                  busyKey={ops.tunerBusyKey}
                  lastPurge={ops.lastPurge}
                  lastAction={ops.lastTunerAction}
                  onRefresh={() => void ops.refreshTuner()}
                  onApplyScene={(p) => void ops.applyScenePreset(p)}
                  onSetPowerPlan={(g) => void ops.setPowerPlan(g)}
                  onPurgeMemory={(s) => void ops.purgeMemory(s)}
                  onToggleStartup={(id, en) => void ops.setStartupItemEnabled(id, en)}
                  onToggleSuppress={(pid, sup) => void ops.setProcessSuppressed(pid, sup)}
                  onOpenLedger={openLedger}
                />
              ) : activePage === "game" ? (
                <GamePage
                  ops={game}
                  bridgeMode={bridgeMode}
                  isElevated={isMac ? undefined : status.is_elevated}
                  onRelaunchElevated={isMac ? undefined : () => void handleRelaunchElevated()}
                  onOpenLedger={openLedger}
                  onNavigate={navigate}
                />
              ) : activePage === "ledger" ? (
                <LedgerPage
                  snapshot={ops.ledger}
                  loading={ops.ledgerLoading}
                  busyKey={ops.ledgerBusyKey}
                  lastRollback={ops.lastRollback}
                  focusEntryId={ledgerFocusId}
                  onRefresh={() => void ops.refreshLedger()}
                  onRollbackEntry={(id) => void ops.rollbackLedgerEntry(id)}
                  onRollbackCheckpoint={(id) => void ops.rollbackCheckpoint(id)}
                />
              ) : (
                <SettingsPage
                  isMac={isMac}
                  config={config}
                  status={status}
                  bridgeMode={bridgeMode}
                  savingConfig={savingConfig}
                  autostartBusy={autostartBusy}
                  relaunchBusy={relaunchBusy}
                  weatherEnabled={ambientWeather.enabled}
                  weatherCity={ambientWeather.city}
                  onUpdateWeather={ambientWeather.updateWeather}
                  onRelaunchElevated={isMac ? undefined : () => void handleRelaunchElevated()}
                  onUpdateConfig={(next) => void handleUpdateConfig(next)}
                  onInstallAutostart={() => void handleAutostart(true)}
                  onUninstallAutostart={() => void handleAutostart(false)}
                  onReplayBriefing={replayBriefing}
                  onOpenAiConfig={openAiConfig}
                />
              )}
            </div>
          )}
        </div>
      </main>

      {/* Global High-Ceremony Overlays */}
      <CommandPalette
        open={paletteOpen}
        commands={paletteCommands}
        onClose={() => setPaletteOpen(false)}
      />

      <RadialMenu
        open={radialOpen}
        actions={radialActions}
        onClose={() => setRadialOpen(false)}
      />

      <BootBriefing
        isMac={isMac}
        visible={bootVisible}
        bridgeMode={bridgeMode}
        glassCoreEnabled={config.effects.glass_core}
        uiSounds={config.effects.ui_sounds}
        voiceAnnouncer={config.effects.voice_announcer}
        onFinish={finishBoot}
      />

      {toast && (
        <div className="jv-toast" role="status" aria-live="polite">
          <span className="jv-chip-dot" />
          <span>{toast}</span>
        </div>
      )}
    </div>
  );
};
