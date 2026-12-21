<#
.SYNOPSIS
  Builds EditMW release artifacts:
    1) Portable Windows x64 folder + .zip (zero install, runs anywhere)
    2) NSIS .exe Windows Installer (with .room/.cutplay file associations & LGPL FFmpeg DLLs)
    3) SHA256SUMS.txt + GitHub/Tauri-compatible latest.json update manifest
#>
param(
    [switch]$SkipFrontend,
    [switch]$SkipReleaseCompile,
    [switch]$SkipNsis,
    [switch]$Offline,
    [string]$ReleaseBaseUrl = "https://github.com/onestepchao/EditMW/releases/latest/download",
    [string]$ReleaseNotes = "EditMW v0.1.0 — Initial Windows native port of Editroom (synced through upstream v1.3.12 / 57d7453)."
)

$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TauriConf = Get-Content -Raw (Join-Path $Root "src-tauri\tauri.conf.json") | ConvertFrom-Json
$Version = $TauriConf.version
$OutRoot = Join-Path $Root "dist-release"
$FfmpegBin = Join-Path $Root "vendor\ffmpeg\win64-lgpl-shared\bin"
$RequiredDlls = @(
    "avcodec-63.dll",
    "avformat-63.dll",
    "avutil-61.dll",
    "swresample-7.dll",
    "swscale-10.dll"
)

Write-Host "==> EditMW v$Version Windows x64 Release Packager" -ForegroundColor Cyan

# 1. Frontend production build
if (-not $SkipFrontend) {
    Write-Host "==> Building React/TypeScript frontend (dist/)" -ForegroundColor Yellow
    & (Join-Path $Root "scripts\npm.cmd") run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed with exit code $LASTEXITCODE" }
}

# 2. Rust release binary (custom-protocol embeds dist/ directly into editmw.exe)
if (-not $SkipReleaseCompile) {
    Write-Host "==> Building Rust release binary (editmw.exe)" -ForegroundColor Yellow
    $cargoArgs = @("build", "--release", "-p", "editmw", "--features", "tauri/custom-protocol")
    if ($Offline) { $cargoArgs += "--offline" }
    & (Join-Path $Root "scripts\cargo.cmd") @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed with exit code $LASTEXITCODE" }
}

$ReleaseExe = Join-Path $Root "target\release\editmw.exe"
if (-not (Test-Path $ReleaseExe)) {
    throw "Release binary not found at $ReleaseExe"
}

New-Item -ItemType Directory -Force -Path $OutRoot | Out-Null

# 3. Assemble Portable Edition (Folder + ZIP)
$PortableName = "EditMW-$Version-win64-portable"
$PortableDir = Join-Path $OutRoot $PortableName
$PortableZip = Join-Path $OutRoot "$PortableName.zip"

Write-Host "==> Assembling Portable Edition: $PortableDir" -ForegroundColor Yellow
if (Test-Path $PortableDir) { Remove-Item -Recurse -Force $PortableDir }
if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
New-Item -ItemType Directory -Force -Path $PortableDir | Out-Null

Copy-Item -LiteralPath $ReleaseExe -Destination (Join-Path $PortableDir "editmw.exe") -Force
foreach ($dll in $RequiredDlls) {
    $src = Join-Path $FfmpegBin $dll
    if (-not (Test-Path $src)) { throw "Required FFmpeg DLL missing: $src" }
    Copy-Item -LiteralPath $src -Destination (Join-Path $PortableDir $dll) -Force
}

Copy-Item -LiteralPath (Join-Path $Root "LICENSE") -Destination (Join-Path $PortableDir "LICENSE") -Force
Copy-Item -LiteralPath (Join-Path $Root "THIRD_PARTY_NOTICES.txt") -Destination (Join-Path $PortableDir "THIRD_PARTY_NOTICES.txt") -Force
Copy-Item -LiteralPath (Join-Path $Root "FFMPEG_LGPL_LICENSE.txt") -Destination (Join-Path $PortableDir "FFMPEG_LGPL_LICENSE.txt") -Force

# Presence of portable.flag activates portable data storage (.\EditMW-Data\) and Portable badge in About
Set-Content -Path (Join-Path $PortableDir "portable.flag") -Value "portable=true`n" -Encoding ASCII

$ReadmeText = @"
EditMW v$Version — Windows x64 Portable Edition
================================================

Initial community Windows native port of macOS Editroom (synced through upstream v1.3.12 / 57d7453).
Not affiliated with or endorsed by Wonder Assembly LLC.

Quick Start:
  1. Double-click `editmw.exe` to launch EditMW (no installation required).
  2. Recovery snapshots & portable data are stored inside `.\EditMW-Data\`.
  3. Supports `.room` & `.cutplay` project files (compatible with macOS Editroom v1.3.12).
  4. MCP / AI Agents: Open Settings -> AI to connect Codex CLI or Antigravity (Gemini),
     or run `editmw.exe --mcp --from codex` as an MCP stdio bridge (47 tools).

Open-Source Licenses:
  - EditMW & upstream Editroom: MIT License (see LICENSE)
  - Dynamically linked FFmpeg DLLs (avcodec/avformat/avutil/swresample/swscale):
    GNU LGPL v3 (see FFMPEG_LGPL_LICENSE.txt and THIRD_PARTY_NOTICES.txt)
"@
Set-Content -Path (Join-Path $PortableDir "README.txt") -Value $ReadmeText -Encoding UTF8

Write-Host "==> Compressing Portable ZIP: $PortableZip" -ForegroundColor Yellow
Compress-Archive -Path $PortableDir -DestinationPath $PortableZip -CompressionLevel Optimal -Force

# 4. NSIS .exe Installer via Tauri CLI (reuses release build!)
$NsisDest = $null
if (-not $SkipNsis) {
    Write-Host "==> Building NSIS .exe Installer via Tauri bundler" -ForegroundColor Yellow
    $tauriArgs = @("run", "tauri", "--", "build", "--bundles", "nsis", "--no-sign")
    if ($Offline) { $tauriArgs += @("--", "--offline") }
    & (Join-Path $Root "scripts\npm.cmd") @tauriArgs
    if ($LASTEXITCODE -ne 0) { throw "Tauri NSIS build failed with exit code $LASTEXITCODE" }
    $NsisDir = Join-Path $Root "target\release\bundle\nsis"
    $FoundSetup = Get-ChildItem -Path $NsisDir -Filter "*.exe" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $FoundSetup) { throw "NSIS installer .exe not found under $NsisDir" }
    $NsisDest = Join-Path $OutRoot $FoundSetup.Name
    Copy-Item -LiteralPath $FoundSetup.FullName -Destination $NsisDest -Force
}

# 5. Checksums + latest.json Update Manifest
$Artifacts = @()
if ($NsisDest -and (Test-Path $NsisDest)) { $Artifacts += (Get-Item $NsisDest) }
if (Test-Path $PortableZip) { $Artifacts += (Get-Item $PortableZip) }

$ShaLines = @()
$NsisHash = $null
$NsisName = $null
$PortableHash = $null

foreach ($art in $Artifacts) {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $art.FullName).Hash.ToLowerInvariant()
    $ShaLines += "$hash  $($art.Name)"
    if ($art.Name.EndsWith(".exe")) {
        $NsisHash = $hash
        $NsisName = $art.Name
    } elseif ($art.Name.EndsWith(".zip")) {
        $PortableHash = $hash
    }
}
$ShaPath = Join-Path $OutRoot "SHA256SUMS.txt"
Set-Content -Path $ShaPath -Value ($ShaLines -join "`n") -Encoding ASCII

$PubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$ManifestObj = [ordered]@{
    version  = $Version
    notes    = $ReleaseNotes
    pub_date = $PubDate
    platforms = [ordered]@{
        "windows-x86_64" = [ordered]@{
            url          = if ($NsisName) { "$ReleaseBaseUrl/$NsisName" } else { "$ReleaseBaseUrl/EditMW_${Version}_x64-setup.exe" }
            sha256       = $NsisHash
            portable_url = "$ReleaseBaseUrl/$PortableName.zip"
            portable_sha256 = $PortableHash
        }
    }
}
$ManifestPath = Join-Path $OutRoot "latest.json"
$ManifestObj | ConvertTo-Json -Depth 6 | Set-Content -Path $ManifestPath -Encoding UTF8

Write-Host ""
Write-Host "==> Release Artifacts Ready in $OutRoot :" -ForegroundColor Green
Get-ChildItem -Path $OutRoot | ForEach-Object {
    if ($_.PSIsContainer) {
        Write-Host ("  [DIR]  {0}" -f $_.Name)
    } else {
        Write-Host ("  [FILE] {0,-40} {1,8:N2} MB" -f $_.Name, ($_.Length / 1MB))
    }
}
