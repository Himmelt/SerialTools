# SerialTools 串口调试助手

<img src="Tauri2/src-tauri/icons/icon.png" width="96" alt="SerialTools 图标" align="right" />

一个基于 **Tauri 2 + Rust** 与 **React 19** 的桌面端串口 / 网络调试工具。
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
- 断帧规则：静默间隔断帧、起止标记断帧（可选是否包含边界字节），可同时启用。
- 发送预设（命名、勾选、批量发送）与最近 20 条发送历史，按会话持久化。

**日志**

- 虚拟滚动，长时间高波特率运行不卡顿；可配置缓冲行数上限。
- 暂停 / 恢复、自动跟随（上滚即暂停跟随）、清屏、正则搜索与全量高亮。
- 时间戳开关、不可见字符标签化（CR/LF/TAB…）、自动换行、字号缩放（`Ctrl+滚轮`）。
- 自动落盘：每次连接新建 `auto-*.log` 持续写入；「录制」另存独立文件，导出不受界面行数限制。
- 历史日志 / 录制文件可就地打开、删除、清空；RX / TX 字节统计。

**界面**

- 侧栏、左栏、右栏、分界线均可拖拽调宽，支持侧栏 / 右栏收起。
- 深色 / 浅色主题，全局快捷键可在设置中自定义。
- 关闭窗口时若仍有接口在连接/监听，会拦截并弹确认框。

## 技术栈

- **后端**：Rust + Tauri 2（`serialport`、`socket2`、`encoding_rs`）
- **前端**：React 19 + TypeScript + Vite，Radix UI 原语，Fluent UI System Icons
- **测试**：Rust 内置单元测试（环回自测）+ Node 原生运行 `.mts`

## 快速开始

### 直接运行

克隆后按下方步骤构建，产物为 `src-tauri/target/release/serialtools.exe`。

### 构建环境

- Node.js 22+
- Rust stable + Cargo
- MSVC 编译器 + Windows SDK（Tauri 在 Windows 上的编译依赖）

工具链路径不做硬编码，构建前按环境变量或现场探测确定（详见 [`AGENTS.md`](AGENTS.md)）。

```bash
# 1. 前端
cd Tauri2/ui-react
npm install --registry=https://mirrors.cloud.tencent.com/npm/
npm run build

# 2. 后端（需已初始化 MSVC 环境：vcvars64.bat 或手动设置 PATH/INCLUDE/LIB）
cd ../src-tauri
cargo build --release

# 3. 收集产物
cp target/release/serialtools.exe ../dist/serialtools.exe
```

> Rust 依赖走仓库内 `Tauri2/src-tauri/.cargo/config.toml` 配置的国内源；
> 腾讯 npm 镜像不提供 crates.io，二者不要混用。

首次运行需要系统已安装 **Microsoft Edge WebView2 运行时**，缺失时程序会弹窗引导下载。

## 项目结构

```
Tauri2/
  src-tauri/src/    Rust 后端，按领域分文件
    main.rs         入口：模块声明、Builder 装配、命令注册（无业务逻辑）
    state.rs        AppState / Session / 会话生命周期（共用内核）
    event.rs        后台线程 → 前端的事件出口
    io.rs           读线程、断帧推送、发送通道（共用内核）
    serial.rs       端口枚举、USB 芯片识别、打开串口
    net.rs          TCP 客户端 / 服务端 / UDP
    log.rs          落盘、录制、导出、历史文件
    config.rs       配置读写与启动装载
    codec.rs        发送编码
    window.rs       无边框标题栏命令、关闭拦截
    webview2.rs     WebView2 运行时检测（仅 Windows）
    tests.rs        环回自测（12 个用例，不启 Tauri）
  ui-react/         前端（React + Vite）；session.ts 为会话持久化纯逻辑
    src/components/ 侧栏、连接/收发面板、日志面板、历史页、标题栏、通用 UI
  tests/            Node 单元测试（*.mts，不经构建直接运行）
```

后端依赖方向单向：`main` → 领域模块（`serial` / `net` / `log` / `window` / `config`）→ 共用内核（`state` / `event` / `io`）。领域之间互不引用，跨领域能力下沉到内核。

## 测试

```bash
# 前端纯逻辑（Node 直接运行 TypeScript）
node --experimental-strip-types Tauri2/tests/framing-test.mts
node --experimental-strip-types Tauri2/tests/session-persist-test.mts
node --experimental-strip-types Tauri2/tests/virtual-test.mts

# 或
cd Tauri2/ui-react && npm test

# 后端（含 TCP / UDP 环回自测，需已初始化 MSVC 环境）
cd Tauri2/src-tauri && cargo test
```

## 数据与配置

| 内容 | 位置 |
|---|---|
| 配置 | `%APPDATA%\SerialTools\serialtools.json`（500ms 防抖写入，原子替换） |
| 自动日志 | `%APPDATA%\SerialTools\logs\auto-{时间}-{会话}.log` |
| 录制文件 | `%APPDATA%\SerialTools\records\record-{时间}-{会话}.log` |

日志与录制目录可在设置页修改。连接状态、暂停、定时发送等运行时状态不持久化，重启后回到初始值。

## 规划

未实现需求（日志级别着色、导出格式、自动重连、断帧可视化等）见 [`ROADMAP.md`](ROADMAP.md)。
