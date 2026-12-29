<div align="center">
  <img src="assets/icon.png" width="112" height="112" alt="PD Power Mini 图标">
  <h1>PD Power Mini</h1>
  <p><strong>WeAct Studio PD Power Mini 可调电源的原生桌面控制台</strong></p>
  <p>
    <img src="https://img.shields.io/badge/Rust-2024-orange?logo=rust&style=flat-square" alt="Rust 2024">
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20WSL-blue?style=flat-square" alt="Platform">
    <img src="https://img.shields.io/badge/UI-egui-0f766e?style=flat-square" alt="egui">
    <img src="https://img.shields.io/badge/version-1.0.0-blue?style=flat-square" alt="Version 1.0.0">
    <img src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square" alt="Apache-2.0">
    <img src="https://img.shields.io/badge/tests-48%20passed-brightgreen?style=flat-square" alt="48 tests passed">
    <img src="https://github.com/JasonFreeLab/PD-Power-Mini/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI">
    <img src="https://github.com/JasonFreeLab/PD-Power-Mini/actions/workflows/release.yml/badge.svg" alt="Release">
  </p>
  <p>纯 Rust · 单文件原生界面 · 完全离线 · Windows / Linux / WSL</p>
</div>

## 简介

PD Power Mini 是 WeAct Studio PD Power Mini 可调电源的桌面控制台，使用 **Rust + egui** 原生实现。
它不依赖浏览器、WebView2、.NET 或 VC++ 运行库，也没有运行时服务或联网依赖；单个可执行文件即可使用。

项目协议与交互同步上游网页版 `https://tools.weactstudio.com/PDPowerMini/`（当前对应 build `c1c9a784`，2026-12-16），
并在此基础上集成了离线/在线固件升级、串口自动恢复、跨平台构建与真机测试工具。

## 目录

- [功能特性](#功能特性)
- [支持平台](#支持平台)
- [快速开始](#快速开始)
- [固件升级](#固件升级)
- [命令行](#命令行)
- [配置与数据](#配置与数据)
- [构建](#构建)
- [CI/CD 与发布](#cicd-与发布)
- [测试与开发](#测试与开发)
- [项目结构](#项目结构)
- [上游与差异](#上游与差异)
- [已知限制](#已知限制)
- [许可证](#许可证)

## 功能特性

### 实时监控

- 实时电压、电流、功率读数，与设备屏幕显示值一致
- 三泳道趋势图（V / A / W），支持缩放、平移、跟随/定格、双击全览
- 可调趋势缓冲区：默认 4000 点，范围 200–100000，支持预设与自定义
- 大样本量按像素列 min/max 抽稀绘制，保留极值与波形轮廓
- 趋势数据导出 CSV（快照导出，时间戳使用本地时间）
- 采样周期可选 50 / 100 / 200 / 500 / 1000 / 2000 ms

### 电源控制

- 输出开关与输出状态（正常 / 恒流 CC / 过流 OC）
- 5 组输出档位，支持切档、写入设定、动态调节与保存到设备
- PD 输入电压请求（8.0–28.0 V，0.1 V 步进，受机型与输入条件限制）
- 过流保护、误差补偿、输出补偿、屏幕亮度、过流放电、上电自动输出
- 电流滤波窗口与定时开关（定时需要较新固件）
- 设备信息读取、重新读取全部、软复位、恢复出厂设置（带二次确认）

### 固件升级

- 固件来源：本地 `.fpk` 或官方在线目录
- 官方包完整性校验：magic、包头 CRC32、包体 CRC32、加密标记与 512 KB 上限
- 机型水印校验：V1 / V1.1 固件不通用，未知机型直接拒绝
- 优先使用在线目录的 `model → userString` 映射，离线时回退内置映射
- 记住上次成功连接的机型；设备停在 bootloader 时用于预填手动型号，无历史记录时禁止手动刷写
- 进入 bootloader、等待 USB 重新枚举、YMODEM-1K 传输、重启后版本回读
- 升级全过程拦截关窗并提示

### 体验

- 中 / 英 / 俄 / 德 四语言，深色 / 浅色 / 跟随系统主题
- 只有单个设备时自动连接；保存端口失效时自动回退到当前 CH343 设备
- 有多个串口时弹出原生端口列表，手动选择的端口会被记住
- `--mock` 模拟设备，可在无硬件时演示、截图和测试
- 通信日志按十六进制 / ASCII 分段着色

## 支持平台

| 平台 | 状态 | 运行方式 |
| --- | --- | --- |
| Windows 10 / 11 x64 | ✅ | 安装包 `PDPowerMini-Setup-1.0.0.exe` 或免安装 `pd-power-mini.exe` |
| Linux x86_64 | ✅ | `./build.sh` 生成 `release/pd-power-mini` |
| WSL2 + WSLg | ✅ | Linux 版本 + usbipd-win 转发 USB 串口 |
| macOS | ❌ | 未专门支持和测试 |

## 快速开始

### 硬件准备

1. 用 USB 数据线连接 PD Power Mini 与电脑。
2. **接上 PD 电源**。设备需要完成输入电源协商后才出现串口，这一步经常被误认为“驱动没装”。
3. Windows 通常需要 WCH CH343 串口驱动；多数机器已自带，新机器可到 WCH 官网安装一次。
4. Linux 通常内核自带 CH343 驱动，串口一般是 `/dev/ttyUSB0` 或 `/dev/ttyACM0`；当前用户需要有读写权限（如加入 `dialout` 组）。

> WSL2 的用户需要在 Windows 侧通过 usbipd-win 把 USB 串口附加到 WSL，例如：
> `usbipd attach --wsl --busid <BUSID>`。附加后设备通常显示为 `/dev/ttyACM0`。

### 运行

Windows：

1. 运行安装包 `PDPowerMini-Setup-1.0.0.exe`（按用户安装，不需要管理员权限），或直接运行 `pd-power-mini.exe`。
2. 点击右上角「连接设备」。只有一个串口时自动连接；有多个时弹出端口列表。

Linux / WSL：

```bash
./build.sh
./release/pd-power-mini
```

没有硬件时可以直接体验模拟模式：

```bash
# Windows
pd-power-mini.exe --mock

# Linux / WSL
./release/pd-power-mini --mock
```

## 固件升级

1. 连接设备后，点击顶栏的「升级」进入固件升级页。
2. 选择固件来源：
   - **本地 `.fpk`**：点击「选择本地 `.fpk`」；或直接把 `.fpk` 拖进窗口。
   - **在线获取**：点击「检查更新」，从官方目录选择对应机型的版本下载。
3. 页面显示包信息、包校验结果与机型匹配结论。机型不匹配或未知机型会被拒绝。
4. 勾选「我知道升级期间不能断电」，点击「开始升级」。
5. 等待进入 bootloader、传输、重启与版本回读完成；升级过程中不能切页或关闭窗口。
6. 失败时设备可能停留在 bootloader：保持当前页面或重新打开程序，确认机型和串口后重试，**不要断电**。

安全限制：

- 固件文件与 `raw_size` 均不得超过 512 KB。
- 本地包与在线包使用同一套机型校验。
- 在线目录不可达时，本地 `.fpk` 仍可用。
- `--mock` 模拟设备不支持刷写。

## 命令行

```text
pd-power-mini.exe / pd-power-mini                 正常模式
pd-power-mini.exe / pd-power-mini --mock          模拟设备（无需硬件）
pd-power-mini.exe --port COM10                    Windows：启动即连接指定串口
./pd-power-mini --port /dev/ttyACM0               Linux/WSL：启动即连接指定串口
```

## 配置与数据

设置文件位置：

| 平台 | 路径 |
| --- | --- |
| Windows | `%APPDATA%\pd-power-mini\settings.json` |
| Linux / WSL | `$XDG_CONFIG_HOME/pd-power-mini/settings.json`（默认 `~/.config/...`） |

保存的内容包括：语言、主题、采样周期、信息刷新周期、动态调节开关、实际串口、趋势缓冲上限与上次连接的设备型号。
程序启动后不会主动联网；只有点击在线固件目录 / 下载固件时才会调用系统 `curl` 访问官方站点。

## 构建

### Windows 一键构建

双击 `build.bat`，依次执行：

1. `cargo build --release`
2. `cargo test`
3. 使用 Inno Setup 生成安装包
4. 将 exe、安装包、README 和 LICENSE 复制到 `release\`

脚本会自动查找 Rust、GNU 工具链与 `tools\mingw64-bin` 中的 binutils。

### Linux / WSL 一键构建

```bash
chmod +x build.sh tools/bootstrap.sh
./build.sh
```

脚本会执行 `cargo build --release`、`cargo test`，生成 `release/pd-power-mini`，并复制 README 与 LICENSE。
首次使用前需要安装系统依赖（Debian / Ubuntu / WSL）：

```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libudev-dev \
  libx11-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
  fonts-wqy-microhei curl
```

`tools/bootstrap.sh` 会检查 Rust、`cc`、`pkg-config` 与 `libudev`；缺少 Rust 时自动调用官方 rustup 安装脚本。

### 手动构建

<details>
<summary>Windows（PowerShell）</summary>

```powershell
$env:PATH = "D:\my_projects\PD-Power-Mini\tools\mingw64-bin;$env:USERPROFILE\.cargo\bin;" +
            "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:PATH"
cargo build --release
cargo test
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer.iss
```

说明：Windows GNU 目标需要 binutils 的 `as.exe`；`tools/dlltool_wrapper.rs` 编译出的包装器用于剥离 rustc
传入的非法 `--temp-prefix` 参数。exe 图标和版本信息由 `assets/app.rc` + `build.rs` 使用 `windres`/`rcpp`
写入 PE 资源；Linux 构建会跳过这部分。

</details>

<details>
<summary>Linux / WSL</summary>

```bash
./tools/bootstrap.sh
cargo build --release
cargo test
./target/release/pd-power-mini --mock
```

</details>

## CI/CD 与发布

仓库内置 GitHub Actions 自动化：

- `.github/workflows/ci.yml`：push 到 `master` / `main` 或 Pull Request 时，在 Ubuntu 22.04 与 Windows 上运行 `cargo test --locked`、`cargo build --release --locked`，并编译 `real_device_probe` 示例。
- `.github/workflows/release.yml`：推送 `v*` tag 时自动执行：
  1. 校验 tag 版本与 `Cargo.toml` 的 `version` 一致；
  2. 构建 Linux x86_64 发布包与 Windows x64 便携包；
  3. 使用 Inno Setup 生成 Windows 安装包（版本号由 tag 注入）；
  4. 生成 `SHA256SUMS.txt` 并创建 GitHub Release。

发布新版本时，先确保 `Cargo.toml` 的 `version` 与 tag 一致（例如 `1.1.0`），然后推送 tag：

```bash
git tag v1.1.0
git push origin v1.1.0
```

也可以在 GitHub Actions 页面手动运行 `Release` 工作流并填写一个已存在的 tag。Release 附件包括：

- `PD-Power-Mini-<version>-linux-x86_64.tar.gz`
- `PD-Power-Mini-<version>-windows-x64.zip`
- `PDPowerMini-Setup-<version>.exe`
- `SHA256SUMS.txt`

## 测试与开发

```bash
cargo test
```

当前包含 **48 项**单元测试，覆盖协议编解码、帧切分、数值边界、版本门槛、`.fpk` 解析/校验、YMODEM 状态机、
串口端口选择、固件目录过滤与映射等。

真实设备测试工具位于 `tools/real_device_probe.rs`，不会打包进发布程序：

```powershell
# Windows
cargo run --example real_device_probe -- info COM10
cargo run --example real_device_probe -- monitor COM10 200 10
cargo run --example real_device_probe -- write-tests COM10
cargo run --example real_device_probe -- flash COM10 firmware.fpk
```

```bash
# Linux / WSL
cargo run --example real_device_probe -- info /dev/ttyACM0
cargo run --example real_device_probe -- monitor /dev/ttyACM0 200 10
cargo run --example real_device_probe -- write-tests /dev/ttyACM0
cargo run --example real_device_probe -- flash /dev/ttyACM0 firmware.fpk
```

> `write-tests` 会短暂开关输出并临时修改设备设置（结束后自动恢复）；请确保输出端空载且开始时输出关闭。
> `flash` 会进入 bootloader 并写入固件，只在明确确认设备和固件包时使用。

## 项目结构

```text
PD-Power-Mini/
├── src/
│   ├── app.rs        # egui 界面、趋势图、升级页、提示与对话框
│   ├── link.rs       # 串口工作线程、任务队列、轮询与写入确认
│   ├── proto.rs      # 帧协议、编解码、版本门槛与数值边界
│   ├── mock.rs       # 模拟设备（--mock）
│   ├── fpk.rs        # .fpk 解析、CRC / 水印 / 大小校验
│   ├── ymodem.rs     # YMODEM-1K 发送端
│   ├── updater.rs    # 机型映射与 USB 重新枚举等待
│   ├── catalog.rs    # 在线固件目录（系统 curl）
│   ├── i18n.rs       # 四语言支持
│   └── store.rs      # 设置持久化
├── assets/           # 图标与多语言字典
├── tests/fixtures/   # 官方 .fpk 测试样本
├── tools/            # 引导脚本、真机测试探针与 Windows 辅助工具
├── .github/          # GitHub Actions CI 与发布工作流
├── build.bat         # Windows 一键构建
├── build.sh          # Linux / WSL 一键构建
├── installer.iss     # Inno Setup 安装包脚本
├── build.rs          # Windows PE 资源编译
└── LICENSE           # Apache License 2.0
```

## 上游与差异

| 项目 | 说明 |
| --- | --- |
| 上游网页版 | [tools.weactstudio.com/PDPowerMini](https://tools.weactstudio.com/PDPowerMini/)（build `c1c9a784`，2026-12-16） |
| 恢复出厂设置 | 增加二次确认（网页版点击即发送） |
| 串口选择 | 原生下拉列表，自动识别 CH343 并处理端口变化 |
| CSV 导出 | 使用原生保存对话框；Linux/WSL 无对话框时保存到 `~/Documents/PDPowerMini`；时间戳使用本地时间 |
| 设置持久化 | 独立存放在用户配置目录，不与其他工具共享 |
| 固件升级 | 整合在控制台内，本地/在线两种来源，统一机型校验，升级中拦截关窗 |

Linux/WSL 下如果缺少 `xdg-desktop-portal` 和 `zenity`，本地 `.fpk` 可通过升级页的路径输入框输入或直接拖放窗口；
中文界面优先级查找系统中的 Noto CJK / 文泉驿等字体，并通过 `fc-match sans-serif:lang=zh` 兜底。

## 已知限制

- 渲染使用 OpenGL（glow），需要可用的显卡驱动；在只有「Microsoft 基本显示适配器」的环境中可能无法创建窗口。
- WSL 需要 WSLg（Windows 11 自带）或可用的 X11/Wayland 显示；WSL2 真机串口需要 usbipd-win 转发。
- 在线固件目录与下载依赖系统 `curl`；离线时仍可使用本地 `.fpk`。
- 模拟设备不模拟 bootloader，因此 `--mock` 不能完成固件刷写。
- 「安装到桌面」等 PWA 能力属于网页版，原生版不包含。
- 固件升级失败时设备可能停留在 bootloader，需要重新进入升级流程重刷；升级期间切勿断电。

## 许可证

本项目原创代码与文档采用 [Apache License 2.0](LICENSE) 许可证。
你可以在遵守许可证条款的前提下使用、修改和分发本项目。

`assets/` 中来源于 WeAct Studio 的图标等第三方素材，其版权归原权利人所有，不在本项目许可证的授权范围内。
