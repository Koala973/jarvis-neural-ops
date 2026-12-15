# Wrapper that ensures the bundled Rust GNU toolchain bin + llvm-dlltool are on PATH
# and redirects CARGO_TARGET_DIR to a pure-ASCII local temp directory when unset.
# Uses raw $args instead of a param() block so PowerShell never hijacks `-p` or `--`.
$toolchainBin = Join-Path $env:USERPROFILE ".rustup\toolchains\stable-x86_64-pc-windows-gnu\bin"
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$dlltoolDir = Join-Path $env:LOCALAPPDATA "Temp\jarvis-cargo-tools"
$dlltoolExe = Join-Path $dlltoolDir "llvm-dlltool.exe"

if (-not (Test-Path $dlltoolExe)) {
    $llvmAr = Join-Path $env:USERPROFILE ".rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\llvm-ar.exe"
    if (Test-Path $llvmAr) {
        New-Item -ItemType Directory -Force -Path $dlltoolDir | Out-Null
        Copy-Item $llvmAr $dlltoolExe -Force
    }
}

if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = (Join-Path $env:LOCALAPPDATA "Temp\jarvis-cargo-target").Replace('\', '/')
}
if ((Test-Path $dlltoolExe) -and (-not $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS)) {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-C dlltool=$($dlltoolExe.Replace('\', '/'))"
}

$env:Path = "$toolchainBin;$cargoBin;$env:Path"
& (Join-Path $cargoBin "cargo.exe") @args
exit $LASTEXITCODE
