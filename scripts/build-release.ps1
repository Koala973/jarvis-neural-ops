param(
    [switch]$SkipFrontend,
    [string]$Version = "v0.1.0"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoScript = Join-Path $PSScriptRoot "cargo.ps1"
$packageScript = Join-Path $PSScriptRoot "package-release.ps1"

if (-not $SkipFrontend) {
    Write-Host "[1/3] Building frontend production bundle..." -ForegroundColor Cyan
    Push-Location (Join-Path $repoRoot "frontend")
    try {
        if (-not (Test-Path "node_modules")) {
            npm ci
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        npm run build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

Write-Host "[2/3] Building Rust release binaries (Jarvis, jarvis-daemon, jarvis-ui, jarvis-gateway)..." -ForegroundColor Cyan
Push-Location $repoRoot
try {
    & $cargoScript build --release --workspace
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}

Write-Host "[3/3] Packaging Jarvis.exe portable release ($Version)..." -ForegroundColor Cyan
& $packageScript -Version $Version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
