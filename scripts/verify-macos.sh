#!/usr/bin/env bash
set -euo pipefail

APP="${1:-release/Jarvis.app}"
if [[ ! -d "$APP" ]]; then
  echo "ERROR: macOS bundle not found at $APP" >&2
  exit 1
fi

MACOS_DIR="$APP/Contents/MacOS"
RES_DIR="$APP/Contents/Resources"
PLIST="$APP/Contents/Info.plist"

echo "==> [1/6] Verifying Jarvis.app bundle structure, plist, signature & frameworks"
plutil -lint "$PLIST"
[[ "$(plutil -extract NSPrincipalClass raw "$PLIST")" == "NSApplication" ]]
[[ "$(plutil -extract NSAppTransportSecurity.NSAllowsLocalNetworking raw "$PLIST")" == "true" ]]
codesign --verify --deep --strict "$APP"

for bin in Jarvis jarvis-daemon jarvis-ui jarvis-gateway; do
  [[ -x "$MACOS_DIR/$bin" ]] || { echo "Missing executable: $MACOS_DIR/$bin" >&2; exit 1; }
done
[[ -f "$RES_DIR/frontend/dist/index.html" ]] || { echo "Missing bundled frontend/dist/index.html" >&2; exit 1; }
[[ -f "$RES_DIR/frontend/dist/glass-core.html" ]] || { echo "Missing bundled glass-core.html" >&2; exit 1; }

OTOOL_OUT="$(otool -L "$MACOS_DIR/Jarvis")"
grep -q "Cocoa.framework" <<<"$OTOOL_OUT" || { echo "Jarvis binary missing Cocoa.framework linkage" >&2; exit 1; }
grep -q "WebKit.framework" <<<"$OTOOL_OUT" || { echo "Jarvis binary missing WebKit.framework linkage" >&2; exit 1; }

WORK="$(mktemp -d /tmp/jarvis-macos-verify.XXXXXX)"
HOME_TMP_NAME=".jarvis-verify-tmp-$$"
HOME_TMP="$HOME/$HOME_TMP_NAME"
mkdir -p "$HOME_TMP"
dd if=/dev/zero of="$HOME_TMP/sample.bin" bs=1048576 count=2 2>/dev/null
DAEMON_PID=""
UI_PID=""
cleanup() {
  if [[ -n "$UI_PID" ]] && kill -0 "$UI_PID" 2>/dev/null; then
    kill "$UI_PID" 2>/dev/null || true
    wait "$UI_PID" 2>/dev/null || true
  fi
  if [[ -n "$DAEMON_PID" ]] && kill -0 "$DAEMON_PID" 2>/dev/null; then
    kill "$DAEMON_PID" 2>/dev/null || true
    wait "$DAEMON_PID" 2>/dev/null || true
  fi
  rm -rf "$WORK" "$HOME_TMP"
}
trap cleanup EXIT

echo "==> [2/6] Running bundled jarvis-daemon --headless-test"
JARVIS_DATA_DIR="$WORK/headless-data" "$MACOS_DIR/jarvis-daemon" --headless-test

echo "==> [3/6] Running bundled Jarvis --self-check (supervised daemon + bridge + Cocoa/WebKit check)"
SELF_OUT="$(JARVIS_DATA_DIR="$WORK/selfcheck-data" "$MACOS_DIR/Jarvis" --self-check)"
echo "$SELF_OUT"
python3 - "$SELF_OUT" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
assert data["ok"] is True, data
assert data["cocoa_webkit_linked"] is True, data
assert data["health"]["daemon_reachable"] is True, data
assert data["health"]["platform"] == "macos", data
PY

echo "==> [4/6] Launching bundled jarvis-daemon + jarvis-ui and stress-testing /api/health + real RPCs"
LIVE_DATA="$WORK/live-data"
mkdir -p "$LIVE_DATA"
JARVIS_DATA_DIR="$LIVE_DATA" "$MACOS_DIR/jarvis-daemon" --no-tray --no-auto-ui >"$WORK/daemon.out" 2>"$WORK/daemon.err" &
DAEMON_PID=$!

for _ in $(seq 1 150); do
  if [[ -f "$LIVE_DATA/ipc.token" ]] && [[ -s "$LIVE_DATA/ipc.token" ]]; then
    break
  fi
  if ! kill -0 "$DAEMON_PID" 2>/dev/null; then
    echo "jarvis-daemon exited early:" >&2
    cat "$WORK/daemon.err" >&2 || true
    exit 1
  fi
  sleep 0.05
done
[[ -s "$LIVE_DATA/ipc.token" ]] || { echo "Timed out waiting for ipc.token" >&2; exit 1; }

JARVIS_DATA_DIR="$LIVE_DATA" "$MACOS_DIR/jarvis-ui" --bridge-only --port 0 >"$WORK/ui.out" 2>"$WORK/ui.err" &
UI_PID=$!

BOOT_URL=""
for _ in $(seq 1 150); do
  if grep -q "^JARVIS_UI_BOOT_URL=" "$WORK/ui.out" 2>/dev/null; then
    BOOT_URL="$(grep "^JARVIS_UI_BOOT_URL=" "$WORK/ui.out" | head -n1 | cut -d= -f2-)"
    break
  fi
  if ! kill -0 "$UI_PID" 2>/dev/null; then
    echo "jarvis-ui exited early:" >&2
    cat "$WORK/ui.err" >&2 || true
    exit 1
  fi
  sleep 0.05
done
[[ -n "$BOOT_URL" ]] || { echo "Timed out waiting for JARVIS_UI_BOOT_URL" >&2; exit 1; }

python3 - "$BOOT_URL" "~/$HOME_TMP_NAME" <<'PY'
import http.cookiejar, json, re, sys, urllib.parse, urllib.request

boot_url = sys.argv[1]
tilde_dir = sys.argv[2]
parsed = urllib.parse.urlparse(boot_url)
origin = f"{parsed.scheme}://{parsed.netloc}"

cj = http.cookiejar.CookieJar()
opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(cj))

# 1. Fire 25 rapid /api/health probes to verify connect-and-drop probes never kill jarvis-daemon.
for i in range(25):
    with opener.open(f"{origin}/api/health", timeout=5) as resp:
        assert resp.status == 200, f"health #{i} status {resp.status}"
        health = json.loads(resp.read().decode("utf-8"))
        assert health["ok"] is True, health
        assert health["daemon_reachable"] is True, f"daemon went offline on probe #{i}: {health}"
        assert health["platform"] == "macos", health

# 2. Redeem boot URL and extract injected session token + HttpOnly cookie.
with opener.open(boot_url, timeout=5) as resp:
    assert resp.status == 200
    html = resp.read().decode("utf-8")
m = re.search(r'<meta\s+name="jarvis-session-token"\s+content="([^"]+)"', html)
assert m, "missing injected jarvis-session-token meta"
token = m.group(1)

# Verify static glass-core.html is served from the bundle.
with opener.open(f"{origin}/glass-core.html", timeout=5) as resp:
    assert resp.status == 200
    assert b"WebGL" in resp.read()

def rpc(payload):
    req = urllib.request.Request(
        f"{origin}/api/rpc",
        data=json.dumps(payload).encode("utf-8"),
        method="POST",
        headers={
            "Content-Type": "application/json",
            "Origin": origin,
            "Sec-Fetch-Site": "same-origin",
            "X-Jarvis-Token": token,
        },
    )
    with opener.open(req, timeout=30) as resp:
        assert resp.status == 200, f"rpc {payload['type']} status {resp.status}"
        return json.loads(resp.read().decode("utf-8"))

pong = rpc({"type": "ping"})
assert pong["type"] == "pong" and pong["payload"]["timestamp_ms"] > 0, pong

status = rpc({"type": "get_status"})
assert status["type"] == "status", status
assert status["payload"]["platform"] == "macos", status
assert status["payload"]["pid"] > 0, status
assert status["payload"]["pipe_name"].endswith(".sock"), f"expected unix socket path, got {status['payload']['pipe_name']}"

cfg = rpc({"type": "get_config"})
assert cfg["type"] == "config", cfg

tel = rpc({"type": "get_telemetry"})
assert tel["type"] == "telemetry", tel
tp = tel["payload"]
assert tp["cpu_brand"], tp
assert tp["memory_total_bytes"] > 0, tp
assert tp["process_count"] > 0, tp
assert tp["gpu_name"], tp
mounts = [d["mount_point"] for d in tp["disks"]]
assert "/" in mounts, mounts
assert not any(m.startswith("/System/Volumes/") for m in mounts), f"unfiltered APFS system volumes: {mounts}"

audit = rpc({"type": "run_audit"})
assert audit["type"] == "audit_report" and len(audit["payload"]["findings"]) == 6, audit

tuner = rpc({"type": "get_tuner_state"})
assert tuner["type"] == "tuner_state" and len(tuner["payload"]["power_plans"]) >= 1, tuner

game = rpc({"type": "get_game_state"})
assert game["type"] == "game_state" and game["payload"]["topology"]["logical_count"] > 0, game

slim = rpc({"type": "get_disk_slim_summary"})
assert slim["type"] == "disk_slim" and slim["payload"]["total_bytes"] > 0, slim

apps = rpc({"type": "list_installed_apps"})
assert apps["type"] == "installed_apps", apps

large = rpc({"type": "scan_large_files", "payload": {"root_path": tilde_dir, "min_size_mb": 1, "limit": 10}})
assert large["type"] == "large_files" and len(large["payload"]["entries"]) == 1, large

crashes = rpc({"type": "analyze_crashes", "payload": {"lookback_days": 7, "custom_dump_path": None}})
assert crashes["type"] == "crash_report", crashes

bye = rpc({"type": "shutdown_daemon"})
assert bye["type"] == "ack", bye
print(
    f"macOS E2E PASSED: cpu={tp['cpu_brand']!r}, gpu={tp['gpu_name']!r}, "
    f"mem={tp['memory_total_bytes'] // (1024**3)}GB, procs={tp['process_count']}, disks={mounts}"
)
PY

echo "==> [5/6] Verifying jarvis-daemon exited cleanly after shutdown_daemon"
for _ in $(seq 1 80); do
  if ! kill -0 "$DAEMON_PID" 2>/dev/null; then
    break
  fi
  sleep 0.05
done
if kill -0 "$DAEMON_PID" 2>/dev/null; then
  echo "ERROR: jarvis-daemon did not exit after ShutdownDaemon" >&2
  exit 1
fi
wait "$DAEMON_PID" || true
DAEMON_PID=""

echo "==> [6/6] Launching full native Jarvis.app binary and verifying clean SIGTERM teardown"
GUI_DATA="$WORK/gui-data"
mkdir -p "$GUI_DATA"
JARVIS_DATA_DIR="$GUI_DATA" "$MACOS_DIR/Jarvis" >"$WORK/gui.out" 2>"$WORK/gui.err" &
GUI_PID=$!

for _ in $(seq 1 150); do
  if [[ -s "$GUI_DATA/ipc.token" ]] && [[ -S "$GUI_DATA/jarvis-daemon-v1.sock" ]]; then
    break
  fi
  if ! kill -0 "$GUI_PID" 2>/dev/null; then
    echo "Native Jarvis process exited prematurely:" >&2
    cat "$WORK/gui.err" >&2 || true
    exit 1
  fi
  sleep 0.05
done
[[ -s "$GUI_DATA/ipc.token" ]] || { echo "Native Jarvis did not bring jarvis-daemon online" >&2; exit 1; }
sleep 1.5
if ! kill -0 "$GUI_PID" 2>/dev/null; then
  echo "Native Jarvis crashed after launch:" >&2
  cat "$WORK/gui.err" >&2 || true
  exit 1
fi
kill -TERM "$GUI_PID"
for _ in $(seq 1 120); do
  if ! kill -0 "$GUI_PID" 2>/dev/null; then
    break
  fi
  sleep 0.05
done
if kill -0 "$GUI_PID" 2>/dev/null; then
  echo "ERROR: Native Jarvis did not terminate cleanly on SIGTERM" >&2
  kill -9 "$GUI_PID" 2>/dev/null || true
  exit 1
fi
wait "$GUI_PID" || true
if [[ -S "$GUI_DATA/jarvis-daemon-v1.sock" ]]; then
  echo "ERROR: Stale daemon socket remained after native Jarvis exited" >&2
  exit 1
fi

echo "ALL MACOS VERIFICATION CHECKS PASSED!"
