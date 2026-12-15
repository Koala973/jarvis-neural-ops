# Contributing to JARVIS // NEURAL OPS

For sensitive findings, follow [SECURITY.md](SECURITY.md). For other bugs, include the OS, architecture, version, steps to reproduce, expected behavior and actual result. Redact account names, boot URLs, tokens, logs and screenshots.

## Local build

Use Git, Node.js 22 with npm, and stable Rust with Clippy and rustfmt. On Windows x64 install Visual Studio Build Tools with the C++ workload and Windows SDK, select the MSVC Rust toolchain and use PowerShell 7. On macOS install Xcode Command Line Tools.

```sh
git clone https://github.com/Koala973/jarvis-neural-ops.git
cd jarvis-neural-ops
rustup component add clippy rustfmt
cd frontend
npm ci
npx tsc --noEmit
npm run build
cd ..
node --check gateway/cloudflare-worker.js
```

Set `$env:CARGO_TARGET_DIR = "target"` in PowerShell or `export CARGO_TARGET_DIR=target` in Bash before building. Use the same shell for packaging so the script picks up that build.

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --no-deps --locked
cargo build --release --workspace --locked
```

### Windows

Run `pwsh -File scripts/package-release.ps1 -Version v0.1.0 -SkipStopRunning`. Close any previous copy in the output folder first. Extract the ZIP under `release/` into an empty folder. Open `Jarvis.exe`, verify the icon, and check that telemetry and a read-only scan load with the source tree unavailable.

### macOS

Run `bash scripts/build-macos-dmg.sh v0.1.0 --skip-build` after the native build above. Omit `--skip-build` to rebuild both the frontend and Rust workspace. The default is the host architecture. For an Intel build on Apple silicon, install the `x86_64-apple-darwin` Rust target and run `bash scripts/build-macos-dmg.sh v0.1.0 x86_64`.

A release needs native builds of `Jarvis`, `jarvis-ui`, `jarvis-daemon` and `jarvis-gateway`. A checkout with unconditional Windows imports in these binaries or their dependencies cannot produce the DMG. Keep Windows-only code behind platform boundaries. The launcher must find helpers in `Contents/MacOS` and the UI must resolve `Contents/Resources/frontend/dist` independently of its working directory.

Verify the disk image, drag the app to Applications on a test Mac, and check startup, asset loading and shutdown. Report any Gatekeeper warning. Ad-hoc signing does not provide Apple notarization.

## Pull requests

1. Branch from `main` and keep the change focused. Explain who is affected, how to reproduce the issue and how you verified the fix.
2. Follow rustfmt and the existing TypeScript style. Keep shared message types synchronized across Rust and the frontend. Isolate native calls and document safety assumptions.
3. Add regression tests for changed behavior. Cover denial, stale approvals and recovery when modifying actions. Use temporary data and mocked system services for destructive scenarios.
4. Run the checks above and `git diff --check`. Include platform results and note untested paths. Attach redacted screenshots for UI changes.
5. Update both READMEs and the changelog for user-visible changes. Exclude generated packages, local configuration, credentials and private diagnostic data.

## Release maintainers

Align the workspace, frontend and bundle versions before tagging. The [release workflow](.github/workflows/release.yml) packages a pushed `vMAJOR.MINOR.PATCH` tag. A manual rerun takes an existing tag and rebuilds its source. Both builds must succeed before publication. Rerunning replaces matching assets, checksums and generated release notes. Verify both downloads against `SHA256SUMS.txt` and test them on clean machines.
