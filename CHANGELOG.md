# Changelog

## [v0.1.1](https://github.com/Koala973/jarvis-neural-ops/releases/tag/v0.1.1) · Native macOS experience & E2E verification

- Replaced the temporary macOS CLI launcher and Chrome `--user-data-dir` spawn with a native AppKit `NSApplication` + `WKWebView` + Menu Bar (`NSStatusItem`) desktop shell inside `Jarvis.app`, eliminating Dock icon bouncing and duplicate browser pop-ups.
- Hardened Unix domain socket `accept()` against transient/prematurely-closed `/api/health` probes so `jarvis-daemon` stays reliably online, and supervised daemon + bridge startup and `SIGTERM`/`⌘Q` teardown inside `Jarvis.app`.
- Deduplicated macOS APFS system volumes (`/System/Volumes/*`), added Apple Silicon thermal sensor & GPU fallback handling, reported real Unix socket paths, and adapted frontend shortcuts (`⌘`), labels, Trash copy, `~` large-file scans and permission banners for macOS.
- Added `scripts/verify-macos.sh` to CI and Release workflows so every macOS build is verified end-to-end on `macos-latest` before publishing.

## [v0.1.0](https://github.com/Koala973/jarvis-neural-ops/releases/tag/v0.1.0) · Initial release

### Desktop and diagnostics

- Introduced a Rust launcher, background daemon and user-facing cockpit built with React, TypeScript and WebGL2.
- Added Obsidian and Paper dual themes, adjustable effects and live CPU, memory and GPU readings where hardware supports them.
- Added rule-based cleanup previews, system health checks, Windows event analysis, bug check interpretation and minidump inspection.
- Added power, startup, memory and process controls. Game detection and scheduling support temporary resource policies with restoration at session end.

### Assisted operations

- Added local diagnostic tools, offline intent handling, model provider configuration, speech recognition and voice playback.
- Introduced approval cards for proposed writes and five Windows Computer Use presets for graphics scheduling, refresh rate, power, game settings and window management.
- Added an optional gateway with client token revocation, model restrictions, request limits and usage accounting.

### Recovery and security

- Added checkpoint rollback, interruption recovery and authenticated, atomic records for ledger state and AI history.
- Added user-bound Windows secret protection, local scope checks, secret redaction and cloud request limits.
- Isolated UI sessions with port-specific cookie names, single-use boot nonces and request checks. Desktop actions recheck their intended targets before execution.

### Distribution

- Added a Windows portable ZIP with an embedded launcher icon, a macOS bundle and DMG packaging script, and GitHub Actions for testing and publishing both packages with SHA-256 checksums.
- Added English and Simplified Chinese installation guides, [contribution instructions](CONTRIBUTING.md) and a [security policy](SECURITY.md).

### Limitations

Windows registry, scheduling and UI Automation features depend on native Windows APIs. The DMG requires a macOS-compatible workspace and uses ad-hoc signing. File deletion can be permanent.
