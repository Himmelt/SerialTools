# AGENTS.md

本仓库的构建、环境与协作规范。目标是**任何人 / 任何 Agent 都能按本文复现构建与测试**。
业务逻辑与功能说明不在此列。

## 项目结构

| 路径 | 说明 |
|---|---|
| `src-tauri/` | Rust 后端（Tauri v2），逻辑集中在 `src/main.rs` |
| `ui-react/` | 前端（React + Vite），源码在 `src/`；`session.ts` 为会话持久化纯逻辑 |
| `tools/` | Node 测试脚本（`*.mts`），不经构建直接运行 |
| `build.ps1` | 一键构建：前端 → cargo → 拷贝 exe |
| `dist/serialtools.exe` | 构建产物（已忽略，不入库） |

## 环境要求

- **Node.js 22+**
- **Rust stable + Cargo**
- **Visual Studio 2022 BuildTools**（MSVC 编译器 + Windows SDK）

本机参考路径（换机器时按实际修改 `build.ps1`）：

| 项 | 路径 |
|---|---|
| `CARGO_HOME` | `D:\tools\cargo` |
| `RUSTUP_HOME` | `D:\tools\rustup` |
| 共享 target | `D:\tools\cargo-target` |
| MSVC | `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207` |
| Windows SDK | `10.0.26100.0` |

> ⚠️ 本机的 VS 18 Community 是**精简安装**：没有 `vcvars64.bat`，也没有 MSVC 标准头文件目录。
> 直接编译会报 `LNK1104: 无法打开 msvcrt.lib` 或 `cl.exe` 找不到 `excpt.h`。
> 必须显式指向 BuildTools 的完整工具链（`build.ps1` 已设置 `PATH/INCLUDE/LIB`）。

## 国内镜像

| 生态 | 源 | 配置位置 |
|---|---|---|
| npm | 腾讯云 `https://mirrors.cloud.tencent.com/npm/` | `build.ps1` 的 `npm install` 参数 |
| cargo | rsproxy `sparse+https://rsproxy.cn/index/` | `src-tauri/.cargo/config.toml` |

> ⚠️ 腾讯镜像站**不提供 crates.io 索引与包**（实测 404），只有 npm 和 rustup。
> Rust 依赖请使用 rsproxy 或其他国内 crates 源。

## 构建

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force
.\build.ps1            # release
.\build.ps1 -Debug     # debug
```

- PowerShell 默认禁止 `npm.ps1`：脚本内使用 `npm.cmd`，或先放开执行策略。
- 产物：`dist/serialtools.exe`。
- 若主 exe 正被运行中的程序锁定，脚本会输出 `dist/serialtools-<时间戳>.exe` 并告警主文件已过期。
- 首次全量编译约 10 分钟；之后为增量编译。

## 测试

前端纯逻辑（Node 直接运行 TypeScript，无需构建）：

```bash
node --experimental-strip-types tools/framing-test.mts
node --experimental-strip-types tools/session-persist-test.mts
```

后端（需先具备 MSVC 环境，`build.ps1` 顶部的 `PATH/INCLUDE/LIB`）：

```powershell
cd src-tauri
cargo test
```

## 编码约定

- **纯逻辑与 UI 分离**：不依赖 React 的逻辑抽成独立模块（如 `session.ts`），以便 Node 直接单测。
- **持久化集中在 `session.ts`**：`makeSession` / `snapshotSessions` / `restoreSessions`。
  新增持久化字段时，需同时更新 `types.ts` 的 `Session` 与 `Settings.sessions`，并补 `session-persist-test.mts` 用例。
- **运行时状态不持久化**：连接状态、暂停、定时发送、日志行等恢复时重置为初始值。
- **配置落盘**：`%APPDATA%\SerialTools\serialtools.json`，500ms 防抖 + 退出前 `flushPersist`。
- **不提交构建产物**：`dist/`、`node_modules/`、`target/`、`gen/`、`.workbuddy/`、根目录 `*.exe` 已在 `.gitignore` 中。
- **提交信息**用中文，格式 `类型: 摘要`（如 `fix:` / `feat:` / `build:` / `refactor:`）。

## 常见问题

| 现象 | 原因 / 处理 |
|---|---|
| `npm.ps1 无法加载` | 执行策略限制；用 `npm.cmd` 或 `Set-ExecutionPolicy -Scope Process Bypass` |
| `LNK1104: msvcrt.lib` | MSVC 环境未初始化；用 `build.ps1`（已指向 BuildTools） |
| `excpt.h` 找不到 | VS 精简安装缺头文件；改用 BuildTools 完整工具链 |
| cargo 下载极慢 | 未配置国内源；确认 `src-tauri/.cargo/config.toml` 存在且指向 rsproxy |
| 构建成功但 exe 未更新 | 主 exe 被占用，产物落到时间戳副本；关闭运行中的程序后重跑 |
