# AGENTS.md（GPUI）

SerialTools 的 GPUI 实现：纯 Rust 单进程，**零 WebView 依赖**。
`Tauri2/` 是功能等价的参照实现，行为语义以它为准，但代码结构独立决定。

## 项目结构

```
GPUI/
├── Cargo.toml              # workspace；release 用 opt-level="s" + lto + strip
├── .cargo/config.toml      # rsproxy 国内源
├── crates/
│   ├── core/               # 领域逻辑，**零 UI 依赖**（不得引入 gpui / tauri）
│   │   ├── src/types.rs    # 数据模型，镜像 Tauri2 的 types.ts（契约，不可改签名）
│   │   ├── src/event.rs    # CoreEvent / Notifier / RxBatch（契约，不可改签名）
│   │   ├── src/registry.rs # Registry 公开 API 面（契约，不可改签名）
│   │   └── src/{serial,net,io,frame,lines,logfile,config,codec,state,hex,search}.rs
│   └── app-gpui/           # GPUI 外壳
│       ├── assets/fluent/  # 与 Tauri2 同一批 Fluent / Office SVG 图标
│       ├── src/main.rs     # 装配入口
│       ├── src/icons.rs    # 图标入口：内嵌 SVG + 显式着色
│       ├── src/window.rs   # AppShell、无边框窗口、关闭拦截、快捷键
│       ├── src/title_bar.rs# 自绘标题栏
│       ├── src/layout.rs   # 三栏布局 + LayoutHost 槽位
│       ├── src/model.rs    # AppModel 状态中心（会话 / 发送 / 配置 / 录制）
│       ├── src/theme.rs    # 设计令牌 + 主题应用
│       ├── src/components/ # 基础组件封装（button/card/input/select/switch）
│       └── src/views/      # 六个区域 + 日志缓冲/收件箱/过滤表 + 设置页控件状态 + 纯函数 util
└── docs/gpui-refactor-plan.md
```

依赖方向单向：`app-gpui → core`。core 不感知外壳。

## 构建

工具链：Rust stable（**1.100+**；`gpui-pre` 0.3.16 用到 `trim_prefix` / `drop_guard`，
1.95 实测编译失败）、MSVC、Windows SDK。
渲染后端是 Direct3D 11（feature level 11.0）。

**日常构建走 `build.ps1`**（会自己探测并装配 MSVC 环境，跑完把可执行文件复制到 `dist\`）：

```powershell
.\build.ps1            # debug
.\build.ps1 -Release   # 发布
```

产物：`GPUI\dist\serialtools-gpui.exe`（交付物；`dist/` 已被 `.gitignore` 忽略）。
若目标正被运行中的实例占用，脚本会把旧文件改名成 `serialtools-gpui.<时间>.bak.exe` 再复制，
不会中断正在运行的窗口（那个 `.bak.exe` 可在关闭旧窗口后手动删除）。
中间产物仍在 cargo 的 target 目录（本机被全局配置重定向到 `D:\tools\cargo-target`，
脚本用 `cargo metadata` 查真实路径，不假设位置）。

需要手工跑 cargo 时，先装配 MSVC 环境（位置按本机探测，不要抄固定路径；
`vswhere` 找安装根，`vcvars64.bat` 一次导出全部变量）：

```powershell
# 1) 找 VS 安装根（有 Microsoft.VisualStudio.Component.VC.Tools.x86.x64 的实例）
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
# 2) 用 vcvars64 初始化 PATH / INCLUDE / LIB，并导入当前会话
cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && set" |
    ForEach-Object { if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path ("env:" + $matches[1]) -Value $matches[2] } }

cd D:\Projects\SerialTools\GPUI
cargo build                       # debug（产物进 target，不自动进 dist）
cargo build --release             # 发布
cargo test                        # core 65 项 + app-gpui 40 项
```

本机实测过两套组合：VS 18 + MSVC 14.52 + SDK 10.0.22621、VS 2022 BuildTools + MSVC 14.44 +
SDK 10.0.26100；只抄 `INCLUDE`/`LIB` 容易漏目录，走 `vcvars64.bat` 最稳。

## 编码约定

- **契约文件不动签名**：`core/src/{types,event,registry}.rs` 的公开签名是外壳与领域之间的约定，
  改它要同步改外壳。领域模块只填实现。
- **配置格式冻结**：`%APPDATA%\SerialTools\serialtools.json`，与 Tauri2 共用。
  字段名 camelCase、全部 `#[serde(default)]`、枚举取值与 TS 侧一致。
  改动前先确认 Tauri2 同步修改，并跑 `types.rs` 里的兼容性测试。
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
- **字体走主题**：日志等宽字体用 `theme::mono_family(cx)`，不硬编码字体名。
  Windows 的 DirectWrite 回退只查系统字体集合，内嵌字体作 fallback 命不中。
- **图标用 `icons` 模块**：`svg().data(...)` 只在**自身** `text_color` 有值时绘制，
  颜色不会从父元素继承——每个图标都要在调用处显式着色（见 `views/sidebar.rs`）。
  图标 SVG 与 `Tauri2/ui-react/src/components/{icons,TitleBar}.tsx` 同源，改一边要同步另一边。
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

## 已踩过的坑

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
| 日志内容溢出却没有纵向滚动条 | `Scrollbar` 默认 `ScrollbarMode::Scrolling`（只在滚动时淡入、随后消失），看起来就像没有滚动条；日志区要用 `ScrollbarMode::Always` |
| 相邻 RX/TX 行的同色底连成一大片，看不出行边界 | 行底色不能直接铺满整行高度；用绝对定位的底色层上下各收 1 px（行本身保持 `py(pad_y)`），这样相邻行之间会留一条细缝 |
| 日志拖选很卡、偶尔选不中 | 多行共用一个 `TextSelectionHandle` 时，`SelectableText::paint` 每次只上报自己那一个 run，共享句柄的投影文本会随绘制顺序反复翻转，触发 `window.refresh()` 循环（拖动卡顿），复制也只能拿到最后绘制的行。每行改用**独立句柄**（`SelectableText::new`），窗口级选区按 `document_order` 聚合 |

## 当前进度

已完成：core（连接 / 帧组装 / 日志落盘 / 配置 / 编码 / HEX / 日志搜索，65 测试）、窗口与标题栏、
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
暂停显示恢复（保留接收内容，恢复后补发；清屏丢弃待显示队列）、
会话默认值/旧配置回退、搜索聚焦、Ctrl+滚轮调字号、分隔条双击复位、
预设/历史双击填充与独立的新增预设表单 HEX 状态、
细线焦点框、按钮悬浮提示、搜索「全字匹配」下划线图标、侧栏底部左对齐与分隔线、
重命名输入框只占图标之后、侧栏 / 右栏收起展开动画、
日志正文可选中（`SelectableText` + 共享选区句柄，`Ctrl+C` 与右键「复制」）、
关闭自动换行后的横向滚动（横向视口 + `ScrollableMask` + 横向滚动条）、
断帧规则统一为三条（空闲 20 ms 默认开 / 间隔 50 ms 默认关 / 自定义起止标记默认关，
旧 `gap`/`delimiter` 配置自动迁移）、日志行按首行对齐 + 硬换行计入行高（修复接收数据时间戳丢失）。

验证状态：`cargo test --workspace` 全绿（core 85 + app-gpui 68），`cargo fmt --all` 通过；
Tauri2 `npm test`（framing 11 + persist 12 + virtual 8）与 `npm run typecheck` 通过。
视觉改动尚未截图核对（验证时 Windows 会话锁屏），需解锁后人工确认。

待补：Windows 真机走查（中文 / IME / 满速日志 / 30 万行滚动 / Snap Layouts）、
与 Tauri2 的逐栏视觉比对、release 体积与冷启动测量、打包（manifest / 安装器）、
日志搜索在 30 万行下的输入延迟复核。
