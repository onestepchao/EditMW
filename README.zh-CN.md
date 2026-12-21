<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="EditMW Logo" />

<h1>EditMW</h1>

<p><strong>面向 Windows 的高性能原生视频剪辑器 —— 基于 macOS 开源项目 <a href="https://github.com/robbietilton/Editroom">Editroom</a> 的初版社区移植</strong></p>

<p>
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p>
  <img src="https://img.shields.io/badge/平台-Windows%2010%2F11%20x64-0078D6?style=flat-square&logo=windows" alt="Windows x64" />
  <img src="https://img.shields.io/badge/上游对齐-Editroom%20v1.3.12-6C5CE7?style=flat-square" alt="上游 Editroom v1.3.12" />
  <img src="https://img.shields.io/badge/架构-Rust%20%2B%20Tauri%202%20%2B%20wgpu-EA580C?style=flat-square&logo=rust" alt="Rust + Tauri 2 + wgpu" />
  <img src="https://img.shields.io/badge/MCP-47%20工具-10B981?style=flat-square" alt="47 个 MCP 工具" />
  <img src="https://img.shields.io/badge/协议-MIT-blue?style=flat-square" alt="MIT License" />
</p>

</div>

---

> [!IMPORTANT]
> **开源署名与构建基线**  
> **EditMW** 是基于开源 macOS 视频剪辑软件 **[Editroom](https://github.com/robbietilton/Editroom)**（MIT License, Copyright © 2026 Wonder Assembly LLC）制作的 **Windows 原生初版移植（`v0.1.0`）**。  
> 本项目为独立社区移植版本，**与上游 Editroom 作者及 Wonder Assembly LLC 无官方从属、赞助或背书关系**。
>
> - **基于上游版本构建**：[Editroom `v1.3.12`](https://github.com/robbietilton/Editroom/releases/tag/v1.3.12) 及之后 `main` 分支 7 个提交 — commit [`57d7453`](https://github.com/robbietilton/Editroom/commit/57d74532d8021ad9e33625a2b871875117e76988)（`v1.3.12-7-g57d7453`，2026-12-20）
> - **工程文件兼容**：`.room` / `.cutplay` 工程格式与上游 Editroom `v1.3.12` 保持双向兼容
> - **Windows 构建栈**：Tauri 2 · Rust（`wgpu` 24 DX12 / `cpal` 0.15）· FFmpeg `9.1`（LGPL 动态库）· React 19 + TypeScript

---

## 核心特性

EditMW 使用 **Tauri 2 + Rust 原生引擎**（`wgpu` DirectX 12 GPU 合成、`cpal` WASAPI 音频时钟、LGPL 动态链接 FFmpeg）替代原版 macOS 独占框架（AppKit / AVFoundation / Core Image / Metal），界面层采用 **React + TypeScript** 构建。

| 模块 | 初版移植（`v0.1.0`）已支持能力 |
| :--- | :--- |
| **时间线与工程兼容** | 多轨视频/音频/标题/纯色剪辑、分割、波纹删除、合拢空隙、变速曲线、冻结帧、多片段分组倒放、单节/全量属性复制粘贴、顶栏标签拖拽排序、崩溃恢复；支持 `.room` / `.cutplay` 与 macOS Editroom 双向读写 |
| **GPU 实时合成（`wgpu` DX12）** | 4K 实时预览与导出共享同一管线：三色轮调色、8 套内置 Look 与自定义 `.cube` 3D LUT（支持 Rec.709 / Apple Log 模式）、7 色区 HSL、色阶、LUT 前 Film Grain 胶片颗粒、**18 种混合模式**（悬停实时预览）、绿/蓝幕抠像、SDF 圆角羽化遮罩、阴影、转场（溶解/浸黑/划像）、透明通道视频叠加与 Win32 GDI 标题/逐词动态字幕 |
| **音频引擎与硬件导出** | `cpal` 采样级主时钟、多轨静音/独奏/闪避/拖动出声、**4 段实时 EQ**（80 Hz 低切 + 低/中/高频与 5 预设）、BS.1770-4 LUFS 响度目标与真峰值限幅器；硬件加速 MP4（NVENC / QSV / AMF / Media Foundation / OpenH264）、16-bit WAV 与 FCPXML 1.10 导出 |
| **AI Magic 与 MCP（47 工具）** | 内置 Streamable HTTP MCP 服务（`127.0.0.1:47920/mcp`）与 `--mcp` stdio 桥接（含跨标签防误改保护）；Windows 侧默认接入 **Codex CLI**，同时支持 **Antigravity (Gemini)**、Claude 与离线本地规则/节拍自动剪辑 |

> [!NOTE]
> **初版状态提示**：目前仍处于早期移植版本，原版依赖苹果端侧框架的能力（Apple Vision / Speech / FoundationModels）已通过纯 Rust 离线算法、可选本地 Whisper CLI 与外部 AI 代理替代；欢迎反馈问题或提交 PR。

---

## 快速上手

### 环境要求
- **Windows 10 / 11 (x64)**
- **Rust**（stable, `x86_64-pc-windows-msvc`）与 **Visual Studio Build Tools**（含 C++ 桌面开发组件）
- **Node.js 20+**（含 `npm`）
- **PowerShell**（`pwsh` 或 Windows PowerShell）

### 1. 克隆并拉取 LGPL 版 FFmpeg
```powershell
git clone https://github.com/onestepchao/EditMW.git
cd EditMW
npm install
pwsh -NoProfile -File scripts/fetch-ffmpeg.ps1
```
> `scripts/fetch-ffmpeg.ps1` 会自动下载 **LGPL 动态链接版 FFmpeg** 到 `vendor/ffmpeg/win64-lgpl-shared/`。本仓库不包含任何 GPL 组件，也不提交 FFmpeg 二进制文件。

### 2. 本地启动与测试
请通过 `scripts\npm.cmd` 和 `scripts\cargo.cmd` 运行，脚本会自动加载 MSVC 链接环境与 LGPL FFmpeg DLL 路径：

```powershell
# 开发模式启动（Vite 热更新 + Tauri 窗口）
.\scripts\npm.cmd run tauri dev

# 运行全部 Rust 工作区单元测试
.\scripts\cargo.cmd test --workspace
```

<details>
<summary><strong>更多命令（独立本地运行 / 仅构建前端 / 生成测试素材）</strong></summary>

```powershell
# 仅构建 React 前端
.\scripts\npm.cmd run build

# 独立本地构建并直接运行（内嵌前端产物，无需额外启动 Vite）
.\scripts\npm.cmd run build
.\scripts\cargo.cmd build -p editmw --features tauri/custom-protocol
$env:PATH = "$PWD\vendor\ffmpeg\win64-lgpl-shared\bin;$env:PATH"
.\target\debug\editmw.exe

# 可选：生成本地测试音视频素材到 tests/media/
pwsh -NoProfile -File scripts/make-test-media.ps1
```

</details>

---

## 项目结构

```text
EditMW/
├── crates/
│   ├── core/        # Project/Clip/Track 数据模型、.room 读写、剪辑操作与撤销栈、FCPXML
│   ├── media/       # FFmpeg LGPL FFI、D3D11VA/透明通道解码、ScrubCache、ScrubStrips
│   ├── render/      # wgpu (DX12) 多层合成器、WGSL 特效着色器（LUT/颗粒/混合/抠像/遮罩）、GDI 字幕
│   ├── audio/       # cpal 主时钟、多轨混音、4 段实时 EQ、拖动出声、BS.1770 响度与限幅器
│   ├── export/      # 硬件加速 MP4 与 16-bit WAV 导出管线
│   ├── analysis/    # 节拍检测、场景标签、SRT/Whisper 转录、STFT 人声分离
│   ├── mcp/         # Streamable HTTP MCP 服务（47 工具）、--mcp stdio 桥、AgentConnect
│   ├── magic/       # 本地自动剪辑规划 + Codex / Antigravity / Claude Magic 驱动
│   └── testgen/     # 标准测试素材生成器
├── src-tauri/       # Tauri 2 入口、多轨播放引擎、单实例守护与更新检查
├── ui/              # React + TypeScript 前端界面（时间线 Canvas、WebGL2 预览、Inspector）
└── scripts/         # MSVC/FFmpeg 环境脚本、测试素材生成与发布打包脚本
```

---

## 开源协议与合规说明

- **本项目源码**：采用 **MIT License**，详见 [LICENSE](LICENSE)。
- **上游项目致谢**：EditMW 基于 **[Editroom](https://github.com/robbietilton/Editroom)**（MIT License, Copyright © 2026 Wonder Assembly LLC）进行 Windows 原生移植。
- **FFmpeg（LGPL）**：运行时仅**动态链接** LGPL 版 FFmpeg 共享库（`avcodec` / `avformat` / `avutil` / `swresample` / `swscale`），不包含也不链接任何 GPL 组件（未使用 `x264` / `x265`）；用户可依据 LGPL 自由替换为接口兼容的自定义 LGPL FFmpeg DLL。完整声明详见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) 与 [FFMPEG_LGPL_LICENSE.txt](FFMPEG_LGPL_LICENSE.txt)。
