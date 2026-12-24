# SerialTools 串口调试助手

<img src="Tauri2/src-tauri/icons/icon.png" width="96" alt="SerialTools 图标" align="right" />

一个基于 **Rust** 的桌面端串口 / 网络调试工具，由**共享内核 + 两个 GUI 壳**组成：

- `Core/`：纯 Rust 领域内核（零 UI 依赖）——串口 / TCP / UDP、断帧、行组装、编码、HEX、搜索、
  SQLite 原始日志与录制、历史、配置，只实现一份。
- `GPUI/`：基于 GPUI（Zed 的 GPU 加速 UI 框架）的原生壳。
- `Tauri2/`：Tauri v2 + React 19 + Vite 壳。

面向嵌入式与产线调试场景：串口、TCP、UDP 共用同一套会话模型，收发、日志、录制、导出、统计完全复用。

- **多会话**：每个选项卡独立持有连接、参数、日志与发送预设，可同时开多个串口与网络接口。
- **纯本地**：无后端、无遥测，配置与日志全部落在本机。
- **Windows 优先**：无边框自绘标题栏、深色模式、高密度日志虚拟滚动。

---

## 功能

**连接**

| 类型 | 能力 |
|---|---|
| 串口 | 波特率 / 数据位 / 校验 / 停止位 / 流控；端口显示可读名称（如 `COM3 · USB-SERIAL CH340`），悬浮查看 VID/PID/厂商/序列号 |
| TCP 客户端 | 可指定本地 IP 与端口作为源地址 |
| TCP 服务端 | 持续监听，允许多个客户端先后接入，断开后自动回到「监听中」 |
| UDP | 可绑定本地端口；支持 `reply-to-source`，把数据发回最近一次收包的来源 |

**收发**

- 文本 / HEX 双向收发，发送编码支持 UTF-8、GBK、BIG5、Shift_JIS、UTF-16LE、ASCII。
- 行尾可选 `CR` / `LF` / `CRLF`，循环发送与定时发送，`Esc` 一键停止。
- 断帧规则三条：空闲（20 ms，默认开）、固定间隔（50 ms，默认关）、自定义起止标记（默认关）。
- 发送预设（命名、勾选、批量发送）与最近 20 条发送历史，按会话持久化。

**日志**

- 虚拟滚动，长时间高波特率运行不卡顿；可配置缓冲行数上限。
- 暂停显示（暂停期间不补显示，原始数据继续记录）、自动跟随、清屏、正则搜索与全量高亮。
- 时间戳开关、不可见字符标签化（CR/LF/TAB…）、自动换行、字号缩放（`Ctrl+滚轮`）。
- 自动落盘：每次连接在 `logs/` 下新建 SQLite 原始日志库 `auto-{时间}-{会话}.db`；
  RX / TX / SYS 原始记录全部入库，界面只消费 Core 组装好的日志行。
- 录制：另存独立的 `records/record-{时间}-{会话}.db`，支持暂停 / 继续；停止后按区间从自动日志补帧物化。
- 导出：按选项（文本 / HEX、编码、时间戳、方向标签、SYS）文本化导出；可打开当前日志 / 历史文件的预览。
- 历史页：列出自动日志与录制库，支持打开、导出、删除、一键清空；RX / TX 字节统计。

**界面**

- 侧栏、左栏、右栏、分界线均可拖拽调宽，支持侧栏 / 右栏收起。
- 深色 / 浅色主题，全局快捷键可在设置中自定义。
- 关闭窗口时若仍有接口在连接/监听，会拦截并弹确认框。

## 技术栈

- **共享内核 `Core`**：Rust crate `serialtools-core`（`serialport`、`socket2`、`encoding_rs`、
  `rusqlite`（SQLite 原始日志）、`if-addrs`、`windows` SetupAPI）
- **Tauri 壳**：Tauri v2 + React 19 + TypeScript + Vite，Radix UI 原语，Fluent UI System Icons
- **GPUI 壳**：Rust + GPUI（Direct3D 11）
- **测试**：Core 内置 Rust 单元测试（环回自测 + 存储/配置/编码测试）+ Node 原生运行 `.mts`（UI 侧逻辑）

## 快速开始

### 构建环境

- Node.js 22+（仅 Tauri 前端需要）
- Rust stable + Cargo（GPUI 要求 Rust 1.100+）
- MSVC 编译器 + Windows SDK（Windows 构建依赖）

工具链路径不做硬编码，构建前按环境变量或现场探测确定（详见 [`AGENTS.md`](AGENTS.md)）。

```powershell
# 首次构建 Tauri 壳前安装前端依赖（腾讯云镜像）
cd Tauri2\ui-react
npm install --registry=https://mirrors.cloud.tencent.com/npm/
cd ..\..

# 统一构建脚本（在仓库根目录；自动探测并装配 MSVC 环境）
.\Tools\build.ps1                  # 两端 debug
.\Tools\build.ps1 -Release         # 两端 release
.\Tools\build.ps1 -App tauri -Release
.\Tools\build.ps1 -App gpui -Release

# 产物（根目录 dist\，已被 .gitignore 忽略）
#   dist\serialtools-tauri.exe
#   dist\serialtools-gpui.exe
```

手动构建命令等价于：

```bash
cd Tauri2/ui-react && npm run build && cd ../..
cargo build -p serialtools --release
cargo build -p serialtools-gpui --release
# 产物分别来自 cargo target 目录，Tools\build.ps1 会复制并改名到根目录 dist\
```

> Rust 依赖走仓库根目录 `.cargo/config.toml` 配置的 rsproxy 国内源；
> 腾讯 npm 镜像不提供 crates.io，二者不要混用。

首次运行 Tauri 版需要系统已安装 **Microsoft Edge WebView2 运行时**，缺失时程序会弹窗引导下载。

## 项目结构

```
SerialTools/              # 根 Cargo workspace
  Cargo.toml
  Tools/                  # 脚本目录
    build.ps1             # 统一构建脚本（Tauri / GPUI → 根目录 dist\）
    check-version.mjs     # 全仓版本一致性检查
  dist/                   # 构建产物（忽略）：serialtools-tauri.exe / serialtools-gpui.exe
  .cargo/config.toml      # rsproxy 国内源
  Core/                   # 共享内核 serialtools-core（零 UI 依赖）
    src/
      types.rs            # 数据模型契约（含默认值与旧配置迁移）
      event.rs            # CoreEvent / Notifier / RxBatch 契约
      registry.rs         # Registry 公开 API 面
      serial.rs / net.rs / io.rs      # 连接与收发
      frame.rs / lines.rs             # 断帧与行组装
      rawlog.rs / logfile.rs          # SQLite 原始日志、录制、导出、历史
      config.rs / codec.rs / hex.rs / search.rs / local_ip.rs / win_ports.rs
      tests.rs            # 环回与领域单测
  GPUI/
    crates/app-gpui/      # GPUI 壳（只依赖 serialtools-core）
  Tauri2/
    src-tauri/src/        # Tauri 薄壳
      main.rs             # 装配与命令注册
      conn.rs             # 连接 / 发送命令包装
      event.rs            # CoreEvent → Tauri 事件桥
      log.rs              # 原始日志 / 录制 / 导出 / 历史 / 文件对话框
      config.rs           # 配置读写与目录选择
      state.rs / window.rs / webview2.rs
    ui-react/             # React 前端（只做 UI）
    tests/                # Node 单元测试（UI 纯逻辑 + 布局一致性）
```

依赖方向单向：`app-gpui → Core`、`serialtools → Core`。两个壳不再各自保存领域逻辑；
断帧、编码、落盘、录制、历史、配置迁移只在 `Core/` 实现一份。

## 测试

```bash
# Core 领域单测（两端共用；Linux 开发机需 libudev-dev）
cargo test -p serialtools-core

# Tauri 前端 UI 侧逻辑（Node 直接运行 TypeScript）
cd Tauri2/ui-react && npm test

# Tauri 壳自身测试（Windows）
cargo test -p serialtools

# GPUI 壳测试（Windows）
cargo test -p serialtools-gpui
```

## 数据与配置

| 内容 | 位置 |
|---|---|
| 配置 | `%APPDATA%\SerialTools\serialtools.json`（Core 统一读写，原子替换） |
| 自动日志 | `%APPDATA%\SerialTools\logs\auto-{时间}-{会话}.db`（SQLite 原始日志库） |
| 录制文件 | `%APPDATA%\SerialTools\records\record-{时间}-{会话}.db`（SQLite 录制库） |

日志与录制目录可在设置页修改。连接状态、暂停、定时发送、录制暂停等运行时状态不持久化，重启后回到初始值。

## 规划

未实现需求见 [`ROADMAP.md`](ROADMAP.md)。
