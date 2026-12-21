# EditMW

> **项目说明 / Attribution Notice**  
> **EditMW** 是基于开源 macOS 视频剪辑软件 **[Editroom](https://github.com/robbietilton/Editroom)**（MIT License, Copyright © 2026 Wonder Assembly LLC）构建的 **Windows 原生初版移植（v0.1.0 Early Port）**。  
> 本项目为独立社区移植版本，与上游 Editroom 及 Wonder Assembly LLC 无官方从属或背书关系；工程文件（`.room` / `.cutplay`）力求与上游 macOS Editroom（当前已同步对齐至 **v1.3.12 / commit `57d7453`**）保持双向兼容。

EditMW uses **Tauri 2 + Rust** for its native media/GPU/audio engine (FFmpeg LGPL shared DLLs + `wgpu` DirectX 12 + `cpal` WASAPI) and **React + TypeScript** for the UI.

---

## 当前状态（初版移植）

这是一个面向 Windows 的**初版移植版本**，已打通核心剪辑、GPU 渲染合成、多轨混音、硬件编码导出与 MCP / AI 剪辑链路，但仍在持续打磨与完善中：

- ✅ **时间线与工程兼容**：多轨视频/音频/标题/纯色剪辑、分割、波纹删除、合拢空隙、变速曲线、冻结帧、分组倒放、属性/单节复制粘贴、多标签拖拽排序、崩溃恢复；支持 `.room` / `.cutplay` 与 macOS Editroom 双向读写。
- ✅ **GPU 实时合成与特效（`wgpu` DX12）**：调色轮、8 套内置 Look 与自定义 `.cube` 3D LUT（支持 Rec.709 / Apple Log 管线选择）、HSL/色阶、Film Grain 胶片颗粒、18 种混合模式（含悬停实时预览）、绿/蓝幕抠像、圆角羽化遮罩、阴影、转场（溶解/浸黑/划像）、透明通道视频叠加与 Win32 GDI 标题/动态字幕。
- ✅ **音频引擎与导出**：`cpal` 音频主时钟、多轨静音/独奏/闪避/拖动出声、4 段实时 EQ（80 Hz 低切 + 低/中/高频与 5 预设）、BS.1770-4 LUFS 响度目标与真峰值限幅器；硬件加速 MP4（NVENC / QSV / AMF / Media Foundation / OpenH264）、16-bit WAV 与 FCPXML 1.10 导出。
- ✅ **AI & MCP 生态（47 工具）**：内置本地 Streamable HTTP MCP 服务（`127.0.0.1:47920/mcp`）与 `--mcp` stdio 桥接；Windows 侧默认支持 **Codex CLI**，同时兼容 **Antigravity (Gemini)**、Claude 及本地离线规则引擎。
- ⚠️ **初版限制**：尚处于早期版本，部分 macOS 原生能力（如 Apple Vision / Speech 端侧模型）采用纯 Rust 离线算法或可选本地 Whisper CLI 替代；如遇边界问题欢迎提 Issue 或 PR。

---

## 本地运行与开发

### 环境要求
- Windows 10 / 11 (x64)
- **Rust**（stable, MSVC toolchain）与 **Visual Studio Build Tools**（含 C++ 桌面开发工具）
- **Node.js** 20+（含 `npm`）
- **PowerShell 7 (`pwsh`)** 或 Windows PowerShell

### 首次初始化
```powershell
npm install
pwsh -NoProfile -File scripts/fetch-ffmpeg.ps1
```
> `scripts/fetch-ffmpeg.ps1` 会自动拉取 **LGPL 动态链接版 FFmpeg** 到 `vendor/ffmpeg/win64-lgpl-shared/`（本仓库不包含任何 GPL 组件，也不提交 FFmpeg 二进制文件）。

### 启动与测试
请优先通过 `scripts\npm.cmd` 和 `scripts\cargo.cmd` 运行，脚本会自动配置 MSVC 链接环境与 LGPL FFmpeg DLL 的 `PATH`：

```powershell
# 开发模式启动（Vite HMR + Tauri 窗口）
.\scripts\npm.cmd run tauri dev

# 仅构建前端
.\scripts\npm.cmd run build

# 运行全部 Rust 工作区单元测试
.\scripts\cargo.cmd test --workspace

# 可选：生成本地测试音视频素材（tests/media/）
pwsh -NoProfile -File scripts/make-test-media.ps1
```

### 独立本地运行（无需 Vite 开发服务器）
```powershell
.\scripts\npm.cmd run build
.\scripts\cargo.cmd build -p editmw --features tauri/custom-protocol
$env:PATH = "$PWD\vendor\ffmpeg\win64-lgpl-shared\bin;$env:PATH"
.\target\debug\editmw.exe
```

---

## 项目结构

```text
├── crates/
│   ├── core/        # Project/Clip/Track 数据模型、.room 序列化、剪辑操作与撤销栈、FCPXML
│   ├── media/       # FFmpeg FFI 封装、硬件/透明通道解码、ScrubCache、ScrubStrips
│   ├── render/      # wgpu (DX12) 多层合成器、WGSL 特效着色器、3D LUT、GDI 文字/字幕
│   ├── audio/       # cpal 主时钟、多轨混音、4 段实时 EQ、拖动出声、LUFS 响度与限幅器
│   ├── export/      # 硬件加速 MP4 / WAV 导出管线
│   ├── analysis/    # 节拍检测、场景标签、SRT/Whisper 转录、STFT 人声分离
│   ├── mcp/         # Streamable HTTP MCP (47 工具)、--mcp stdio 桥、AgentConnect
│   ├── magic/       # 本地规则自动剪辑 + Codex / Antigravity / Claude Magic 驱动
│   └── testgen/     # 标准测试素材生成器
├── src-tauri/       # Tauri 2 入口、播放引擎、单实例守护与更新检查
├── ui/              # React + TypeScript 前端界面
└── scripts/         # MSVC/FFmpeg 环境脚本、测试素材生成与打包脚本
```

---

## 开源协议与合规声明

- **本项目代码**采用 **MIT License**，详见 [LICENSE](LICENSE)。
- **上游致谢**：EditMW 基于 [Editroom](https://github.com/robbietilton/Editroom)（MIT License, Copyright © 2026 Wonder Assembly LLC）进行 Windows 平台原生移植与适配。
- **FFmpeg (LGPL)**：本项目仅在运行时**动态链接** LGPL 版本的 FFmpeg 共享库（`avcodec` / `avformat` / `avutil` / `swresample` / `swscale`），不包含也不链接任何 GPL 组件（如 `x264` / `x265`）。完整第三方开源声明与 LGPL 许可文本请见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) 与 [FFMPEG_LGPL_LICENSE.txt](FFMPEG_LGPL_LICENSE.txt)。
