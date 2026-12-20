<p align="center"><img src="img/logo.png" width="112" alt="Jarvis"></p>
<h1 align="center">JARVIS // NEURAL OPS</h1>
<p align="center"><a href="README.md">English</a> · <a href="README_ZH.md">简体中文</a></p>
<p align="center">
  <a href="https://github.com/Koala973/jarvis-neural-ops/releases/tag/v0.1.0"><img src="https://img.shields.io/badge/release-v0.1.0-3978bc" alt="Release v0.1.0"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-red.svg" alt="MITNC-1.0 License"></a>
  <a href="https://github.com/Koala973/jarvis-neural-ops/actions/workflows/ci.yml"><img src="https://github.com/Koala973/jarvis-neural-ops/actions/workflows/ci.yml/badge.svg?branch=main&amp;label=Windows%20%26%20macOS" alt="CI Windows &amp; macOS"></a>
</p>

**Find out what changed on your PC, review the proposed fix, and decide what runs.** Jarvis brings live hardware readings, Windows diagnostics, and an approval queue into one desktop cockpit. Start with local checks. Connect an AI provider only when you want model-assisted analysis.

![Obsidian cockpit with RTX 4060 Ti temperature, power and VRAM readings around a WebGL2 particle core](img/cockpit-obsidian.png)

## Before & after

| Task | Before | With Jarvis |
| --- | --- | --- |
| Investigate a stutter | Switch between GPU tools, Task Manager and power settings | Compare temperature, power, memory and CPU load in one view |
| Reclaim disk space | Manually inspect cache directories | Review matches by rule and risk before deleting |
| Diagnose a crash | Correlate event logs and dump files by hand | Inspect bug checks, events and available minidump evidence together |
| Change a setting | Follow generic instructions for another PC | Probe the current state, inspect the proposed target and approve the action |
| Restore a configuration | Remember which values changed | Review ledger entries and restore supported changes by checkpoint |

![Paper theme with the same telemetry on a light background](img/cockpit-paper.png)

## Quick install

Choose the matching asset from [GitHub Releases](https://github.com/Koala973/jarvis-neural-ops/releases) and verify it against `SHA256SUMS.txt` before opening. The screenshots and Windows-specific features below describe the Windows build.

### Windows x64 · portable ZIP

1. Extract **Jarvis-NeuralOps-v0.1.0-win64.zip** to a writable folder.
2. Keep `Jarvis.exe` beside `app/` and launch it. Microsoft Edge provides the app window.
3. Start with a read-only scan. Review the affected paths or settings before granting elevated access or approving a change.

### macOS 13+ · Apple silicon DMG

When **Jarvis-NeuralOps-v0.1.0-macos-arm64.dmg** is listed, open it and drag **Jarvis.app** into **Applications**. The package uses an ad-hoc signature and has no Apple notarization. Gatekeeper may block it. Windows Settings automation, registry edits and game scheduling depend on Windows APIs.

### Build from source

Install Git, Node.js 22 and stable Rust. Use MSVC with the Windows SDK on Windows, or Xcode Command Line Tools on macOS.

```sh
git clone https://github.com/Koala973/jarvis-neural-ops.git
cd jarvis-neural-ops
npm ci --prefix frontend
npm run build --prefix frontend
```

**Windows** · In PowerShell 7, build and package the portable folder.

```powershell
$env:CARGO_TARGET_DIR = "target"
cargo build --release --workspace --locked
pwsh -File scripts/package-release.ps1 -Version v0.1.0 -SkipStopRunning
```

**macOS** · Run `bash scripts/build-macos-dmg.sh v0.1.0` from the repository root to build the frontend and native workspace, sign the bundle and create the DMG. Packaging requires native implementations of all four binaries. See [build requirements](CONTRIBUTING.md) for platform checks. Both scripts write to `release/`.

## Core modules

| Module | What you can do |
| --- | --- |
| Cockpit | Monitor hardware in Obsidian or Paper themes. Toggle the WebGL2 particle core and motion effects. |
| Cleaner & audit | Review cleanup rules, inspect health checks and investigate startup issues. |
| Crash analysis | Correlate Windows events, stop codes and minidumps. |
| Tuner & game sessions | Adjust power and process policies, apply session-scoped scheduling and restore prior settings on exit. |
| Ledger | Inspect transactions and recover supported changes after an interruption. |
| AI & voice | Ask about local readings, connect a compatible provider or Ollama, and configure speech recognition and playback. |
| Computer Use | Review five Windows workflows covering GPU scheduling, refresh rate, power, Game Mode and capture, and desktop windows. |
| Gateway | Keep upstream credentials on a separate host and issue revocable, metered client tokens. See [deployment notes](gateway/README.md). |

![AI console with five Computer Use presets and an approval workflow](img/ai-computer-use-dark.png)

## Verification & safety

Run the command for your download and compare the full digest with the matching filename in the release manifest.

```powershell
Get-FileHash .\Jarvis-NeuralOps-v0.1.0-win64.zip -Algorithm SHA256
```

```sh
shasum -a 256 Jarvis-NeuralOps-v0.1.0-macos-arm64.dmg
```

A matching hash checks file integrity. Obtain the manifest from a trusted release. AI history and the transaction ledger are authenticated locally. Cloud requests can transmit diagnostic data. Keep boot URLs, session cookies and credentials private. File deletion can be permanent, even when other settings have a rollback entry.

[Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)
