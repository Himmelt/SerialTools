# AGENTS.md

本仓库由**一个共享内核 + 两个 GUI 壳**组成，根目录是一个 Cargo workspace：

| 目录 | 技术栈 | 定位 |
|---|---|---|
| `Core/` | 纯 Rust crate（`serialtools-core`） | 领域内核：零 UI 依赖，业务逻辑、存储、测试都在这里 |
| `GPUI/` | Rust + GPUI（Zed 的 GPU 加速 UI 框架） | GPUI 壳：只依赖 `Core`，负责界面与交互 |
| `Tauri2/` | Tauri v2 + React 19 + Vite | Tauri 壳：Rust 命令薄壳 + React 前端 |

同一套业务能力（串口 / TCP 客户端 / TCP 服务端 / UDP 多会话、收发编码、断帧规则、
日志落盘与录制、历史文件、配置持久化）只在 `Core/` 实现一份；两个壳只做呈现与平台适配。

## 协作原则

- **规范统一收在本文件**：公共约定 + `Core 规范` + 下方「Tauri2 规范」「GPUI 规范」；
  进入哪个目录工作，就按对应章节执行。
- **领域逻辑只写 Core**：连接、断帧、行组装、编码、HEX、搜索、原始日志（SQLite）/录制/导出/历史、
  配置读写与迁移、本机 IP、串口描述都在 `Core/`。壳里不再重写这些逻辑；壳只保留窗口、
  文件对话框、打开目录/URL、快捷键、剪贴板、渲染与事件桥。
- **新功能先落 Core**：纯逻辑下沉 `Core/` 并补 Rust 单测；两个壳只接事件/渲染。
  仅某个壳特有的 UI 交互留在对应壳里。
- **配置格式通用**：两个壳共用 `%APPDATA%\SerialTools\serialtools.json`，由 `Core` 统一读写与迁移。
  字段名 camelCase、新增字段必须可选且带默认值，用户可在两个版本间切换而不丢设置。
- **日志与录制统一**：两端共用 `Core` 的 SQLite 原始日志库（`logs/auto-*.db`、`records/record-*.db`），
  历史、导出、预览、录制暂停/继续都以 `Core` 为准。

## 通用约定

- **提交信息**用中文，格式 `类型: 摘要`（如 `fix:` / `feat:` / `build:` / `refactor:` / `docs:`）。
- **版本发行与 `CHANGELOG.md`**：当用户在 `main` 分支明确给出「发布 / 发行」等语义的指令时：
  - 从当前位置（`HEAD`）向前回溯到上一个发行版本 tag（`vX.Y.Z`；没有则回溯到仓库初始提交），
    梳理这期间的重点功能改动；
  - 将这些改动以条目形式更新到根目录 `CHANGELOG.md`，新版本段落放在最上方，标题格式固定为
    `## vX.Y.Z - YYYY-MM-DD`（版本号与即将发布的 tag 一致）；
  - 条目只写面向用户的功能、修复、体验改进与破坏性变更，不写琐碎重构和依赖升级；
  - CI 发布时从 tag 对应提交的 `CHANGELOG.md` 同名段落读取 Release 说明，找不到才回退为提交记录汇总。
- **提交前全仓版本一致性检查（AI Agent 必须执行）**：本仓库 100% 由 AI 开发，版本一致性由 AI 在**每次提交前**
  主动保证，CI 检查只是最后防线，不能拿来兜底：
  - 每次 `git commit` 前都必须先运行 `node Tools/check-version.mjs` 并通过，不通过不得提交；
  - 当本次提交包含版本号变更（即准备发布某个版本）时，提交前还必须运行
    `node Tools/check-version.mjs vX.Y.Z` 并通过（不通过不得提交、不得打 tag、不得推送）；
  - 所有版本声明必须一致：`Cargo.toml` 的 `[workspace.package].version`、`Core/Cargo.toml`、
    `GPUI/crates/app-gpui/Cargo.toml`、`Tauri2/src-tauri/Cargo.toml`（继承或显式）、
    `Tauri2/src-tauri/tauri.conf.json`、`Tauri2/ui-react/package.json`、
    `Tauri2/ui-react/package-lock.json` 的顶层 `version` 与 `packages[""].version`；
  - 界面显示的版本必须从包版本动态读取（Rust 用 `env!("CARGO_PKG_VERSION")`，前端用 `getVersion()`），
    禁止在源码里硬编码版本号；
  - 预期打 tag 的版本必须**严格大于**已有所有 `vX.Y.Z` 发布 tag：只能增加，不能重复发布、不能回退；
    已推送的 tag 不允许移动或强推；
  - 发布类指令（「发布 / 发行」）中，版本号变更、`CHANGELOG.md` 新版本段落应在同一次提交里准备好，
    提交前完成上述两项检查后，再创建并推送 tag；
  - CI 的 `verify-version` 任务会在代码同步、构建和发布之前再次强制检查，仅作为漏检时的最后拦截手段。
- **不提交构建产物**：`target/`、`gen/`、`dist/`、`node_modules/`、根目录 `*.exe` 已在 `.gitignore` 中。
- **不写死本机路径**：构建脚本按环境变量或现场探测决定工具链位置，不提交含绝对路径的脚本。
- **工具链**：Node.js 22+、Rust stable + Cargo（GPUI 要求 Rust 1.100+）、MSVC + Windows SDK。
- **国内镜像**：npm 用腾讯云镜像；cargo 用仓库根目录 `.cargo/config.toml` 指向 rsproxy
  （腾讯镜像站不提供 crates.io 索引）。

## 目录结构

```
SerialTools/
├── Cargo.toml       # 根 workspace：Core + GPUI 壳 + Tauri 壳
├── Cargo.lock
├── Tools/           # 构建与校验脚本：build.ps1 / check-version.mjs
├── .cargo/config.toml  # 全仓库共用 rsproxy 国内源
├── AGENTS.md        # 唯一 agent 规范（本文件）
├── README.md        # 项目说明
├── ROADMAP.md       # 未完成需求与已完成清单
├── dist/            # 统一构建产物（已忽略）：serialtools-tauri.exe / serialtools-gpui.exe
├── Core/            # 共享内核 serialtools-core（零 UI 依赖，契约文件在 src/{types,event,registry}.rs）
├── GPUI/            # GPUI 壳：crates/app-gpui + assets
└── Tauri2/          # Tauri 壳（Rust 薄命令壳 + React 前端）
    ├── src-tauri/   # 只做命令包装、窗口、对话框、事件桥
    ├── ui-react/    # React 前端
    └── tests/       # Node 单测（UI 纯逻辑 + 布局一致性）
```

## Tauri2 规范

本仓库的构建、环境与协作规范。目标是**可复现**：不写死任何本机路径，
一律按环境变量或现场探测决定。

### 项目结构

| 路径 | 说明 |
|---|---|
| `Core/` | 共享内核 `serialtools-core`（串口 / 网络 / 断帧 / 行组装 / 编码 / HEX / 搜索 / 配置 / SQLite 原始日志与录制 / 历史） |
| `Tauri2/src-tauri/` | Tauri 薄壳：命令包装、事件桥、窗口、对话框、打开目录/URL，详见下方「后端模块」 |
| `Tauri2/ui-react/` | 前端（React + Vite），只做 UI；`session.ts` 保留 UI 侧会话快照的序列化/恢复（与 Core 的 `SessionSnapshot` 契约一致） |
| `Tauri2/tests/` | Node 单元测试（`*.mts`），不经构建直接运行 |
| `dist/`（根目录） | 统一构建产物（已忽略，不入库）：`serialtools-tauri.exe` / `serialtools-gpui.exe` |

### 环境与工具链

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

### 国内镜像

- **npm**：安装依赖时使用腾讯云镜像
  `npm install --registry=https://mirrors.cloud.tencent.com/npm/`，
  或在项目 / 用户级 `.npmrc` 中配置 `registry=`。
- **cargo**：仓库根目录 `.cargo/config.toml` 已指向 rsproxy 国内源（全 workspace 共用）。
- ⚠️ 腾讯镜像站**不提供 crates.io 索引与包**（实测 404），
  Rust 依赖必须使用 rsproxy 或其他国内 crates 源。

### 构建（按本机情况现场编写，不提交固定脚本）

本仓库**不维护**写死路径的构建脚本。构建时按以下步骤现场执行：

1. **解析工具链**：按上文的环境变量 / 探测规则，确定 `node`、`npm`、`cargo`、
   MSVC 与 Windows SDK 的位置。
2. **初始化 MSVC 环境**：若当前会话未初始化，调用 `vcvars64.bat`，或手动设置
   `PATH`、`INCLUDE`、`LIB`（指向 MSVC 的 `bin` / `include` / `lib` 与
   Windows SDK 的 `Include` / `Lib`）。
3. **构建前端**：在 `ui-react/` 执行
   - `npm install --registry=<国内镜像>`（首次）
   - `npm run build`（tsc 类型检查 + vite 打包）
4. **编译后端**：在仓库根目录（或 `Tauri2/src-tauri/`）执行
   `cargo build -p serialtools --release`（根目录是 workspace，`-p` 只编 Tauri 壳与 Core）。
   首次全量较慢，之后为增量编译。
5. **收集产物**：把 workspace 的 `target/release/serialtools.exe` 复制到
   `dist/serialtools-tauri.exe`（统一构建脚本见 `Tools/build.ps1`：`.\Tools\build.ps1 -App tauri [-Release]`）。
   - `target` 可能被 `CARGO_TARGET_DIR` 重定向，用
     `cargo metadata --format-version 1` 查询实际目录。
   - 若目标 exe 正被运行，Windows 会锁定文件：此时输出带时间戳的副本并提示，
     不要静默失败。

> 这些步骤可以在一次会话里写成**临时**脚本执行，但不要把含本机绝对路径的
> 脚本提交进仓库。

### 测试

领域逻辑（连接 / 断帧 / 日志 / 配置 / 编码 / 搜索等）的单测在 `Core/`，两端共用：

```bash
# 在仓库根目录（需已初始化 MSVC 环境；Linux 开发机先装 libudev-dev）
cargo test -p serialtools-core
```

前端纯逻辑（Node 直接运行 TypeScript，无需构建；只剩 UI 侧逻辑与布局一致性）：

```bash
cd Tauri2/ui-react && npm test
# = tests/layout-test.mts / layout-parity-test.mts / local-ip-test.mts /
#   session-persist-test.mts / virtual-test.mts / seconds-test.mts
```

Tauri 壳自身的 Rust 测试（只剩 webview2 平台相关，需 Windows）：

```bash
cargo test -p serialtools
```

### 图标资产（按需处理，不常驻脚本）

图标不是每次构建都需要，仓库**只保留成品，不保留生成脚本**。
需要改图标时，按下面的方法临时处理即可。

#### 应用图标（exe / 任务栏）

- 唯一设计源：`src-tauri/icons/icon.svg`。改图标只改这个 SVG，不要手工编辑位图。
- 生成流程：
  1. 对每个目标尺寸**按矢量重新渲染**（不要从大图缩放，否则小尺寸会糊）：
     常用 16 / 20 / 24 / 32 / 40 / 48 / 64 / 96 / 128 / 256 / 512。
  2. 打包 ICO：≤48px 用 32 位 BMP，更大尺寸用 PNG（兼容性与压缩率的折中）。
  3. 产出 Tauri 需要的 `icon.ico`、`32x32.png`、`128x128.png`、`128x128@2x.png`、`icon.png`。
- 设计要点：16px 任务栏尺寸下线条必须清晰；渐变与主题强调色同族，避免纯平色。

#### 界面图标（Office 365 / Fluent UI）

侧栏等界面图标来自微软开源图标库 **Fluent UI System Icons**（Office 365 同款，MIT 许可）。

- 来源：npm 包 `@fluentui/svg-icons`，
  上游 <https://github.com/microsoft/fluentui-system-icons>。
- 获取（二选一）：
  - 安装依赖后，直接从 `node_modules/@fluentui/svg-icons/icons/` 取；
  - 不想装依赖时：`npm pack @fluentui/svg-icons@<版本>` 解压，
    图标在 `package/icons/*.svg`。
- 使用：
  1. 选 `*_24_regular.svg`（24px 常规线宽，与侧栏风格一致）。
  2. 把 SVG 里的 `<path d="...">` 内联到 `ui-react/src/components/icons.tsx`。
  3. 原文件通常是 `fill="#212121"`，内联时统一改为 `fill="currentColor"`，
     让图标跟随主题与选中态颜色。
- 建议固定版本，避免不同版本线宽不一致。

> 注意：Fluent UI System Icons 里的 `filter_*` 是三条横线，不是漏斗。
> 需要漏斗时用同一套 Office 图标的 Segoe MDL2 版本
> （`@fluentui/react-icons-mdl2` 的 `FilterIcon`，viewBox `0 0 2048 2048`），内联到组件中。

### 后端模块

`Tauri2/src-tauri/src/` 只是**薄壳**：领域逻辑全部在 `Core/src/`（串口 / 网络 / 收发 /
断帧 / 行组装 / 编码 / 原始日志 SQLite / 录制 / 导出 / 历史 / 配置 / 本机 IP / 串口描述）。
Tauri 壳只保留命令包装、事件桥、窗口与系统集成：

| 文件 | 职责 |
|---|---|
| `main.rs` | 仅装配：模块声明、创建 `Arc<Registry>`、Builder、命令注册；不写业务逻辑 |
| `conn.rs` | 连接与发送命令：`list_ports` / `list_local_ips` / `open_serial` / `open_net` / `close_conn` / `drop_session` / `get_status` / `set_recv_options` / `clear_session` / `send_item`（参数转换 + 调 Core） |
| `state.rs` | 外壳小工具：时间戳、SYS/TX 行构造 |
| `event.rs` | 事件桥：`Notifier`（`CoreEvent`）→ Tauri 事件；RX 原始记录写入 Core 原始日志库；连接事件附带的 SYS 行在这里生成 |
| `log.rs` | 原始日志 / 录制 / 导出 / 历史 / 系统文件操作命令（全部委托 Core 的 `raw_*`、`history_*`、`export_raw_db`） |
| `config.rs` | `get_config` / `save_config` / `pick_dir`（读写与迁移由 Core 负责） |
| `window.rs` | 无边框标题栏命令、关闭拦截（打开连接数取自 `Registry::open_count`） |
| `webview2.rs` | WebView2 运行时检测（`#[cfg(windows)]`，含区域 URL 测试） |

新增功能时的落位规则：

- **先判断是否领域逻辑**：连接、收发、断帧、编码、存储、导出、配置等一律加到 `Core/`，
  并补 Core 单测；Tauri 与 GPUI 两个壳自动共享。壳里只加平台/交互命令。
- 新命令写在 `Tauri2/src-tauri/src/` 的对应文件里（`pub` + `#[tauri::command]`），
  在 `main.rs` 的 `generate_handler!` 里用全路径注册。
- 前端事件统一由 `event.rs` 投递（`core-rx` / `conn-opened` / `conn-waiting` /
  `conn-closed` / `toast-msg`）；行内容由 Core 组装成 `LogLine`，前端只负责显示与裁剪。
- 测试：领域测试放 `Core/src/tests.rs`（及模块内 `#[cfg(test)]`）；Tauri 壳只留平台相关测试，
  不要再把 Core 的环回自测复制一份。

### 编码约定

- **断帧规则三条**（每端共用 `Core/src/types.rs` / `frame.rs` / `lines.rs` 一份实现）：
  空闲（默认开，20 ms，静默收帧）、间隔（默认关，50 ms，从帧首字节起算的固定窗口强制收帧）、
  自定义（默认关，起止标记）。时间规则在新字节到来**之前**结算；定时器到点按触发的规则收尾。
  旧配置的 `gap` / `delimiter` 由 Core 的 `FrameConfig`/`SessionSnapshot` 反序列化迁移，
  Tauri 前端 `session.ts` 的 `makeSession` 也做同样的 UI 侧迁移（两者由测试守住）。
  改字段只改 `Core/` 并在两端的契约测试里补齐。
- **前端只消费 Core 组装好的行**：断帧、解码、HEX、发送编码/换行/结尾、TX/SYS 行编号与原始日志落盘
  全部在 Core（或 Tauri 薄壳的对应命令）里完成；前端不做字节分帧、不直接写日志文件。
  收到的 `core-rx` 批次只按行 id 覆盖续写行并裁剪到 `logMaxLines`。
- **纯逻辑与 UI 分离**：不依赖 React 的逻辑抽成独立模块（如 `session.ts`、`net.ts`、`virtual.ts`），
  便于 Node 直接单测；领域逻辑则一律放 `Core/`。
- **卡片只有一种**（`app.css` 的 `.card, .side`）：
  - 卡片 = 外框（底色 / 圆角 / 描边 / 阴影）+ 左上角一个标题（`.card-h h4`）
    + 标题下的内容。**内容卡片不管**：表单、列表、条目都各排各的。
  - 内边距统一 **8px**（令牌 `--card-pad` ≡ GPUI 的 `CARD_PADDING`），
    卡内行距统一 `var(--row-gap)`，**没有「零内边距卡片」这个变体**：
    需要贴边的列表就用卡片内边距 + 自己排版，不要另起一个 padding 变体。
  - 描边**始终占 1px**：关闭「卡片描边」时 `--card-border` 仍是
    `1px solid transparent`（内容不会差 1px）。
  - 侧栏（`.side`）也是同一种卡片：标题「接口」+ 会话列表 + 新增按钮 + 历史 / 设置；
    列表容器**不再自带内边距**，行距 2px，会话行高 30px；收起态只留图标、标题一起隐藏。
  - 右栏两张卡（预设 / 历史）用标准 `.card-h`（标题 + 右上角操作按钮），
    旧的 `.rhead` / `.rbody` 自带内边距那套已删除。
  - 与 GPUI 的 `components::card.rs` 等价，改一边要同步另一边；
    两端的尺寸一致性由 `tests/layout-parity-test.mts` 守着。
- **区域容器只是壳子**：四栏（侧栏 / 配置区 / 收发区 / 右栏）没有内边距、
  没有外观，里面放卡片或面板。间距由卡片和面板决定。
  - 收发区的日志区（`.logs`）与发送框是**面板**，不是卡片（不套卡片外观）。
- **各栏最小宽度是固定常量**（`ui-react/src/types.ts` 的 `PANE`）：
  侧栏 140 / 配置栏 270 / 收发区 260 / 右栏 200。
  - 拖动分界线时按 `PANE` 夹紧；CSS 里还有一道 `--side-min` / `--left-min` /
    `--mid-min` / `--right-min` 兜底（`styles/tokens.css`），两处要同步改。
  - **上限没有常量**：由「窗口剩余空间减掉其它栏与中间栏最小宽」动态算出
    （`App.tsx` 的 `max = avail - others - midMin`），窗口越窄上限越小。
  - 与 GPUI 的 `serialtools_core::types::pane` 等价，改一边要同步另一边；
    两端一致性由 `tests/layout-parity-test.mts` 守着。
- **表单标签列宽按本组最长标签算**（`ui-react/src/layout.ts` 的 `labelWidth`）：
  `.row` / `.row.two` 的标签列宽由所在分组用 `--lbl-w` / `--lbl-w2` 给出
  （长度 = 最长标签宽度 + 8px 间距，`em` 相对 `.row` 的字号）。
  - 同一组（同一卡片 / 同一栏）共用一个宽度，控件左边才能对齐；
    各行各算各的会让控件参差不齐。
  - 宽度只按最长标签算，短标签（端口、校验…）后面不再留一大片空白，
    控件左边因此能向左靠拢、拿到更多宽度。
  - 文字宽度用估算（CJK 按 1 个字宽、ASCII 按 0.55 个字宽），不去量真实排版。
  - 两列行（数据位 / 校验）左右两栏的标签宽度可以不同，各算各的。
  - 与 GPUI 的 `widgets::label_width` 等价，改一边要同步另一边。
- **「本地 IP」用下拉，不用输入框**：候选来自后端命令 `list_local_ips`
  （Tauri 薄壳包装 `serialtools_core::local_ips()`，由 Core 用 `if-addrs` 枚举本机网卡），第一项固定是「自动」。
  - Radix 的 `Select.Item` 不接受空字符串取值，「自动」用哨兵值 `__auto__`
    （`ui-react/src/net.ts` 的 `AUTO_IP_VALUE`），写回配置时换回空串。
  - 切到网络页时取一次地址列表（`ConnCard` 里的 `useEffect`）。
  - 候选里要保留当前值：配置来自别的机器 / 网卡被拔掉时，下拉里找不到当前值会显示成空。
  - 过滤掉 0.0.0.0 / ::、广播地址、IPv6 链路本地（fe80::/10，带 zone id 解析不了）
    与 169.254.0.0/16 自动地址。
  - 两端共用 `serialtools_core::local_ips()`（`Core/src/local_ip.rs`），只改 Core。
- **串口列表要带设备描述**（`serialtools_core::Registry::list_ports`，实现在 `Core/src/serial.rs`）：
  - `serialport` 只认得出 **USB** 串口（给 VID/PID 与产品名）；虚拟串口、
    FTDI 的 `FTDIBUS` 口这类设备它一律报 `Unknown`，描述会是空的。
  - 设备友好名称用 SetupAPI 查（`Core/src/win_ports.rs`）：枚举 Ports（COM & LPT）类，
    取 `SPDRP_FRIENDLYNAME`（设备管理器里那一串，如「HHD Software Bridged Serial Port (COM1)」），
    去掉尾部「 (COMx)」后与口名对应。
  - 友好名称里带口名，**显示前必须去掉尾部「 (COMx)」**，
    否则会变成「COM4 (USB-SERIAL CH340 (COM4))」这种重复。
  - **展开的列表里**是「COM1」+ 灰色友好名，**选中后触发框里只有「COM1」**：
    灰色说明放在 `SelectPrimitive.ItemText` 外面（Radix 只把 `ItemText` 的内容复制进触发框），
    样式是 `.select-item .opt-sub`（`--dim`）。
  - `win_ports.rs` 只有 `Core/` 一份（Tauri 壳已删除重复拷贝），`tests/layout-parity-test.mts`
    守着它仍在且带 `strip_port_suffix`。
- **接收卡分四行**：前三行「开关 + 字段」左右成对，第四行「自定义断帧」独占整行。
  - 行一 `HEX 显示` + 编码，行二 `空闲断帧` + 超时，行三 `间隔断帧` + 间隔，
    行四 `自定义断帧`（没有配对的字段）。
  - 前三行每行**各占一半**（`.recv-row` 的 `1fr 1fr`）：左边开关、右边字段正好对齐同一行。
  - 第四行 `.recv-row.full` 独占整行，开关靠**整行右端**对齐（`align="end"`）。
  - 三个字段的标签只有两字：四字标签（空闲超时 / 间隔窗口）会把数值框挤到没法用。
  - **说明文字一律不写在界面上**：改用悬浮气泡（原生 `title=` 属性）。
    带数值含义的说明写在气泡里，数值随设置变化。
  - 与 GPUI 的 `recv_card` 四行布局等价，改一边要同步另一边。
- **「自定义断帧」的配置收在弹窗里**：接收卡第四行只留开关，开关**前面**一个铅笔按钮。
  - 铅笔按钮走 `Switch` 的 `extra` 插槽（渲染成 `.sw-extra`），
    `.sw.end .sw-extra { margin-left: auto }` 把「铅笔 + 开关」整组推到行右端。
  - 点铅笔弹出 `components/ui.tsx` 的通用表单弹窗 `FormDialog`
    （Radix 只允许在 `ui.tsx` 里用，页面组件只提供内容），
    弹窗里是起始标记 / 结束标记 / 边界字节三项；接收卡正文里不再出现这三项。
  - 与 GPUI 的 `switch_row_cfg_end_extra` + `render_custom_framing_dialog` 等价，
    改一边要同步另一边。
- **开关按所在位置分两种排布**：
  - **右对齐（`.sw.end`，组件上加 `align="end"`）**：标签靠左、开关推到**本行右端**。
    连接 / 接收 / 发送三张卡里的开关一律用这种：行是左右两半分栏时，
    开关对齐到**各自那一半的右边缘**，不是整张卡片的右边缘。
    实现是 `justify-content: space-between` + 标签回到自然宽度（`.sw.end .lbl { width: auto }`）。
  - **紧跟标签（`.sw`）**：标签在左、开关紧跟其后；同组开关共用一个标签宽度
    （`--sw-lbl`，`layout.ts` 的 `swLabelWidth` = 最长标签 + 10px），开关才会排在同一个位置：
    设置页的「细节」「录制行为」、右栏预设表单。
  - 左栏三张卡里不要再用 `--sw-lbl` 给开关定宽：定宽标签会把开关顶偏，右对齐后用不上。
  - 与 GPUI 的 `switch_row_cfg_end`（右对齐）/ `switch_row_cfg`（紧跟标签）等价，改一边要同步另一边。
- **时间输入框用 `NumberField`**（单位在框内右侧，没有左右 ± 按钮）：
  接收卡的超时 / 间隔、发送卡的循环间隔都用它；上下方向键仍可增减。
  端口类输入仍用 `Stepper`（要 ± 按钮）。
- **日志与录制对齐 Core 的 SQLite 原始日志库**：
  - 每次连接由后端打开 `logs/auto-{时间}-{会话}.db`；RX/TX/SYS 原始记录都写进该库；
    `core-rx` 只负责把 Core 组装好的 `LogLine` 投递给界面。
  - 录制是 `records/record-{时间}-{会话}.db`，按区间从自动日志补帧物化；
    支持暂停 / 继续（`log_record_pause` / `log_record_resume`），停止时后台物化并 toast 条数。
  - 打开日志 / 历史、导出、历史列表全部走 Core 的 `export_raw_db` / `history_*`；
    导出选项弹窗（文本/HEX、编码、时间戳、方向标签、SYS）与 GPUI 对齐。
  - 历史页只识别 `.db` 原始日志库（不再读写旧 `.log` 文本）。
- **持久化集中在 `session.ts`（UI 侧会话快照）**：`makeSession` / `snapshotSessions` / `restoreSessions`，
  与 Core 的 `SessionSnapshot` 契约一致。新增持久化字段时，同时更新 `types.ts` 的 `Session` 与
  `Settings.sessions`、`Core/src/types.rs`，并补 `tests/session-persist-test.mts` 与 Core 兼容性用例。
- **运行时状态不持久化**：连接状态、暂停、定时发送、录制暂停、日志行等恢复时重置为初始值。
- **配置落盘**：`%APPDATA%\SerialTools\serialtools.json`，由 Core 统一读写（500ms 防抖 + 退出前 flush）。
- **不提交构建产物**：`dist/`、`node_modules/`、`target/`、`gen/`、`.workbuddy/`、
  根目录 `*.exe` 已在 `.gitignore` 中。
- **提交信息**用中文，格式 `类型: 摘要`（如 `fix:` / `feat:` / `build:` / `refactor:`）。

### 常见问题

| 现象 | 处理 |
|---|---|
| `npm.ps1 无法加载` | 执行策略限制；用 `npm.cmd` 或临时 `Set-ExecutionPolicy -Scope Process Bypass` |
| `LNK1104: msvcrt.lib` | MSVC 环境未初始化或工具链不完整；设置 `LIB` / `INCLUDE`，或改用完整 BuildTools |
| `excpt.h` 找不到 | VS 精简安装缺头文件；改用完整 MSVC 工具链 |
| cargo 下载极慢 | 确认仓库根目录 `.cargo/config.toml` 指向 rsproxy 国内源 |
| 构建成功但 exe 未更新 | 主 exe 被运行中的程序占用；关闭后重试或使用时间戳副本 |
| 重命名输入框「点外面就提交」 | 浏览器里靠 `onBlur` 即可：GPUI 没有 blur 语义，那边要自己在输入框容器上兜。**拖选文本到框外松手不会触发 blur**，所以 React 侧天然不会误提交，GPUI 侧需要额外区分「点击外面」与「框内拖选到外面松手」 |

## GPUI 规范

SerialTools 的 GPUI 壳：纯 Rust 单进程，**零 WebView 依赖**。领域逻辑来自共享的
`Core/`（`serialtools-core`），`Tauri2/` 是功能等价、共用同一个 Core 的另一个壳。

### 项目结构

```
SerialTools/
├── Cargo.toml              # 根 workspace：Core + GPUI 壳 + Tauri 壳；release 用 opt-level="s" + lto + strip
├── .cargo/config.toml      # rsproxy 国内源（全仓库共用）
├── Core/                   # 领域逻辑，**零 UI 依赖**（不得引入 gpui / tauri）
│   ├── src/types.rs        # 数据模型（契约，不可改签名）
│   ├── src/event.rs        # CoreEvent / Notifier / RxBatch（契约，不可改签名）
│   ├── src/registry.rs     # Registry 公开 API 面（契约，不可改签名）
│   └── src/{serial,net,io,frame,lines,rawlog,logfile,config,codec,state,hex,search,local_ip,win_ports}.rs
├── Tools/build.ps1         # 统一构建脚本（-App all|tauri|gpui、-Release），产物落根目录 dist\
├── dist/                   # 统一产物（忽略）：serialtools-tauri.exe / serialtools-gpui.exe
└── GPUI/                   # GPUI 壳
    └── crates/app-gpui/    # 只依赖 serialtools-core
        ├── assets/fluent/  # 与 Tauri2 同一批 Fluent / Office SVG 图标
        ├── src/main.rs     # 装配入口
        ├── src/icons.rs    # 图标入口：内嵌 SVG + 显式着色
        ├── src/window.rs   # AppShell、无边框窗口、关闭拦截、快捷键
        ├── src/title_bar.rs# 自绘标题栏
        ├── src/layout.rs   # 三栏布局 + LayoutHost 槽位
        ├── src/model.rs    # AppModel 状态中心（会话 / 发送 / 配置 / 录制）
        ├── src/theme.rs    # 设计令牌 + 主题应用
        ├── src/components/ # 基础组件封装（button/card/input/select/switch）
        └── src/views/      # 六个区域 + 日志缓冲/收件箱/过滤表 + 设置页控件状态 + 纯函数 util
```

依赖方向单向：`app-gpui → Core`、`serialtools(tauri) → Core`。Core 不感知任何外壳。

### 构建

工具链：Rust stable（**1.100+**；`gpui-pre` 0.3.16 用到 `trim_prefix` / `drop_guard`，
1.95 实测编译失败）、MSVC、Windows SDK。
渲染后端是 Direct3D 11（feature level 11.0）。

**日常构建走统一脚本 `Tools/build.ps1`**（自动探测装配 MSVC 环境，产物统一复制到根目录 `dist\`）：

```powershell
# 在仓库根目录
.\Tools\build.ps1 -App gpui            # 只构建 GPUI 壳（debug）
.\Tools\build.ps1 -App gpui -Release   # 发布
.\Tools\build.ps1 -App tauri           # 只构建 Tauri 壳（会先 npm run build 前端）
.\Tools\build.ps1 -Release             # 两端都构建（-App 默认 all）
```

**AI 修改代码后的必做流程**：代码修改完成后，先运行编译/类型检查（`cargo check`、前端 `npm run typecheck`），
通过后**必须执行 `.\Tools\build.ps1 -Release` 完成实际构建**，确保 `dist\serialtools-gpui.exe` 与
`dist\serialtools-tauri.exe` 已更新；不能只 `cargo check` 而不 build（`cargo check` 不会产出可执行文件）。

产物（交付物，`dist/` 已被 `.gitignore` 忽略）：

- `dist\serialtools-gpui.exe`
- `dist\serialtools-tauri.exe`

若目标正被运行中的实例占用，脚本会把旧文件改名成 `serialtools-gpui.<时间>.bak.exe` /
`serialtools-tauri.<时间>.bak.exe` 再复制，不会中断正在运行的窗口（`.bak.exe` 可在关闭旧窗口后手动删除）。
中间产物仍在 cargo 的 target 目录（可能是 `CARGO_TARGET_DIR` 或全局配置重定向的位置），
脚本用 `cargo metadata` 查真实路径，不假设位置。

需要手工跑 cargo 时，先装配 MSVC 环境（位置按本机探测，不要抄固定路径；
`vswhere` 找安装根，`vcvars64.bat` 一次导出全部变量）：

```powershell
# 1) 找 VS 安装根（有 Microsoft.VisualStudio.Component.VC.Tools.x86.x64 的实例）
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
# 2) 用 vcvars64 初始化 PATH / INCLUDE / LIB，并导入当前会话
cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && set" |
    ForEach-Object { if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path ("env:" + $matches[1]) -Value $matches[2] } }

# 仓库根目录（workspace）
cargo build -p serialtools-gpui             # debug
cargo build -p serialtools-gpui --release   # 发布
cargo test -p serialtools-core              # Core 单测（两端共用）
cargo test -p serialtools-gpui              # GPUI 壳测试
# 全 workspace 一起测（含 Tauri 壳，Windows 上可用）
cargo test --workspace
```

本机实测过两套组合：VS 18 + MSVC 14.52 + SDK 10.0.22621、VS 2022 BuildTools + MSVC 14.44 +
SDK 10.0.26100；只抄 `INCLUDE`/`LIB` 容易漏目录，走 `vcvars64.bat` 最稳。

### 编码约定

- **契约文件不动签名**：`Core/src/{types,event,registry}.rs` 的公开签名是两个壳与领域之间的约定，
  改它要同步改两个壳。领域模块只填实现。
- **配置格式冻结**：`%APPDATA%\SerialTools\serialtools.json`，由 Core 统一读写，两个壳共用。
  字段名 camelCase、全部 `#[serde(default)]`、枚举取值与 TS 侧一致。
  改动后跑 `Core/src/types.rs` 里的兼容性测试，并同步更新 Tauri 前端 `types.ts` / `session.ts`。
- **高频数据不逐条 notify**：数据面走 `LogInbox`（16 ms 合并窗口），
  攒批后单次 `cx.notify()`。串口满速可达 10k 行/秒，逐条通知会打满帧预算。
- **续写行按 id 覆盖**：core 对同一帧补全时会用**同一 `id` 重发整行**，
  外壳必须按 id 覆盖，不能追加。
- **虚拟列表的尺寸表**：`v_virtual_list` 需要 `Rc<Vec<Size<Pixels>>>`。
  30 万行时每帧重建代价很高——用增量维护，行数与度量都不变时保持同一个 `Rc` 指针
  （命中元素状态的 `ptr_eq`，避免 O(n) 前缀和重建）。
- **滚动位置取整**：小数偏移会让文字按亚像素相位重栅格化，造成行级抖动
  （Tauri2 的 `1a271b2` 修的就是这个，别把它带回来）。
- **日志行按首行对齐**：时间戳 / 方向标签的高与正文首行一致、垂直居中（`items_start`），
  不要用 `items_baseline`——`LogLine::text` 里可能带 `\r\n`（关闭断帧时一条记录累积多行），
  基线对齐会把时间戳推到整段文本的末行甚至行外。行高估算同理要按 `\n` 分段（`hard_line_metrics`）。
- **日志选区用缓冲坐标，不是屏幕坐标**：`views/log_selection.rs` 的两个端点存
  「显示行号 + 行内显示文本的字节列」，滚动 / 头部裁剪 / 续写都不会让它失效
  （裁头时 `on_evict` 上移行号，整段被裁掉才作废）。命中测试与行高估算同源
  （`char_em` 估算字符宽，`pos_at` / `pos_in_text` 纯函数可单测），
  行内上色叠到搜索高亮上时必须**有序且不重叠**（`overlay_selection`）。
  时间戳与方向标签不属于选区，复制天然被排除。
- **字体走主题**：日志等宽字体用 `theme::mono_family(cx)`，不硬编码字体名。
  Windows 的 DirectWrite 回退只查系统字体集合，内嵌字体作 fallback 命不中。
- **图标用 `icons` 模块**：`svg().data(...)` 只在**自身** `text_color` 有值时绘制，
  颜色不会从父元素继承——每个图标都要在调用处显式着色（见 `views/sidebar.rs`）。
  图标 SVG 与 `Tauri2/ui-react/src/components/{icons,TitleBar}.tsx` 同源，改一边要同步另一边。
  **图标要跟随按钮的悬停态变色**时用 `group_hover`：按钮 `.group(id)` 当锚点，
  图标 `group_hover(id, |s| s.text_color(...))` 订阅同一分组。
  分组名必须用按钮自己的唯一 `id`——同名分组在 GPUI 里只保留最后一个（`GroupHitboxes::get` 取 `last()`）。
- **标题栏与 Tauri2 对齐**：`src/title_bar.rs` 的高度（48px）、左侧留白（14px）、
  工具按钮宽（34px）、窗口控制按钮宽（46px）、按钮间距（12px）、分隔线（1×20）、
  图标、悬停 / 选中配色，逐条对应 `Tauri2/ui-react/src/styles/app.css` 的
  `.titlebar` / `.tb-btn` / `.logo` / `.tb-sep` 规则，改一边要同步另一边。
  - **标题栏高度用本文件的 `title_bar::TITLE_BAR_HEIGHT`**，不要用
    `gpui_kit::component::TITLE_BAR_HEIGHT`（那是组件库自己的 34px）。
  - **按钮高度是 40px 而不是 48px**：对应 CSS 的 `padding: 4px 0` + `background-clip: content-box`，
    悬浮底色只画在内容区，上下留白，不盖住标题栏下方的分割线。
  - **选中态用强调色**（`.tb-btn.on { color: var(--accent) }`），默认态是次要色 `--dim`，
    悬浮时正文色 `--text`；窗口控制按钮默认也是次要色，关闭按钮悬浮底色写死 `#e81123`。
  - **还原图标要三层叠放**：Tauri2 靠 `fill="var(--panel)"` 遮住两个方框的交叉线，
    GPUI 的 `svg()` 只渲染单色 alpha 遮罩，做不到双色遮挡，
    所以拆成「后框描边 → 前框用面板色实心 → 前框描边」三个 SVG 绝对定位叠放。
  - **logo 的青色圆点单独画**：SVG 是单色遮罩，青色圆点用绝对定位的 div 补
    （圆心在 22px 标记内的 (18.74, 2.57)，直径 3.44px）。
- **下拉框自己画（`components/select.rs`）**：没有用 gpui-component 的 `Select`——
  框架的弹层固定左对齐、宽度只取触发器宽度，而本应用要求「默认与下拉框一样宽；
  内容更长时按最长内容展开；默认与下拉框右对齐（超出的部分往左展开），
  左侧放不下才左对齐、往右展开」，所以触发器与弹层都自己画。
  - 弹层用 `gpui_kit::base::Positioner::side(bounds)` 定位：`Align::End` = 与下拉框
    右对齐（往左展开）、`Align::Start` = 左对齐（往右展开）；方向由纯函数
    `menu_align()` 决定（可单测，改规则先改它）。
  - 菜单宽度 = max(下拉框宽度, 最长选项文字宽度 + 44px 内边距)；文字宽度用
    `window.text_system().shape_line()` 量，**只在选项变化时重量**（每帧量会拖慢渲染）。
  - **空列表要画空状态**（`IconName::Inbox`，28px、上下 24px 留白、次要色 60% 透明度，
    与 gpui-component 原来的 `Select` 一致），否则弹层只剩一条扁扁的边。
    Tauri2 的 `Select` 也要有同样的空状态（`.select-empty`）。
  - 触发器位置用 `on_prepaint` 捕获（窗口坐标），弹层据此定位；菜单用 `deferred`
    放到独立层，避免被左栏的滚动容器裁掉。
  - 下拉控件是 `Entity`（自己实现 `Render`），视图改不到它的字段：
    禁用态通过共享的 `Rc<Cell<bool>>`（`Inputs::conn_locked`）传进去。
  - 菜单展开 / 收起绑在鼠标**按下**上（不是 click）：菜单的 `on_mouse_down_out`
    与触发器的按下回调谁先谁后都不确定，靠「记录关菜单时的鼠标位置」判断
    这一次按下是不是就是关掉菜单的那一下，避免点一下又弹开。
  - 与 Tauri2 的 `align="end"` + floating-ui `flip` 等价，改一边要同步另一边。
- **卡片只有一种**（`components::card.rs`）：
  - 卡片 = 外框（底色 / 圆角 / 描边 / 阴影）+ 左上角一个标题 + 标题下的内容。
    **内容卡片不管**：表单、列表、条目都各排各的。
  - 标题统一用 `widgets::card_title`（11px / SEMIBOLD / 大写 / 次要色）。
  - 内边距统一 **8px**（`CARD_PADDING` ≡ Tauri2 的 `--card-pad`），
    卡内行距统一 `metrics.row_gap`，**没有「零内边距卡片」这个变体**：
    需要贴边的列表就用 `Card` 的内边距 + 自己排版，不要另起一个 padding 变体。
  - 描边**始终占 1px**：关闭「卡片描边」时画透明边框
    （与 Tauri2 的 `--card-border: 1px solid transparent` 一致，内容不会差 1px）。
  - 与 Tauri2 的 `.card, .side` 等价，改一边要同步另一边；
    两端的尺寸一致性由 `Tauri2/tests/layout-parity-test.mts` 守着。
- **区域容器只是壳子**：四栏（侧栏 / 配置区 / 收发区 / 右栏）没有内边距、
  没有外观，里面放卡片或面板。间距由卡片和面板决定。
  - 收发区的日志区与发送框是**面板**，不是卡片（不套卡片外观）。
- **各栏最小宽度是固定常量**（`serialtools_core::types::pane`）：
  侧栏 140 / 配置栏 270 / 收发区 260 / 右栏 200。
  - 拖动分界线时按这些常量夹紧（`layout.rs` 的 `ResizeDrag::apply`）；
    布局层还有一道 `pane_column(..., px(pane::LEFT_MIN), ...)` 的 `min_w` 兜底。
  - **上限没有常量**：由「窗口剩余空间减掉其它栏与中间栏最小宽」动态算出
    （`max = avail_width - others - MID_MIN`），窗口越窄上限越小。
  - 与 Tauri2 的 `PANE`（`ui-react/src/types.ts`）等价，改一边要同步另一边；
    两端一致性由 `Tauri2/tests/layout-parity-test.mts` 守着。
- **侧栏是普通卡片**：标题「接口」用 `card_title`，下面依次是会话列表、
  新增按钮、历史 / 设置。列表容器**不再自带内边距**（卡片已经给了 8px），
  行距 `LIST_GAP` = 2px，会话行高 `ROW_H` = 30px。
  - 收起态只留图标，标题一起隐藏。
- **表单标签列宽按本组最长标签算**（`widgets::label_width`）：
  标签列宽 = 最长标签宽度 + 8px 间距，宽度由**每一组**自己给，
  `field_row` / `field_label` / `number_field` / `input_field` 都带 `width` 参数。
  - 同一组（同一卡片 / 同一栏）的行必须共用同一个宽度，控件左边才能对齐；
    各行各算各的会让控件参差不齐。
  - 宽度只按最长标签算，短标签（端口、校验…）后面就不再留一大片空白，
    控件左边因此能向左靠拢、拿到更多宽度。
  - 文字宽度用估算（CJK 按 1 个字宽、ASCII 按 0.55 个字宽，标签字号 12px），
    不去调 `shape_line`：标签每帧都渲染，逐帧量字太慢。
  - 两列行（数据位 / 校验）左右两栏的标签宽度可以不同，各算各的。
  - 与 Tauri2 的 `--lbl-w` / `--lbl-w2`（`ui-react/src/layout.ts` 的 `labelWidth`）等价，
    改一边要同步另一边。
- **「本地 IP」用下拉，不用输入框**：候选取本机网卡地址
  （`serialtools_core::local_ips()`，用 `if-addrs` 枚举），第一项固定是「自动」
  （对应空字符串 = 由系统按远端地址族选择）。
  - 地址列表**切到网络页时刷新**（`AppModel::refresh_local_ips`）：`sync_inputs` 每帧都跑，
    网卡枚举是系统调用，不能每帧做。
  - 候选里要保留当前值：配置来自别的机器 / 网卡被拔掉时，下拉里找不到当前值会显示成空。
  - 过滤掉 0.0.0.0 / ::、广播地址、IPv6 链路本地（fe80::/10，带 zone id，`IpAddr` 解析不了）
    与 169.254.0.0/16 自动地址。
  - 与 Tauri2 的 `list_local_ips` 命令 + `ui-react/src/net.ts` 等价，改一边要同步另一边。
- **串口列表要带设备描述**（`serialtools_core::Registry::list_ports`，实现在 `Core/src/serial.rs`）：
  - `serialport` 只认得出 **USB** 串口（给 VID/PID 与产品名）；虚拟串口、
    FTDI 的 `FTDIBUS` 口这类设备它一律报 `Unknown`，描述会是空的。
  - 设备友好名称用 SetupAPI 查（`Core/src/win_ports.rs`）：枚举 Ports（COM & LPT）类，
    取 `SPDRP_FRIENDLYNAME`（设备管理器里那一串，如「HHD Software Bridged Serial Port (COM1)」），
    去掉尾部「 (COMx)」后与口名对应。
  - 友好名称里带口名，**显示前必须去掉尾部「 (COMx)」**，
    否则会变成「COM4 (USB-SERIAL CH340 (COM4))」这种重复。
  - **展开的列表里**是「COM1」+ 灰色友好名，**选中后触发框里只有「COM1」**：
    灰色说明是 `SelectOption` 的 `desc` 字段（`.desc()` 追加，空串自动丢弃），
    只在菜单里渲染成 `--dim` 色，触发框仍只显示 `label`。
  - `win_ports.rs` 只有 `Core/` 一份（Tauri 壳已删除重复拷贝），`Tauri2/tests/layout-parity-test.mts`
    守着它仍在且带 `strip_port_suffix`。
- **接收卡分四行**：前三行「开关 + 字段」左右成对，第四行「自定义断帧」独占整行。
  - 行一 `HEX 显示` + 编码，行二 `空闲断帧` + 超时，行三 `间隔断帧` + 间隔，
    行四 `自定义断帧`（没有配对的字段）。
  - 前三行每行**各占一半**（`recv_pair_row`）：左边开关、右边字段正好对齐同一行。
  - 第四行 `recv_wide_row` 独占整行，开关靠**整行右端**对齐（`switch_row_cfg_end`）。
  - 三个字段的标签只有两字：四字标签（空闲超时 / 间隔窗口）会把数值框挤到没法用。
  - **说明文字一律不写在界面上**：改用悬浮气泡（`components::HintExt` 的 `.hint()`，
    对应 Tauri2 的 `title=`）。带数值含义的说明写在气泡里，数值随设置变化。
  - 与 Tauri2 的 `.recv-rows`（`grid-template-columns: 1fr 1fr` + `.recv-row.full`）等价，
    改一边要同步另一边。
- **「自定义断帧」的配置收在弹窗里**：接收卡第四行只留开关，开关**前面**一个铅笔按钮。
  - 铅笔按钮走 `components::switch_row_cfg_end_extra`（`extra: AnyElement`）：
    标签 `flex_1()` 占满剩余空间，「附加按钮 + 开关」这组自然靠行右端；
    这一行**不用** `justify_between`（否则附加按钮会被顶到中间）。
  - 弹窗是 `window.rs` 的 `render_custom_framing_dialog`（遮罩 + 卡片，Esc 可关），
    弹窗里是起始标记 / 结束标记 / 边界字节三项；接收卡正文里不再出现这三项。
  - 与 Tauri2 的 `Switch` 的 `extra` 插槽 + `FormDialog` 等价，改一边要同步另一边。
- **开关按所在位置分两种排布**：
  - **右对齐（`components::switch_row_cfg_end`）**：标签靠左、开关推到**本行右端**
    （行 `w_full()` + `justify_between()`；标签按自然宽度，`label_width` 不再生效）。
    连接 / 接收 / 发送三张卡里的开关一律用这种：行是左右两半分栏时，
    开关对齐到**各自那一半的右边缘**，不是整张卡片的右边缘。
  - **紧跟标签（`components::switch_row_cfg`）**：标签在左、开关紧跟其后；
    同组开关共用一个标签宽度（`widgets::switch_label_width`，最长标签 + 10px 间距），
    开关才会整齐地排在同一个位置：设置页的「细节」「录制行为」、导出对话框、右栏预设表单。
  - 左栏三张卡里不要再用 `switch_label_width` 给开关定宽：定宽标签会把开关顶偏。
  - 与 Tauri2 的 `.sw.end`（`justify-content: space-between`）+ `align="end"` 等价，改一边要同步另一边。
- **时间输入框不要左右 ± 按钮**：`widgets::number_field` 用
  `NumberInput::stepper(false)` + `suffix(单位)`，单位显示在框内右侧，
  上下方向键仍可增减（去掉按钮后的既定行为）。
  与 Tauri2 的 `NumberField` 等价，改一边要同步另一边。
- **断帧规则三条**（与 Tauri2 完全一致）：空闲（默认开，20 ms，静默收帧）、
  间隔（默认关，50 ms，从帧首字节起算的固定窗口强制收帧）、自定义（默认关，起止标记）。
  时间规则在新字节到来**之前**结算；定时器到点按触发的规则收尾。
  旧配置的 `gap` / `delimiter` 由 `FrameConfig` 的反序列化迁移（`gapMs` → `idleMs`），
  两条旧规则都关闭时按新默认（空闲 20 ms）处理。改字段必须同步 Tauri2 的
  `types.ts` / `session.ts` / `framing.ts`。
- **纯逻辑与 UI 分离**：不依赖 GPUI 的逻辑放 core，可直接单测。
- **搜索语义只有一份**：编译 / 匹配 / 高亮分段都在 `core::search`，外壳只负责渲染。
  非法正则退化为「无匹配」（`is_invalid()` 供界面提示），与 Tauri2 的 `searchRe === undefined` 一致。
- **过滤表增量维护**：`views::filter_index::FilterIndex` 只在查询 / 选项 / HEX 变化时整表重建，
  流式追加与续写行走 `on_append` / `update`；不要在每帧或每批重建（30 万行时是 O(n) 灾难）。
  缓冲头部裁剪通过 `on_evict` 返回的显示行数，让尺寸表同步 `drain` 头部。
- **需要 `Window` 的控件状态不要每帧新建**：`InputState` / `ColorPickerState` 都要 `&mut Window`，
  面板与设置页的这类状态一律"首次渲染时惰性创建 + 之后复用"
  （日志搜索框在 `LogPanel::render`，设置页取色器/滑块在 `AppShell::render` → `SettingsControls`）。
  设置页只做摆放，外部改动（风格预设、十六进制输入）由 `SettingsControls::sync` 回写。

### 已踩过的坑

| 现象 | 处理 |
|---|---|
| `open_window` 返回 `Task<Result<..>>` | 用 `.detach()`，**不能** `.expect()`（官网示例已过时） |
| `gpui_kit::init` 之前调 `cx.design()` panic | 主题必须在 `init` 之后应用 |
| 组件图标渲染为空白 | 入口必须 `.with_assets(gpui_kit::assets::Assets)` |
| `jiff::Zoned` 找不到 | jiff 1.x 的类型名是 `ZonedDateTime`；`Offset::seconds()`（不是 `seconds_since_utc`） |
| 编译"成功"但其实失败 | 不要用 `tail` 截断判断成败，看退出码（PowerShell 里是 `$LASTEXITCODE`） |
| PowerShell 跑 cargo 报 `NativeCommandError` | stderr 里的 `Compiling` 被误判成错误；用 Bash 工具跑 cargo |
| `.ps1` 里中文报「字符串缺少终止符」 | 含中文的 `.ps1` 必须存成 **UTF-8 带 BOM**，PS 5.1 会按 ANSI 读无 BOM 文件 |
| `rc.exe` 报 `RC2135: file not found`，路径里少了几个字符 | `.rc` 字符串按 C 转义解析，路径里的 `\` 必须写成 `\\`（`\a`、`\i` 会被吃掉） |
| 窗口变矮时卡片被压扁，按钮压到下一张卡上 | 非 `grow` 的 `Card` 要 `flex_none()`：按内容撑高、由列滚动，而不是被 flex 压缩 |
| 点击面板按钮 panic：`cannot update LogPanel while it is already being updated` | 面板内事件的回调里不能直接 `model.update`（模型会再回头更新面板）；用 `App::defer` 排到本轮更新之后 |
| 关闭断帧时接收记录累积成多行文本，时间戳/RX 标签整体消失 | 日志行不能用 `items_baseline`：正文变成多行后，时间戳/标签被对齐到整段文本的末行基线（常常在行外被裁掉）。改用 `items_start` + 首行等高盒垂直居中；同时行高估算要按 `\n` 分段累加（`hard_line_metrics`），否则声明高度小于实际内容，多出来的行被 `overflow_hidden` 裁掉 |
| 日志内容溢出却没有纵向滚动条 | 旧实现（`v_virtual_list` + 手接 `Scrollbar`）的滚动条数据源是元素回写的 `ScrollHandle`：布局未稳定时 `max_offset` 会给出异常值，偏移写越界后滑块被顶出视口，只剩一条淡色轨道。**现在改用 GPUI 原生 `list()` + `ListState`**（`Scrollbar::vertical(&list_state)`），内容高与偏移都是实时查询，且滑块设了 40px 最小长度（关闭断帧时内容高可达视口百倍，按比例的滑块只有几像素） |
| 相邻 RX/TX 行的同色底连成一大片，看不出行边界 | 行底色不能直接铺满整行高度；用绝对定位的底色层上下各收 1 px（行本身保持 `py(pad_y)`），这样相邻行之间会留一条细缝 |
| 日志拖选很卡、偶尔选不中 | **不要**把窗口级选区（`SelectableText` / `TextSelection`）接到日志行上：日志是追加流，行元素每帧都可能被虚拟列表重建，共享句柄的投影文本会随绘制顺序反复翻转（拖动卡顿、复制只拿到最后一行），每行一个独立句柄又会随滚动/裁头让锚点漂移。日志选区改为自绘的终端式选区（见 `views/log_selection.rs`），行内用 `StyledText` 的 `background_color` 上色，详见 `docs/log-editor-handoff.md` |
| 定时发送时拖到日志底部边缘，进程直接消失（事件日志 `0xc0000409` / BEX64） | 边缘自动滚动里写了 `(cur + step).clamp(max_offset, 0.0)`。`ScrollHandle::max_offset()` 在布局未稳定时会给出**正数**（内容高已量到、视口高还是 0），`f32::clamp` 于是因 `min > max` panic；release 下绘制/事件期 panic 是 fail-fast abort，连 panic 信息都留不下（要开 `SERIALTOOLS_DEBUG_LOG=1` 才抓得到）。夹紧前先把下界压到 0：`let lower = max.min(0.0)` |
| 点输入框外面，输入框不失焦、编辑状态退不出去 | GPUI 里点击非可聚焦区域**不会**转移焦点，`InputEvent::Blur` 也就不会发（浏览器的 `onBlur` 语义 GPUI 没有）。要「点外面就提交」得自己兜：在输入框外层容器上绑 `on_mouse_up_out`（绑 mouse **up** 而不是 down：先提交会让元素在抬起前被换掉，GPUI 的 click 只在按下与抬起落在同一元素时才触发，这次点击就丢了）。**但只看抬起的位置不够**：从框内按住拖选文本、拖到框外松手也是在框外抬起，那是文本选择不是点击外面，误提交会让文本选不中。办法是记住「按下」发生在哪（`model::RenamePressState`）：框内按下置位，框内松手清零，框外按下也清零（兜底，防止框内松手的事件被吞后标记残留，导致再也退不出编辑态），框外松手时按标记决定提不提交 |
| `on_mouse_up_out` / `on_mouse_down_out` 触发时机搞不清 | 两者都在 **capture 阶段**触发，与「按下起点在哪」无关：`on_mouse_up_out` = 松开时鼠标不在元素内；`on_mouse_down_out` = 按下时鼠标不在元素内。capture 阶段先于 bubble 阶段，且不受后代的 `stop_propagation` 影响 |
| 拖选某些位置时日志行渲染 panic：`invalid text run` | `StyledText::with_highlights` 要求区间**有序且不重叠**。把选区底色叠到搜索命中/不可见字符标签上时，若把「选区剩余的尾巴」追加到末尾，会得到乱序区间；`compute_runs` 里 `range.start - ix` 下溢 → release 回绕成一个超大 run → `text.get()` 取不到 → panic（同样是 abort）。`overlay_selection` 必须按「已铺到哪」单向推进，并有穷举单测覆盖 |
| 定时发送时滚动 / 拖选卡顿 | 不要在 `render` 里预先拼选区文本：选区可能覆盖几十万行，每帧拼一遍会打爆内存与帧时间。右键菜单只在渲染时判断「有没有选区」，文本在点击回调里用 `Entity` 现取 |
| 日志字号设置与 Ctrl+滚轮不生效 | 改用 Editor 渲染后，字号来自组件的 `mono_font_size`（编辑器按主题取字号）；`theme::install` 里必须把它绑到 `settings.log_font_size`，否则设置只改到 `AppTheme`、渲染端读不到 |
| 日志方向列错位、着色列算错 | RX / TX 只有 2 个字符，必须补齐到 3 列（`{:<3}` + 两空格），否则按固定偏移算出的 `body_off` / `eol_off` 会偏 1 字节 |
| 裁头 / 追加后行与行之间多出空行 | `LineSpan.end` 必须**包含行尾换行符**（在 `push('\n')` 之后再取长度），漏掉它会让相邻行的替换区间与追加起点重叠 |
| 重建大文档时内存峰值翻倍 | 30 万行一次性 `set_value` 峰值 731 MB（渐进 insert 只有 166 MB）；重建按 2000 行一批 `insert` |
| 从一个会话 tab 切到另一个会话 tab 时卡死、随后闪退 | 隐藏 tab 的日志面板不会被渲染，但合并窗口仍在按 16 ms 攒差量。逐条排队会在切回来那一帧把上万个 `Append` 全部重放（同一条尾巴被反复追加 → 文本暴涨 → 分配失败 abort，事件日志是 ucrtbase `0xC0000409`）。差量必须**就地合并**成 `{rebuild, head_drop, replace[], append_from, wrap}`，覆盖项过多时直接退化成整篇重建 |
| panic：`byte index is not on a char boundary`（高亮阶段） | 行结构里的正文 / 结尾符偏移曾经用 `u16` 存，而 HEX 正文很容易到几十 KB（关断帧时一条记录能累积到 MB 级），回绕后高亮会去切 UTF-8 字符中间。行内偏移一律用 **u32**；`styles()` 里切片前还要查 `is_char_boundary`，不合法就跳过该段上色（paint 里 panic 会直接 abort） |
| 需要看崩溃前发生了什么 | `SERIALTOOLS_DEBUG_LOG=1`（或给一个文件路径）启动，`flush` / `apply` / 裁头 / 追加 / 重建 / 每秒渲染快照 / panic 位置与回溯都会写进 `%TEMP%\serialtools-gpui.log`；abort 型崩溃看不到回溯，但日志最后几行就是现场 |

### 当前进度

已完成：共享 Core（连接 / 帧组装 / 日志落盘 / 配置 / 编码 / HEX / 日志搜索 / SQLite 原始日志与录制 / 历史 / 导出，100 测试）、
Tauri2 已接入共享 Core（后端薄壳、事件桥、前端只消费 `LogLine`、日志/录制/历史/导出全部走 Core 的 SQLite 原始日志库）、
窗口与标题栏、
三栏布局、主题与基础组件、六个视图区域（左栏 / 发送区 / 侧栏 / 右栏 / 设置页 / 确认框）、
`AppModel` 状态中心、数据面接线（`LogInbox` 16 ms 合并）、关闭拦截、快捷键、
日志搜索（区分大小写 / 全字 / 正则 / 只看命中 / 命中高亮）、
设置页取色器（主题色 + 标签前景/背景）与数值滑块、设置页「打开目录」（日志 / 录制）、
侧栏 / 标题栏图标换成与 Tauri2 同源的 Fluent SVG（含彩色 logo 与窗口控制图标）、
日志工具栏（暂停 / 打开记录文件 / 导出 / 录制 / 清空）、
日志显示开关（筛选 / 自动换行 / 不可见字符 / 时间戳）、标题栏快捷键说明弹窗、
日志卡片与右栏 `.rcard` 结构对齐（工具栏/底栏在卡片外）、
历史日志页（侧栏入口，日志 / 录制文件列表、刷新、打开、删除、一键清空，48 测试）、
exe 图标（`build.rs` 调 SDK 的 `rc.exe` 嵌入 `assets/icon.ico`）、
暂停显示（暂停期间不显示、恢复不补发；原始数据继续记录，清屏丢弃待显示队列）、
会话默认值/旧配置回退、搜索聚焦、Ctrl+滚轮调字号、分隔条双击复位、
预设/历史双击填充与独立的新增预设表单 HEX 状态、
细线焦点框、按钮悬浮提示、搜索「全字匹配」下划线图标、侧栏底部左对齐与分隔线、
重命名输入框只占图标之后、侧栏 / 右栏收起展开动画、
日志正文用**终端式选区**（`views/log_selection.rs`：端点存「行号 + 行内显示字节列」，
不是 GPUI 的窗口选区；命中测试走 `ListState::bounds_for_item` + `pos_in_text`、
上色用 `StyledText` 的背景色、`Ctrl+C` 与右键「复制」走 `copy_text`，
边缘拖动有 16 ms 心跳自动滚动）、
**日志列表用 GPUI 原生 `list()` + `ListState`**（行高由列表自己测量，
`FollowMode::Tail` 负责贴底跟随，滚动条用 `Scrollbar::vertical(&list_state)`
——`ListState` 实现了 `ScrollbarHandle`，内容高是实时算的，不会再出现「偏移越界把滑块顶出视口」），
关闭自动换行后的横向滚动（横向视口 + `ScrollableMask` + 横向滚动条）、
断帧规则统一为三条（空闲 20 ms 默认开 / 间隔 50 ms 默认关 / 自定义起止标记默认关，
旧 `gap`/`delimiter` 配置自动迁移）、日志行按首行对齐 + 硬换行计入行高（修复接收数据时间戳丢失）。

**日志渲染路线结论**：只读 `Editor` 单文档（`views/log_editor.rs`）已实测并否决——
`Editor` 是光标驱动视口，与 append-only 日志流天生冲突（跟随、裁头、拖选都要和内部回路抢控制权）。
日志面板保留「虚拟列表 + 每行自绘」，选区改由网格模型维护；`views/log_editor.rs`
保留编译但**不接线**（`#![allow(dead_code)]`），仅作参考，不要再往里打补丁。

验证状态：`cargo test -p serialtools-core` 100 项全绿；`cargo check -p serialtools --ignore-rust-version` 通过；
GPUI 壳 `cargo test -p serialtools-gpui` 与 `cargo fmt --all` 通过（Windows 真机）；
日志选区已做端到端走查（发送造行 → 跨行拖选 → `Ctrl+C` → 剪贴板为三行文本）与压力走查
（TCP 连通后 10 ms 定时发送、日志滚 20+ 页、连续拖到视口底部边缘触发自动滚动，debug 版
与发布版均未再崩溃；右键菜单「复制」可用）；
Tauri2 `npm test`（layout / parity / localip / persist / virtual / seconds）与 `npm run typecheck` 通过。

待补：日志选区在满速追加 / 30 万行裁头下的手感复核与「只显示命中行」筛选、
行淡色底；Windows 真机走查（中文 / IME / 满速日志 / 30 万行滚动 / Snap Layouts）、
与 Tauri2 的逐栏视觉比对、release 体积与冷启动测量、打包（manifest / 安装器）、
日志搜索在 30 万行下的输入延迟复核。
