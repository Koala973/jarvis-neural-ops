# Build and package JARVIS // NEURAL OPS into:
# 1) dist/ (with native GUI Jarvis.exe + updated release binaries & frontend)
# 2) release/Jarvis-NeuralOps/ (clean portable folder: top-level Jarvis.exe + app/ runtime)
# 3) release/Jarvis-NeuralOps-<version>-win64.zip
param(
    [ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+$')]
    [string]$Version = "v0.1.0",
    [switch]$SkipStopRunning
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.Runtime.InteropServices;

public static class Win32IconEmbedder {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr BeginUpdateResourceW(string pFileName, bool bDeleteExistingResources);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool UpdateResourceW(IntPtr hUpdate, IntPtr lpType, IntPtr lpName, ushort wLanguage, byte[] lpData, uint cbData);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool EndUpdateResourceW(IntPtr hUpdate, bool fDiscard);

    public static void Embed(string exePath, string icoPath) {
        byte[] ico = File.ReadAllBytes(icoPath);
        if (ico.Length < 6) throw new InvalidDataException("Invalid ICO header");
        ushort reserved = BitConverter.ToUInt16(ico, 0);
        ushort type = BitConverter.ToUInt16(ico, 2);
        ushort count = BitConverter.ToUInt16(ico, 4);
        if (reserved != 0 || type != 1 || count == 0) throw new InvalidDataException("Not a valid ICO file");

        IntPtr hUpdate = BeginUpdateResourceW(exePath, false);
        if (hUpdate == IntPtr.Zero) {
            throw new InvalidOperationException("BeginUpdateResourceW failed: " + Marshal.GetLastWin32Error());
        }
        bool ok = false;
        try {
            // Build RT_GROUP_ICON (type=14, id=1): 6-byte header + count * 14-byte GRPICONDIRENTRY
            using (var grp = new MemoryStream()) {
                grp.Write(BitConverter.GetBytes((ushort)0), 0, 2);
                grp.Write(BitConverter.GetBytes((ushort)1), 0, 2);
                grp.Write(BitConverter.GetBytes(count), 0, 2);

                for (int i = 0; i < count; i++) {
                    int entryOff = 6 + i * 16;
                    if (entryOff + 16 > ico.Length) throw new InvalidDataException("Truncated ICO entry");
                    uint bytesInRes = BitConverter.ToUInt32(ico, entryOff + 8);
                    uint imageOff = BitConverter.ToUInt32(ico, entryOff + 12);
                    if (imageOff + bytesInRes > ico.Length) throw new InvalidDataException("Truncated ICO image");

                    byte[] img = new byte[bytesInRes];
                    Buffer.BlockCopy(ico, (int)imageOff, img, 0, (int)bytesInRes);

                    ushort iconId = (ushort)(i + 1);
                    if (!UpdateResourceW(hUpdate, (IntPtr)3, (IntPtr)iconId, 0x0409, img, (uint)img.Length)) {
                        throw new InvalidOperationException("UpdateResourceW(RT_ICON) failed: " + Marshal.GetLastWin32Error());
                    }

                    // First 12 bytes of ICONDIRENTRY match GRPICONDIRENTRY, followed by 2-byte nID
                    grp.Write(ico, entryOff, 12);
                    grp.Write(BitConverter.GetBytes(iconId), 0, 2);
                }

                byte[] grpBytes = grp.ToArray();
                if (!UpdateResourceW(hUpdate, (IntPtr)14, (IntPtr)1, 0x0409, grpBytes, (uint)grpBytes.Length)) {
                    throw new InvalidOperationException("UpdateResourceW(RT_GROUP_ICON) failed: " + Marshal.GetLastWin32Error());
                }
            }
            ok = true;
        } finally {
            if (!EndUpdateResourceW(hUpdate, !ok)) {
                if (ok) throw new InvalidOperationException("EndUpdateResourceW failed: " + Marshal.GetLastWin32Error());
            }
        }
    }
}
"@

$icoPath = Join-Path $root 'assets\jarvis.ico'
if (-not (Test-Path $icoPath)) { throw "Missing icon: $icoPath" }

$exes = @('Jarvis.exe', 'jarvis-daemon.exe', 'jarvis-ui.exe', 'jarvis-gateway.exe')
$relDir = Join-Path $root 'target\release'
if ($env:CARGO_TARGET_DIR) {
    $relDir = Join-Path $env:CARGO_TARGET_DIR 'release'
} elseif ($env:GITHUB_ACTIONS -ne 'true' -and $env:LOCALAPPDATA) {
    $localDir = Join-Path $env:LOCALAPPDATA 'Temp\jarvis-cargo-target\release'
    $missing = $exes | Where-Object { -not (Test-Path -LiteralPath (Join-Path $localDir $_) -PathType Leaf) }
    if (-not $missing) { $relDir = $localDir }
}
foreach ($e in $exes) {
    $p = Join-Path $relDir $e
    if (-not (Test-Path $p)) { throw "Missing release binary: $p (run cargo build --release first)" }
}
if (-not (Test-Path (Join-Path $root 'frontend\dist\index.html'))) {
    throw "Missing frontend/dist/index.html (run npm run build in frontend/ first)"
}

# 1. Update dist/
$distDir = Join-Path $root 'dist'
if (-not $SkipStopRunning) {
    foreach ($exe in $exes) {
        $destination = Join-Path $distDir $exe
        Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($exe)) -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $destination } |
            Stop-Process -Force
    }
}
New-Item -ItemType Directory -Force -Path $distDir | Out-Null
foreach ($e in $exes) {
    $src = Join-Path $relDir $e
    $dst = Join-Path $distDir $e
    try {
        Copy-Item -Path $src -Destination $dst -Force -ErrorAction Stop
    } catch {
        Move-Item -Path $dst -Destination "$dst.old.$(Get-Date -Format 'HHmmss')" -Force
        Copy-Item -Path $src -Destination $dst -Force
    }
    if ($e -in @('Jarvis.exe', 'jarvis-daemon.exe', 'jarvis-ui.exe')) {
        [Win32IconEmbedder]::Embed($dst, $icoPath)
    }
}
foreach ($feTarget in @((Join-Path $distDir 'frontend\dist'), (Join-Path $distDir 'dist'))) {
    if (Test-Path $feTarget) { Remove-Item -Recurse -Force $feTarget }
    New-Item -ItemType Directory -Force -Path $feTarget | Out-Null
    Copy-Item -Path (Join-Path $root 'frontend\dist\*') -Destination $feTarget -Recurse -Force
}

# 2. Build clean portable staging folder (ZERO .bat files, immune to running elevated locks!)
$releaseRoot = Join-Path $root 'release'
New-Item -ItemType Directory -Force -Path $releaseRoot | Out-Null
$stageParent = Join-Path ([IO.Path]::GetTempPath()) ("jarvis-stage-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
$stagePkg = Join-Path $stageParent 'Jarvis-NeuralOps'
$stageApp = Join-Path $stagePkg 'app'
$zipPath = Join-Path $releaseRoot "Jarvis-NeuralOps-$Version-win64.zip"
$pkgDir = Join-Path $releaseRoot 'Jarvis-NeuralOps'

try {
    New-Item -ItemType Directory -Force -Path $stageApp | Out-Null
    Copy-Item -Path (Join-Path $distDir 'Jarvis.exe') -Destination (Join-Path $stagePkg 'Jarvis.exe') -Force
    foreach ($e in @('jarvis-daemon.exe', 'jarvis-ui.exe', 'jarvis-gateway.exe')) {
        Copy-Item -Path (Join-Path $distDir $e) -Destination (Join-Path $stageApp $e) -Force
    }
    New-Item -ItemType Directory -Force -Path (Join-Path $stageApp 'frontend\dist') | Out-Null
    Copy-Item -Path (Join-Path $root 'frontend\dist\*') -Destination (Join-Path $stageApp 'frontend\dist') -Recurse -Force
    if (Test-Path (Join-Path $root 'rules')) {
        Copy-Item -Path (Join-Path $root 'rules') -Destination (Join-Path $stageApp 'rules') -Recurse -Force
    }

    # 3. Zip portable release from clean stage
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Compress-Archive -Path $stagePkg -DestinationPath $zipPath -CompressionLevel Optimal

    # 4. Best-effort mirror to release/Jarvis-NeuralOps/ (warn instead of failing if elevated daemon is running)
    $mirrored = $true
    try {
        if (Test-Path $pkgDir) { Remove-Item -Recurse -Force $pkgDir -ErrorAction Stop }
        Copy-Item -Path $stagePkg -Destination $pkgDir -Recurse -Force -ErrorAction Stop
    } catch {
        $mirrored = $false
        Write-Warning "release/Jarvis-NeuralOps/ is locked by a running instance; ZIP package is 100% up-to-date: $($_.Exception.Message)"
    }

    Write-Output "PACKAGE_DIR: $pkgDir (mirrored=$mirrored)"
    Write-Output "SHA256: $((Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash)"
    Write-Output "PACKAGE_ZIP: $zipPath ($([Math]::Round((Get-Item $zipPath).Length / 1MB, 2)) MB)"
    Write-Output ("PORTABLE_TOP_LEVEL: " + ((Get-ChildItem $stagePkg | ForEach-Object { $_.Name }) -join ', '))
} finally {
    if (Test-Path $stageParent) {
        Remove-Item -Recurse -Force $stageParent -ErrorAction SilentlyContinue
    }
}
