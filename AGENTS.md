# AGENTS.md

本仓库的构建、环境与协作规范。目标是**可复现**：不写死任何本机路径，
一律按环境变量或现场探测决定。

## 项目结构

| 路径 | 说明 |
|---|---|
| `src-tauri/` | Rust 后端（Tauri v2），逻辑集中在 `src/main.rs` |
| `ui-react/` | 前端（React + Vite），源码在 `src/`；`session.ts` 为会话持久化纯逻辑 |
| `tests/` | Node 单元测试（`*.mts`），不经构建直接运行 |
| `tools/icons/` | 图标设计期辅助脚本（非运行时） |
| `dist/` | 构建产物（已忽略，不入库） |

## 环境与工具链

构建需要：Node.js 22+、Rust stable + Cargo、MSVC 编译器 + Windows SDK。

**不要假设安装路径，优先从环境变量解析：**

| 用途 | 优先读取 |
|---|---|
| Node / npm | `PATH` 中的 `node`、`npm`（PowerShell 下用 `npm.cmd`） |
| Cargo / Rust | `CARGO_HOME`、`RUSTUP_HOME`，或 `PATH` 中的 `cargo` |
| MSVC 工具链 | `VCINSTALLDIR`、`VSINSTALLDIR`，或 `vswhere` 的输出 |
| Windows SDK | `WindowsSdkDir` / `WindowsSdkVersion` |

**环境变量缺失时，按顺序处理：**

1. **在磁盘上探测**（不要直接报错）：
   - `Get-Command node,npm,cargo` 或 `where.exe cargo`
   - `vswhere.exe -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`
   - 在候选目录下查找 `vcvars64.bat`、`cl.exe`、`Windows Kits\10\Lib`
2. **仍找不到就询问用户**工具链的安装位置，不要自行猜测或写死路径。

> 注意：部分机器的 Visual Studio 可能是「精简安装」——有 MSVC 库但缺少
> `vcvars64.bat` 或标准头文件目录。若链接报 `LNK1104: 无法打开 msvcrt.lib`，
> 或 `cl.exe` 找不到 `excpt.h`，说明工具链不完整：应改用带完整 MSVC 组件的
> 安装（或 BuildTools），并在构建前显式设置 `PATH` / `INCLUDE` / `LIB`。

## 国内镜像

- **npm**：安装依赖时使用腾讯云镜像
  `npm install --registry=https://mirrors.cloud.tencent.com/npm/`，
  或在项目 / 用户级 `.npmrc` 中配置 `registry=`。
- **cargo**：仓库内已通过 `src-tauri/.cargo/config.toml` 指向 rsproxy 国内源。
- ⚠️ 腾讯镜像站**不提供 crates.io 索引与包**（实测 404），
  Rust 依赖必须使用 rsproxy 或其他国内 crates 源。

## 构建（按本机情况现场编写，不提交固定脚本）

本仓库**不维护**写死路径的构建脚本。构建时按以下步骤现场执行：

1. **解析工具链**：按上文的环境变量 / 探测规则，确定 `node`、`npm`、`cargo`、
   MSVC 与 Windows SDK 的位置。
2. **初始化 MSVC 环境**：若当前会话未初始化，调用 `vcvars64.bat`，或手动设置
   `PATH`、`INCLUDE`、`LIB`（指向 MSVC 的 `bin` / `include` / `lib` 与
   Windows SDK 的 `Include` / `Lib`）。
3. **构建前端**：在 `ui-react/` 执行
   - `npm install --registry=<国内镜像>`（首次）
   - `npm run build`（tsc 类型检查 + vite 打包）
4. **编译后端**：在 `src-tauri/` 执行 `cargo build --release`。
   首次全量较慢，之后为增量编译。
5. **收集产物**：把 `target/release/serialtools.exe` 复制到 `dist/serialtools.exe`。
   - `target` 可能被 `CARGO_TARGET_DIR` 重定向，用
     `cargo metadata --format-version 1` 查询实际目录。
   - 若目标 exe 正被运行，Windows 会锁定文件：此时输出带时间戳的副本并提示，
     不要静默失败。

> 这些步骤可以在一次会话里写成**临时**脚本执行，但不要把含本机绝对路径的
> 脚本提交进仓库。

## 测试

前端纯逻辑（Node 直接运行 TypeScript，无需构建）：

```bash
node --experimental-strip-types tests/framing-test.mts
node --experimental-strip-types tests/session-persist-test.mts
```

或在 `ui-react/` 下执行 `npm test`（已配置为运行上述两项）。

后端（需已初始化 MSVC 环境）：

```bash
cd src-tauri
cargo test
```

## 编码约定

- **纯逻辑与 UI 分离**：不依赖 React 的逻辑抽成独立模块（如 `session.ts`），
  便于 Node 直接单测。
- **持久化集中在 `session.ts`**：`makeSession` / `snapshotSessions` / `restoreSessions`。
  新增持久化字段时，同时更新 `types.ts` 的 `Session` 与 `Settings.sessions`，
  并补 `tests/session-persist-test.mts` 用例。
- **运行时状态不持久化**：连接状态、暂停、定时发送、日志行等恢复时重置为初始值。
- **配置落盘**：`%APPDATA%\SerialTools\serialtools.json`，500ms 防抖 + 退出前 flush。
- **不提交构建产物**：`dist/`、`node_modules/`、`target/`、`gen/`、`.workbuddy/`、
  根目录 `*.exe` 已在 `.gitignore` 中。
- **提交信息**用中文，格式 `类型: 摘要`（如 `fix:` / `feat:` / `build:` / `refactor:`）。

## 常见问题

| 现象 | 处理 |
|---|---|
| `npm.ps1 无法加载` | 执行策略限制；用 `npm.cmd` 或临时 `Set-ExecutionPolicy -Scope Process Bypass` |
| `LNK1104: msvcrt.lib` | MSVC 环境未初始化或工具链不完整；设置 `LIB` / `INCLUDE`，或改用完整 BuildTools |
| `excpt.h` 找不到 | VS 精简安装缺头文件；改用完整 MSVC 工具链 |
| cargo 下载极慢 | 确认 `src-tauri/.cargo/config.toml` 指向国内源 |
| 构建成功但 exe 未更新 | 主 exe 被运行中的程序占用；关闭后重试或使用时间戳副本 |
