import {
  AiConfig,
  CleanDeleteMode,
  DaemonRequest,
  DaemonResponse,
  GameGuardMode,
  GameProfile,
  ScenePresetId,
} from "../types/protocol";

export type BridgeMode = "online" | "bridge_only" | "demo";

export interface BridgeHealth {
  ok: boolean;
  ui_version: string;
  protocol_version: string;
  daemon_pipe: string;
  daemon_reachable: boolean;
  platform?: string;
}

export interface RpcCallResult {
  response: DaemonResponse;
  latencyMs: number;
}

export class IpcError extends Error {
  public readonly status: number;
  public readonly code: string;

  constructor(message: string, status = 0, code = "network_error") {
    super(message);
    this.name = "IpcError";
    this.status = status;
    this.code = code;
  }
}

if (typeof window !== "undefined") {
  const url = new URL(window.location.href);
  if (url.searchParams.has("boot")) {
    url.searchParams.delete("boot");
    window.history.replaceState(window.history.state, "", url.href);
  }
}

let cachedToken: string | null = null;

function readMetaOrQueryToken(): string | null {
  if (typeof document !== "undefined") {
    const meta = document.querySelector<HTMLMetaElement>(
      'meta[name="jarvis-session-token"]'
    );
    if (meta?.content && meta.content.trim().length > 0) {
      return meta.content.trim();
    }
  }
  if (typeof window !== "undefined") {
    const params = new URLSearchParams(window.location.search);
    const queryTok = params.get("token");
    if (queryTok && queryTok.trim().length > 0) {
      params.delete("token");
      const cleanQuery = params.toString();
      const nextUrl =
        window.location.pathname +
        (cleanQuery ? `?${cleanQuery}` : "") +
        window.location.hash;
      window.history.replaceState({}, "", nextUrl);
      return queryTok.trim();
    }
  }
  return null;
}

export async function ensureSessionToken(forceRefresh = false): Promise<string | null> {
  if (!forceRefresh && cachedToken) return cachedToken;

  if (!forceRefresh) {
    const initial = readMetaOrQueryToken();
    if (initial) {
      cachedToken = initial;
      return cachedToken;
    }
  }

  try {
    const res = await fetch("/api/session", {
      credentials: "same-origin",
      method: "GET",
      headers: { Accept: "application/json" },
      cache: "no-store",
    });
    if (!res.ok) return null;
    const data = (await res.json()) as { token?: string };
    if (typeof data.token === "string" && data.token.length > 0) {
      cachedToken = data.token;
      return cachedToken;
    }
    return null;
  } catch {
    return null;
  }
}

export async function probeBridgeHealth(): Promise<{
  mode: BridgeMode;
  health: BridgeHealth | null;
}> {
  try {
    const res = await fetch("/api/health", {
      method: "GET",
      headers: { Accept: "application/json" },
      cache: "no-store",
    });
    if (!res.ok) {
      return { mode: "demo", health: null };
    }
    const ct = res.headers.get("content-type") ?? "";
    if (!ct.includes("application/json")) {
      // Pure Vite dev server serves index.html on unknown routes
      return { mode: "demo", health: null };
    }
    const health = (await res.json()) as BridgeHealth;
    if (!health || typeof health.ok !== "boolean") {
      return { mode: "demo", health: null };
    }
    return {
      mode: health.daemon_reachable ? "online" : "bridge_only",
      health,
    };
  } catch {
    return { mode: "demo", health: null };
  }
}

export async function callDaemonRpc(
  request: DaemonRequest,
  retryAuth = true
): Promise<RpcCallResult> {
  const token = await ensureSessionToken(false);
  if (!token) {
    throw new IpcError("本地桥接层未就绪", 0, "bridge_offline");
  }

  const started = performance.now();
  let res: Response;
  try {
    res = await fetch("/api/rpc", {
      credentials: "same-origin",
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "X-Jarvis-Token": token,
      },
      body: JSON.stringify(request),
      cache: "no-store",
    });
  } catch (err) {
    throw new IpcError(
      err instanceof Error ? err.message : "无法连接本地桥接层",
      0,
      "network_error"
    );
  }

  const latencyMs = Math.max(1, Math.round(performance.now() - started));

  if (res.status === 401 && retryAuth) {
    cachedToken = null;
    const refreshed = await ensureSessionToken(true);
    if (refreshed) {
      return callDaemonRpc(request, false);
    }
  }

  if (!res.ok) {
    let msg = `RPC 请求失败 (HTTP ${res.status})`;
    let code = res.status === 503 ? "daemon_offline" : "rpc_error";
    try {
      const errBody = (await res.json()) as { error?: string; code?: string };
      if (errBody.error) msg = errBody.error;
      if (errBody.code) code = errBody.code;
    } catch {
      // Ignore parse errors on non-JSON failure payloads
    }
    throw new IpcError(msg, res.status, code);
  }

  const response = (await res.json()) as DaemonResponse;
  return { response, latencyMs };
}

// ── Phase 2 typed RPC helpers (audit / tuner / ledger) ─────────────────────

type ResponseKind = DaemonResponse["type"];
type PayloadOf<K extends ResponseKind> = Extract<DaemonResponse, { type: K }>["payload"];

export interface TypedRpcResult<T> {
  payload: T;
  latencyMs: number;
}

async function rpcExpect<K extends ResponseKind>(
  request: DaemonRequest,
  expected: K
): Promise<TypedRpcResult<PayloadOf<K>>> {
  const { response, latencyMs } = await callDaemonRpc(request);
  if (response.type !== expected) {
    throw new IpcError(
      `守护进程返回了意外响应（期望 ${expected}，实际 ${response.type}）`,
      0,
      "unexpected_response"
    );
  }
  const matched = response as Extract<DaemonResponse, { type: K }>;
  return { payload: matched.payload as PayloadOf<K>, latencyMs };
}

export const runAudit = () => rpcExpect({ type: "run_audit" }, "audit_report");

export const applyAuditFix = (actionId: string) =>
  rpcExpect(
    { type: "apply_audit_fix", payload: { action_id: actionId } },
    "audit_fix"
  );

export const getTunerState = () =>
  rpcExpect({ type: "get_tuner_state" }, "tuner_state");

export const setPowerPlan = (guid: string) =>
  rpcExpect({ type: "set_power_plan", payload: { guid } }, "tuner_action");

export const purgeMemory = (includeStandby: boolean) =>
  rpcExpect(
    { type: "purge_memory", payload: { include_standby: includeStandby } },
    "memory_purge"
  );

export const setStartupItemEnabled = (id: string, enabled: boolean) =>
  rpcExpect(
    { type: "set_startup_item_enabled", payload: { id, enabled } },
    "tuner_action"
  );

export const setProcessSuppressed = (pid: number, suppressed: boolean) =>
  rpcExpect(
    { type: "set_process_suppressed", payload: { pid, suppressed } },
    "tuner_action"
  );

export const applyScenePreset = (preset: ScenePresetId) =>
  rpcExpect({ type: "apply_scene_preset", payload: { preset } }, "tuner_action");

export const getLedger = () => rpcExpect({ type: "get_ledger" }, "ledger");

export const rollbackLedgerEntry = (entryId: string) =>
  rpcExpect(
    { type: "rollback_ledger_entry", payload: { entry_id: entryId } },
    "rollback"
  );

export const rollbackCheckpoint = (checkpointId: string) =>
  rpcExpect(
    { type: "rollback_checkpoint", payload: { checkpoint_id: checkpointId } },
    "rollback"
  );

// ── Phase 3 typed RPC helpers (standalone AI cortex / dual-path voice) ─────

export const getAiConfig = () => rpcExpect({ type: "get_ai_config" }, "ai_config");

export const updateAiConfig = (config: AiConfig) =>
  rpcExpect({ type: "update_ai_config", payload: config }, "ai_config");

export const testAiConnection = () =>
  rpcExpect({ type: "test_ai_connection" }, "ai_test");

export const getAiHistory = () => rpcExpect({ type: "get_ai_history" }, "ai_history");

export const getAiProgress = () => rpcExpect({ type: "get_ai_progress" }, "ai_progress");

export const clearAiHistory = () => rpcExpect({ type: "clear_ai_history" }, "ack");

export const sendAiMessage = (prompt: string, includeSystemContext: boolean) =>
  rpcExpect(
    {
      type: "send_ai_message",
      payload: { prompt, include_system_context: includeSystemContext },
    },
    "ai_reply"
  );

export const resolveAiApproval = (approvalId: string, approve: boolean) =>
  rpcExpect(
    { type: "resolve_ai_approval", payload: { approval_id: approvalId, approve } },
    "ai_approval_resolved"
  );

export const voiceStartCapture = () =>
  rpcExpect({ type: "voice_start_capture" }, "voice_capture");

export const voiceStopAndTranscribe = () =>
  rpcExpect({ type: "voice_stop_and_transcribe" }, "voice_transcript");

export const voiceCancelCapture = () =>
  rpcExpect({ type: "voice_cancel_capture" }, "voice_capture");

export const voiceTranscribeAudio = (wavBase64: string) =>
  rpcExpect(
    { type: "voice_transcribe_audio", payload: { wav_base64: wavBase64 } },
    "voice_transcript"
  );

export const voiceSpeak = (text: string) =>
  rpcExpect({ type: "voice_speak", payload: { text } }, "voice_speech");

// ── Phase 4 typed RPC helpers (game resource scheduling) ───────────────────

export const getGameState = () => rpcExpect({ type: "get_game_state" }, "game_state");

export const setGameGuard = (enabled: boolean, mode: GameGuardMode, exitGraceSecs: number) =>
  rpcExpect(
    {
      type: "set_game_guard",
      payload: { enabled, mode, exit_grace_secs: exitGraceSecs },
    },
    "game_action"
  );

export const scanGameLibrary = () => rpcExpect({ type: "scan_game_library" }, "game_scan");

export const upsertGameProfile = (profile: GameProfile) =>
  rpcExpect({ type: "upsert_game_profile", payload: profile }, "game_action");

export const removeGameProfile = (id: string) =>
  rpcExpect({ type: "remove_game_profile", payload: { id } }, "game_action");

export const applyGameGpuPolicy = (gameId: string) =>
  rpcExpect({ type: "apply_game_gpu_policy", payload: { game_id: gameId } }, "game_action");

export const addGameWhitelist = (processName: string) =>
  rpcExpect(
    { type: "add_game_whitelist", payload: { process_name: processName } },
    "game_action"
  );

export const removeGameWhitelist = (processName: string) =>
  rpcExpect(
    { type: "remove_game_whitelist", payload: { process_name: processName } },
    "game_action"
  );

export const pollGameGuardNow = () =>
  rpcExpect({ type: "poll_game_guard_now" }, "game_action");

export const restoreGameSession = () =>
  rpcExpect({ type: "restore_game_session" }, "game_action");

// ── Wave 5 typed RPC helpers (BSOD forensics & UAC elevation helper) ───────

export const analyzeCrashes = (lookbackDays = 30, customDumpPath: string | null = null) =>
  rpcExpect(
    {
      type: "analyze_crashes",
      payload: { lookback_days: lookbackDays, custom_dump_path: customDumpPath },
    },
    "crash_report"
  );

export const relaunchElevated = () =>
  rpcExpect({ type: "relaunch_elevated" }, "ack");

// ── Wave 8 typed RPC helpers (deep disk slimming, registry hygiene, uninstaller) ──

export const getDiskSlimSummary = () =>
  rpcExpect({ type: "get_disk_slim_summary" }, "disk_slim");

export const scanRegistryHygiene = () =>
  rpcExpect({ type: "scan_registry_hygiene" }, "registry_hygiene");

export const cleanRegistryEntries = (entryIds: string[]) =>
  rpcExpect(
    { type: "clean_registry_entries", payload: { entry_ids: entryIds } },
    "registry_clean"
  );

export const listInstalledApps = () =>
  rpcExpect({ type: "list_installed_apps" }, "installed_apps");

export const launchAppUninstaller = (appId: string) =>
  rpcExpect({ type: "launch_app_uninstaller", payload: { app_id: appId } }, "ack");

export const scanAppLeftovers = (appId: string) =>
  rpcExpect({ type: "scan_app_leftovers", payload: { app_id: appId } }, "app_leftovers");

export const cleanAppLeftovers = (
  appName: string,
  filePaths: string[],
  registryKeys: string[],
  deleteMode: CleanDeleteMode
) =>
  rpcExpect(
    {
      type: "clean_app_leftovers",
      payload: {
        app_name: appName,
        file_paths: filePaths,
        registry_keys: registryKeys,
        delete_mode: deleteMode,
      },
    },
    "app_leftover_clean"
  );
