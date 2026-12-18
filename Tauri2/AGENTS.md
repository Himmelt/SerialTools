# AGENTS.md

本仓库的构建、环境与协作规范。目标是**可复现**：不写死任何本机路径，
一律按环境变量或现场探测决定。

## 项目结构

| 路径 | 说明 |
|---|---|
| `src-tauri/` | Rust 后端（Tauri v2），按领域分文件，详见下方「后端模块」 |
| `ui-react/` | 前端（React + Vite），源码在 `src/`；`session.ts` 为会话持久化纯逻辑 |
| `tests/` | Node 单元测试（`*.mts`），不经构建直接运行 |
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

## 图标资产（按需处理，不常驻脚本）

图标不是每次构建都需要，仓库**只保留成品，不保留生成脚本**。
需要改图标时，按下面的方法临时处理即可。

### 应用图标（exe / 任务栏）

- 唯一设计源：`src-tauri/icons/icon.svg`。改图标只改这个 SVG，不要手工编辑位图。
- 生成流程：
  1. 对每个目标尺寸**按矢量重新渲染**（不要从大图缩放，否则小尺寸会糊）：
     常用 16 / 20 / 24 / 32 / 40 / 48 / 64 / 96 / 128 / 256 / 512。
  2. 打包 ICO：≤48px 用 32 位 BMP，更大尺寸用 PNG（兼容性与压缩率的折中）。
  3. 产出 Tauri 需要的 `icon.ico`、`32x32.png`、`128x128.png`、`128x128@2x.png`、`icon.png`。
- 设计要点：16px 任务栏尺寸下线条必须清晰；渐变与主题强调色同族，避免纯平色。

### 界面图标（Office 365 / Fluent UI）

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

## 后端模块

`src-tauri/src/` 按**领域**分文件，不按技术层分。依赖方向单向：

```
main → 领域（serial / net / log / window / config）→ 共用内核（state / event / io）
```

| 文件 | 职责 |
|---|---|
| `main.rs` | 仅装配：模块声明、Builder、命令注册；不写业务逻辑 |
| `state.rs` | `AppState` / `Session` / `SessionLog` / `LockExt` / 会话生命周期命令 |
| `event.rs` | `Notice` / `Notifier` / 事件载荷，后台线程通知前端的唯一出口 |
| `io.rs` | 读线程、UDP 收包、被动断开兜底、发送通道 |
| `serial.rs` | 端口枚举、USB 芯片识别、打开串口 |
| `net.rs` | TCP 客户端 / 服务端 / UDP |
| `log.rs` | 自动落盘、录制、导出、历史文件 |
| `config.rs` | 应用数据目录、配置读写、启动装载 |
| `codec.rs` | 发送端编码 |
| `window.rs` | 无边框标题栏命令、关闭拦截 |
| `webview2.rs` | WebView2 运行时检测（`#[cfg(windows)]`） |
| `tests.rs` | 环回自测；不启 Tauri，用本机 TCP / UDP 驱动同一套逻辑 |

新增功能时的落位规则：

- 新命令写在**所属领域**文件里（`pub` + `#[tauri::command]`），不要新建 `commands/` 层；
  在 `main.rs` 的 `generate_handler!` 里用全路径注册，命令名保持不变。
- 领域之间不互相 `use`；共用能力加到 `state` / `event` / `io` 内核里。
- 单个文件超过约 500 行再考虑拆子领域（如 `net` 拆 `tcp` / `udp`），不为凑数量拆。
- 测试放进 `src/tests.rs`（`#[cfg(test)] mod tests;`），需要 `AppHandle` 的集成测试
  不要放 `tests/` 目录——那会把私有实现全部逼成 `pub`。

## 编码约定

- **断帧规则三条**（与 GPUI 完全一致）：空闲（默认开，20 ms，静默收帧）、
  间隔（默认关，50 ms，从帧首字节起算的固定窗口强制收帧）、自定义（默认关，起止标记）。
  时间规则在新字节到来**之前**结算；定时器到点按触发的规则收尾。
  旧配置的 `gap` / `delimiter` 由 `session.ts` 的 `makeSession` 迁移（`gapMs` → `idleMs`），
  两条旧规则都关闭时按新默认（空闲 20 ms）处理。改字段必须同步 GPUI 的
  `core/src/types.rs` / `frame.rs` / `lines.rs`。
- **纯逻辑与 UI 分离**：不依赖 React 的逻辑抽成独立模块（如 `session.ts`），
  便于 Node 直接单测。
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
  （`src-tauri/src/local_ip.rs`，用 `if-addrs` 枚举本机网卡），第一项固定是「自动」。
  - Radix 的 `Select.Item` 不接受空字符串取值，「自动」用哨兵值 `__auto__`
    （`ui-react/src/net.ts` 的 `AUTO_IP_VALUE`），写回配置时换回空串。
  - 切到网络页时取一次地址列表（`ConnCard` 里的 `useEffect`）。
  - 候选里要保留当前值：配置来自别的机器 / 网卡被拔掉时，下拉里找不到当前值会显示成空。
  - 过滤掉 0.0.0.0 / ::、广播地址、IPv6 链路本地（fe80::/10，带 zone id 解析不了）
    与 169.254.0.0/16 自动地址。
  - 与 GPUI 的 `serialtools_core::local_ips()` 等价，改一边要同步另一边。
- **串口列表要带设备描述**（`src-tauri/src/serial.rs` 的 `list_ports`）：
  - `serialport` 只认得出 **USB** 串口（给 VID/PID 与产品名）；虚拟串口、
    FTDI 的 `FTDIBUS` 口这类设备它一律报 `Unknown`，描述会是空的。
  - 设备友好名称用 SetupAPI 查（`src-tauri/src/win_ports.rs`）：枚举 Ports（COM & LPT）类，
    取 `SPDRP_FRIENDLYNAME`（设备管理器里那一串，如「HHD Software Bridged Serial Port (COM1)」），
    去掉尾部「 (COMx)」后与口名对应。
  - 友好名称里带口名，**显示前必须去掉尾部「 (COMx)」**，
    否则会变成「COM4 (USB-SERIAL CH340 (COM4))」这种重复。
  - **展开的列表里**是「COM1」+ 灰色友好名，**选中后触发框里只有「COM1」**：
    灰色说明放在 `SelectPrimitive.ItemText` 外面（Radix 只把 `ItemText` 的内容复制进触发框），
    样式是 `.select-item .opt-sub`（`--dim`）。
  - 与 GPUI 的 `crates/core/src/win_ports.rs` **逐字一致**（两个文件是同一份拷贝，
    `tests/layout-parity-test.mts` 盯着），改一边要同步另一边。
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
| 重命名输入框「点外面就提交」 | 浏览器里靠 `onBlur` 即可：GPUI 没有 blur 语义，那边要自己在输入框容器上兜。**拖选文本到框外松手不会触发 blur**，所以 React 侧天然不会误提交，GPUI 侧需要额外区分「点击外面」与「框内拖选到外面松手」 |
