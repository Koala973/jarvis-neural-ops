param(
    [switch]$Elevated,
    [switch]$Autostart,
    [switch]$InstallTask,
    [switch]$UninstallTask
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$distDaemon = Join-Path $repoRoot "dist\jarvis-daemon.exe"

if (-not (Test-Path $distDaemon)) {
    Write-Host "dist/jarvis-daemon.exe not found, building release package first..." -ForegroundColor Yellow
    powershell -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "build-release.ps1")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$argsList = @()
if ($InstallTask) { $argsList += "--install-task" }
elseif ($UninstallTask) { $argsList += "--uninstall-task" }
elseif ($Autostart) { $argsList += "--autostart" }

if ($Elevated) {
    if ($argsList.Count -gt 0) {
        Start-Process -FilePath $distDaemon -WorkingDirectory (Split-Path -Parent $distDaemon) -ArgumentList $argsList -Verb RunAs -WindowStyle Hidden
    } else {
        Start-Process -FilePath $distDaemon -WorkingDirectory (Split-Path -Parent $distDaemon) -Verb RunAs -WindowStyle Hidden
    }
} else {
    if ($argsList.Count -gt 0) {
        Start-Process -FilePath $distDaemon -WorkingDirectory (Split-Path -Parent $distDaemon) -ArgumentList $argsList -WindowStyle Hidden
    } else {
        Start-Process -FilePath $distDaemon -WorkingDirectory (Split-Path -Parent $distDaemon) -WindowStyle Hidden
    }
}
