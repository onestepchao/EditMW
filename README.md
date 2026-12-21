<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="EditMW Logo" />

<h1>EditMW</h1>

<p><strong>A fast, native Windows video editor — initial community port of macOS <a href="https://github.com/robbietilton/Editroom">Editroom</a></strong></p>

<p>
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6?style=flat-square&logo=windows" alt="Windows x64" />
  <img src="https://img.shields.io/badge/Upstream%20Parity-Editroom%20v1.3.12-6C5CE7?style=flat-square" alt="Upstream Editroom v1.3.12" />
  <img src="https://img.shields.io/badge/Engine-Rust%20%2B%20Tauri%202%20%2B%20wgpu-EA580C?style=flat-square&logo=rust" alt="Rust + Tauri 2 + wgpu" />
  <img src="https://img.shields.io/badge/MCP-47%20Tools-10B981?style=flat-square" alt="47 MCP Tools" />
  <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="MIT License" />
</p>

</div>

---

> [!IMPORTANT]
> **Attribution & Upstream Baseline**  
> **EditMW** is an independent, community-maintained **initial Windows native port (`v0.1.0`)** inspired by and modeled after the open-source macOS video editor **[Editroom](https://github.com/robbietilton/Editroom)** (MIT License, Copyright © 2026 Wonder Assembly LLC).  
> EditMW is **not affiliated with, sponsored by, or endorsed by** Wonder Assembly LLC or the original Editroom authors.
>
> - **Built From Upstream**: [Editroom `v1.3.12`](https://github.com/robbietilton/Editroom/releases/tag/v1.3.12) + 7 commits on `main` — commit [`57d7453`](https://github.com/robbietilton/Editroom/commit/57d74532d8021ad9e33625a2b871875117e76988) (`v1.3.12-7-g57d7453`, 2026-12-20)
> - **Project Compatibility**: Bidirectional `.room` / `.cutplay` JSON compatibility with upstream Editroom `v1.3.12`
> - **Windows Stack**: Tauri 2 · Rust (`wgpu` 24 DX12 / `cpal` 0.15) · FFmpeg `9.1` (LGPL shared) · React 19 + TypeScript

---

## Highlights

EditMW replaces macOS-only frameworks (AppKit, AVFoundation, Core Image, Metal) with a **Rust + Tauri 2** native media engine (`wgpu` DirectX 12, `cpal` WASAPI, dynamically linked LGPL FFmpeg) and a **React + TypeScript** UI.

| Area | Capabilities in Initial Port (`v0.1.0`) |
| :--- | :--- |
| **Timeline & Editing** | Multi-track video/audio/title/solid editing, split, ripple delete, close gaps, speed ramps, freeze frame, grouped reverse, single-section & full property copy/paste, drag-reorderable project tabs, crash recovery, bidirectional `.room` / `.cutplay` support |
| **GPU Compositing (`wgpu` DX12)** | Real-time 4K playback, 3-wheel color grading, 8 built-in Looks & custom `.cube` 3D LUTs (Rec.709 / Apple Log modes), 7-band HSL, Levels, pre-LUT Film Grain, **18 Blend Modes** with live hover preview, Chroma Key, rounded SDF Masks, Drop Shadow, Dissolve/Dip/Wipe transitions, alpha-channel video overlays, Win32 GDI titles & dynamic word-reveal captions |
| **Audio & Export** | Sample-accurate `cpal` master clock, mute/solo/ducking/audible scrubbing, **4-band live Equalizer** (80 Hz low-cut + Bass/Mid/Treble & 5 presets), BS.1770-4 LUFS loudness targeting & true-peak limiter, hardware-accelerated MP4 (NVENC / QSV / AMF / Media Foundation / OpenH264), 16-bit WAV & FCPXML 1.10 export |
| **AI Magic & MCP (47 Tools)** | Built-in Streamable HTTP MCP server (`127.0.0.1:47920/mcp`) + `--mcp` stdio bridge with cross-tab edit guard; Windows-first **Codex CLI** integration alongside **Antigravity (Gemini)**, Claude, and an offline local rule/beat-cut engine |

> [!NOTE]
> **Early-Stage Status**: This is an initial Windows port. Apple-exclusive on-device ML APIs (Apple Vision / Speech / FoundationModels) are substituted with pure-Rust offline analysis, optional local Whisper CLI transcription, and external agent integrations. Bug reports and PRs are welcome!

---

## Quick Start

### Prerequisites
- **Windows 10 / 11 (x64)**
- **Rust** (stable, `x86_64-pc-windows-msvc`) + **Visual Studio Build Tools** (Desktop development with C++)
- **Node.js 20+** (`npm`)
- **PowerShell** (`pwsh` or Windows PowerShell)

### 1. Install Dependencies & Fetch LGPL FFmpeg
```powershell
git clone https://github.com/onestepchao/EditMW.git
cd EditMW
npm install
pwsh -NoProfile -File scripts/fetch-ffmpeg.ps1
```
> `scripts/fetch-ffmpeg.ps1` downloads the **LGPL shared build of FFmpeg** into `vendor/ffmpeg/win64-lgpl-shared/`. No GPL components or FFmpeg binaries are committed to this repository.

### 2. Run Locally
Use `scripts\npm.cmd` and `scripts\cargo.cmd` so MSVC linker paths and the LGPL FFmpeg DLL directory are configured automatically:

```powershell
# Launch in dev mode (Vite HMR + Tauri window)
.\scripts\npm.cmd run tauri dev

# Run the full Rust workspace test suite
.\scripts\cargo.cmd test --workspace
```

<details>
<summary><strong>More Commands (Standalone Local Run / Frontend Build / Test Fixtures)</strong></summary>

```powershell
# Build frontend only
.\scripts\npm.cmd run build

# Build & run standalone local debug binary (embeds UI, no Vite server needed)
.\scripts\npm.cmd run build
.\scripts\cargo.cmd build -p editmw --features tauri/custom-protocol
$env:PATH = "$PWD\vendor\ffmpeg\win64-lgpl-shared\bin;$env:PATH"
.\target\debug\editmw.exe

# Optional: generate local test video/audio fixtures into tests/media/
pwsh -NoProfile -File scripts/make-test-media.ps1
```

</details>

---

## Architecture & Project Layout

```text
EditMW/
├── crates/
│   ├── core/        # Project/Clip/Track models, .room JSON codec, edit ops, undo stack, FCPXML
│   ├── media/       # FFmpeg LGPL FFI, D3D11VA + alpha decode, ScrubCache, ScrubStrips
│   ├── render/      # wgpu (DX12) compositor, WGSL shaders (LUT/Grain/Blend/Key/Mask), GDI text/captions
│   ├── audio/       # cpal master clock, multi-track mixer, 4-band EQ, scrubber, BS.1770 LUFS & limiter
│   ├── export/      # Hardware-accelerated MP4 & 16-bit WAV export pipeline
│   ├── analysis/    # Beat detection, scene tags, SRT/Whisper transcripts, STFT voice isolation
│   ├── mcp/         # Streamable HTTP MCP server (47 tools), --mcp stdio bridge, AgentConnect
│   ├── magic/       # Local auto-cut planner + Codex / Antigravity / Claude Magic workers
│   └── testgen/     # Synthetic test media generator
├── src-tauri/       # Tauri 2 entrypoint, ProjectPlayback, single-instance pipe, updater
├── ui/              # React + TypeScript frontend (Timeline canvas, WebGL2 preview, Inspector)
└── scripts/         # MSVC/FFmpeg wrapper scripts, fixture generator & release packaging
```

---

## License & Open-Source Compliance

- **EditMW Source Code**: Licensed under the **MIT License** — see [LICENSE](LICENSE).
- **Upstream Attribution**: Based on **[Editroom](https://github.com/robbietilton/Editroom)** (MIT License, Copyright © 2026 Wonder Assembly LLC).
- **FFmpeg (LGPL)**: Dynamically links LGPL shared libraries (`avcodec`, `avformat`, `avutil`, `swresample`, `swscale`) at runtime with zero GPL components (`x264`/`x265` are not used). Users may swap in interface-compatible modified LGPL FFmpeg DLLs in accordance with the LGPL. Full notices and license texts are provided in [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) and [FFMPEG_LGPL_LICENSE.txt](FFMPEG_LGPL_LICENSE.txt).
