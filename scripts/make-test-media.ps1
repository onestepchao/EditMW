# Makes the media the engine checks use, in tests\media (not committed). Needs ffmpeg on PATH (any
# build with libx264/libx265; it's only used here, never shipped) and the MSVC environment (cargo.cmd
# loads it). Usage: scripts\make-test-media.ps1 [-Seconds 4]
param([double]$Seconds = 4)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'tests\media'
New-Item -ItemType Directory -Force $out | Out-Null

& (Join-Path $PSScriptRoot 'cargo.cmd') build --release -p editroom-testgen --offline
if ($LASTEXITCODE) { throw 'building make-test-clip failed' }
$gen = Join-Path $root 'target\release\make-test-clip.exe'

# Colour patch clips, named as FormatCheck.swift expects (sdr_, hlg_, pq_, applelog_).
$clips = @(
  @('sdr_h264_1080p30.mov',       'sdr',      'h264',        1920, 1080, 30),
  @('sdr_hevc8_1080p30.mov',      'sdr',      'hevc8',       1920, 1080, 30),
  @('hlg_hevc10_1080p30.mov',     'hlg',      'hevc10',      1920, 1080, 30),
  @('pq_hevc10_1080p30.mov',      'pq',       'hevc10',      1920, 1080, 30),
  @('applelog_prores_1080p30.mov','applelog', 'prores422hq', 1920, 1080, 30),
  @('sdr_h264_2160p30.mov',       'sdr',      'h264',        3840, 2160, 30)
)
foreach ($c in $clips) {
  & $gen (Join-Path $out $c[0]) $c[1] $c[2] $c[3] $c[4] $c[5] $Seconds
  if ($LASTEXITCODE) { throw "making $($c[0]) failed" }
}

function Invoke-Ffmpeg([string]$Name, [string[]]$Arguments) {
  $ff = @('-hide_banner', '-loglevel', 'error', '-y')
  & ffmpeg @ff @Arguments
  if ($LASTEXITCODE) { throw "making $Name failed" }
  Write-Host "wrote $Name"
}

# Second distinct 4K30 clip with animated pattern + audio for 2-layer 4K composition & A/V sync checks.
Invoke-Ffmpeg 'layer2_h264_2160p30.mov' @(
  '-f', 'lavfi', '-i', "testsrc2=size=3840x2160:rate=30:duration=${Seconds}",
  '-f', 'lavfi', '-i', "sine=frequency=440:beep_factor=2:duration=${Seconds}:sample_rate=48000",
  '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '18', '-g', '30', '-pix_fmt', 'yuv420p',
  '-c:a', 'aac', '-b:a', '192k',
  (Join-Path $out 'layer2_h264_2160p30.mov')
)

$audioSecs = $Seconds * 3

# Formats Windows can't play itself, and sound: the remux and audio paths.
Invoke-Ffmpeg 'vp9_opus_720p25.webm' @(
  '-f', 'lavfi', '-i', "testsrc2=size=1280x720:rate=25:duration=${Seconds}",
  '-f', 'lavfi', '-i', "sine=frequency=440:duration=${Seconds}:sample_rate=48000",
  '-c:v', 'libvpx-vp9', '-b:v', '2M', '-c:a', 'libopus',
  (Join-Path $out 'vp9_opus_720p25.webm')
)
Invoke-Ffmpeg 'mpeg2_pcm_1080p25.mkv' @(
  '-f', 'lavfi', '-i', "testsrc2=size=1920x1080:rate=25:duration=${Seconds}",
  '-f', 'lavfi', '-i', "sine=frequency=1000:duration=${Seconds}:sample_rate=48000",
  '-c:v', 'mpeg2video', '-q:v', '3', '-c:a', 'pcm_s16le',
  (Join-Path $out 'mpeg2_pcm_1080p25.mkv')
)
Invoke-Ffmpeg 'tone_220hz_-6db.wav' @(
  '-f', 'lavfi', '-i', "sine=frequency=220:duration=${audioSecs}:sample_rate=48000",
  '-af', 'volume=-6dB', '-c:a', 'pcm_s24le',
  (Join-Path $out 'tone_220hz_-6db.wav')
)
Invoke-Ffmpeg 'pinknoise.m4a' @(
  '-f', 'lavfi', '-i', "anoisesrc=color=pink:duration=${audioSecs}:sample_rate=48000:amplitude=0.25",
  '-c:a', 'aac', '-b:a', '192k',
  (Join-Path $out 'pinknoise.m4a')
)
Invoke-Ffmpeg 'photo_4032x3024.jpg' @(
  '-f', 'lavfi', '-i', 'testsrc2=size=4032x3024:rate=1',
  '-frames:v', '1',
  (Join-Path $out 'photo_4032x3024.jpg')
)
Invoke-Ffmpeg 'broadcast_mpeg2_1080p25.mxf' @(
  '-f', 'lavfi', '-i', "testsrc2=size=1920x1080:rate=25:duration=${Seconds}",
  '-f', 'lavfi', '-i', "sine=frequency=523:duration=${Seconds}:sample_rate=48000",
  '-c:v', 'mpeg2video', '-b:v', '15M', '-c:a', 'pcm_s16le', '-ar', '48000',
  (Join-Path $out 'broadcast_mpeg2_1080p25.mxf')
)
Invoke-Ffmpeg 'portrait_rot90_1080x1920.mov' @(
  '-noautorotate', '-display_rotation', '-90', '-f', 'lavfi', '-i', "testsrc2=size=1920x1080:rate=30:duration=${Seconds}",
  '-f', 'lavfi', '-i', "sine=frequency=330:duration=${Seconds}:sample_rate=48000",
  '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '18', '-pix_fmt', 'yuv420p',
  '-c:a', 'aac',
  (Join-Path $out 'portrait_rot90_1080x1920.mov')
)

Get-ChildItem $out | Format-Table Name, Length
