# Fetches an LGPL, shared (DLL) FFmpeg for Windows into vendor\ffmpeg\win64-lgpl-shared: headers,
# import libraries and DLLs, which the media crate builds against and the app ships beside its exe.
# Builds come from BtbN/FFmpeg-Builds (LGPL: no GPL or non-free parts). Picks the newest numbered
# release unless one is asked for. Usage: scripts\fetch-ffmpeg.ps1 [-Version 8.0]
param([string]$Version)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dest = Join-Path $root 'vendor\ffmpeg\win64-lgpl-shared'

$release = Invoke-RestMethod 'https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/tags/latest' -Headers @{ 'User-Agent' = 'editroom-win' }
$assets = $release.assets | Where-Object { $_.name -match '^ffmpeg-n(\d+\.\d+)-latest-win64-lgpl-shared-[\d.]+\.zip$' } |
  ForEach-Object { [pscustomobject]@{ Name = $_.name; Url = $_.browser_download_url; Version = [version]$Matches[1] } } |
  Sort-Object Version -Descending
if ($Version) { $assets = $assets | Where-Object { $_.Version -eq [version]$Version } }
$asset = $assets | Select-Object -First 1
if (-not $asset) { throw "No LGPL shared win64 build found$(if ($Version) { " for $Version" })." }

$zip = Join-Path ([IO.Path]::GetTempPath()) $asset.Name
Write-Host "Downloading $($asset.Name)…"
Invoke-WebRequest $asset.Url -OutFile $zip
$unpack = Join-Path ([IO.Path]::GetTempPath()) ('ffmpeg-' + [guid]::NewGuid())
Expand-Archive $zip $unpack
$top = Get-ChildItem $unpack -Directory | Select-Object -First 1
if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
Move-Item $top.FullName $dest
Remove-Item -Recurse -Force $unpack, $zip
Set-Content (Join-Path $root 'vendor\ffmpeg\VERSION') $asset.Version.ToString()

Write-Host "FFmpeg $($asset.Version) in $dest"
& (Join-Path $dest 'bin\ffmpeg.exe') -hide_banner -version | Select-Object -First 1
