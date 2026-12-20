<p align="center"><img src="img/logo.png" width="112" alt="Jarvis"></p>
<h1 align="center">JARVIS // NEURAL OPS</h1>
<p align="center"><a href="README.md">English</a> · <a href="README_ZH.md">简体中文</a></p>
<p align="center">
  <a href="https://github.com/Koala973/jarvis-neural-ops/releases/tag/v0.1.0"><img src="https://img.shields.io/badge/release-v0.1.0-3978bc" alt="Release v0.1.0"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-red.svg" alt="MITNC-1.0 许可证"></a>
  <a href="https://github.com/Koala973/jarvis-neural-ops/actions/workflows/ci.yml"><img src="https://github.com/Koala973/jarvis-neural-ops/actions/workflows/ci.yml/badge.svg?branch=main&amp;label=Windows%20%26%20macOS" alt="CI Windows &amp; macOS"></a>
</p>

**先看电脑发生了什么，再决定要不要改。** 贾维斯把实时硬件数据、Windows 系统诊断和待审批操作放在同一个驾驶舱里。基础检查在本机完成，需要模型协助分析时再连接 AI 服务。

![极夜纯黑驾驶舱，WebGL2 粒子核心旁显示 RTX 4060 Ti 温度、功耗和显存](img/cockpit-obsidian.png)

## 使用前后

| 任务 | 原来的做法 | 使用贾维斯 |
| --- | --- | --- |
| 排查卡顿 | 在显卡工具、任务管理器和电源设置之间切换 | 在同一屏对照温度、功耗、显存和 CPU 负载 |
| 释放空间 | 逐个打开缓存目录确认内容 | 按规则和风险查看扫描结果，再决定删除范围 |
| 分析蓝屏 | 手动比对事件日志和转储文件 | 结合停止代码、系统事件与可用的 Minidump 取证 |
| 调整设置 | 对照通用教程猜测本机状态 | 先探测现状，核对目标后再审批 |
| 恢复配置 | 靠记忆逐项改回原值 | 查看账本，按检查点恢复支持回滚的改动 |

![灰纸白 Paper 主题下的实时硬件驾驶舱](img/cockpit-paper.png)

## 快速安装

从 [GitHub Releases](https://github.com/Koala973/jarvis-neural-ops/releases) 选择对应的安装包，打开前先核对同一版本的 `SHA256SUMS.txt`。本文截图来自 Windows，系统设置与游戏调度等功能依赖 Windows API。

### Windows x64 · 便携 ZIP

1. 将 **Jarvis-NeuralOps-v0.1.0-win64.zip** 完整解压到可写目录。
2. 保持 `Jarvis.exe` 和 `app/` 在同一层，双击启动。桌面窗口使用 Microsoft Edge。
3. 首次建议做只读扫描。需要提权或审批时，先核对目标路径和设置项。

### macOS 13 及以上 · Apple 芯片 DMG

发布页提供 **Jarvis-NeuralOps-v0.1.0-macos-arm64.dmg** 时，打开镜像并将 **Jarvis.app** 拖到「应用程序」。此包使用临时签名，未经 Apple 公证，系统可能阻止打开。Windows 设置代办、注册表修改与游戏调度仅适用于 Windows。

### 从源码构建

安装 Git、Node.js 22 和 Rust 稳定版。Windows 需要 MSVC 和 Windows SDK，macOS 需要 Xcode 命令行工具。

```sh
git clone https://github.com/Koala973/jarvis-neural-ops.git
cd jarvis-neural-ops
npm ci --prefix frontend
npm run build --prefix frontend
```

**Windows** · 在 PowerShell 7 中构建并打包便携版。

```powershell
$env:CARGO_TARGET_DIR = "target"
cargo build --release --workspace --locked
pwsh -File scripts/package-release.ps1 -Version v0.1.0 -SkipStopRunning
```

**macOS** · 在仓库根目录执行 `bash scripts/build-macos-dmg.sh v0.1.0`，脚本会构建前端和 Rust 工作区、签名并生成 DMG。打包需要四个程序均能原生编译，详见[构建要求](CONTRIBUTING.md)。两端产物均写入 `release/`。

## 核心模块

| 模块 | 能做什么 |
| --- | --- |
| 驾驶舱 | 切换极夜纯黑与灰纸白双主题，按需开启 WebGL2 粒子核心与动效。 |
| 清理与体检 | 按规则审阅清理项，检查系统健康状况和启动异常。 |
| 崩溃取证 | 对照 Windows 事件、蓝屏停止代码和 Minidump。 |
| 日常调优与游戏调度 | 调整电源与进程策略，游戏期间应用调度策略，退出后恢复原配置。 |
| 安全账本 | 查看事务，意外中断后恢复支持回滚的改动。 |
| AI 与语音 | 结合实测数据提问，连接兼容服务或 Ollama，配置语音识别与播报。 |
| 桌面代办 | 五个入口覆盖硬件加速 GPU 计划、刷新率、电源策略、游戏模式与录制、桌面窗口整理。 |
| 中转网关 | 上游密钥保留在服务端，向客户端签发可计量、可吊销的令牌。详见[部署指南](gateway/README.md)。 |

![AI 神经中枢与五项 Computer Use 一键代办](img/ai-computer-use-dark.png)

## 验证与安全

根据下载的文件选择命令，将完整摘要与发布页校验清单中的同名条目逐位核对。

```powershell
Get-FileHash .\Jarvis-NeuralOps-v0.1.0-win64.zip -Algorithm SHA256
```

```sh
shasum -a 256 Jarvis-NeuralOps-v0.1.0-macos-arm64.dmg
```

摘要可检查文件是否发生变化，请从可信发布页获取清单。账本与 AI 历史在本机进行完整性校验。使用云端模型可能发送诊断数据，请保管好启动链接、会话 Cookie 和凭据。删除文件可能无法恢复，账本仅支持部分设置回滚。

[Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)
