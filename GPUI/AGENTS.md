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
cargo test                        # core 85 项 + app-gpui 96 项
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
- **串口列表要带设备描述**（`crates/core/src/serial.rs` 的 `list_ports`）：
  - `serialport` 只认得出 **USB** 串口（给 VID/PID 与产品名）；虚拟串口、
    FTDI 的 `FTDIBUS` 口这类设备它一律报 `Unknown`，描述会是空的。
  - 设备友好名称用 SetupAPI 查（`crates/core/src/win_ports.rs`）：枚举 Ports（COM & LPT）类，
    取 `SPDRP_FRIENDLYNAME`（设备管理器里那一串，如「HHD Software Bridged Serial Port (COM1)」），
    去掉尾部「 (COMx)」后与口名对应。
  - 友好名称里带口名，**显示前必须去掉尾部「 (COMx)」**，
    否则会变成「COM4 (USB-SERIAL CH340 (COM4))」这种重复。
  - **展开的列表里**是「COM1」+ 灰色友好名，**选中后触发框里只有「COM1」**：
    灰色说明是 `SelectOption` 的 `desc` 字段（`.desc()` 追加，空串自动丢弃），
    只在菜单里渲染成 `--dim` 色，触发框仍只显示 `label`。
  - 与 Tauri2 的 `src-tauri/src/win_ports.rs` **逐字一致**（两个文件是同一份拷贝，
    `Tauri2/tests/layout-parity-test.mts` 盯着），改一边要同步另一边。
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

验证状态：`cargo test --workspace` 全绿（core 85 + app-gpui 98），`cargo fmt --all` 通过；
日志选区已做端到端走查（发送造行 → 跨行拖选 → `Ctrl+C` → 剪贴板为三行文本）与压力走查
（TCP 连通后 10 ms 定时发送、日志滚 20+ 页、连续拖到视口底部边缘触发自动滚动，debug 版
与发布版均未再崩溃；右键菜单「复制」可用）；
Tauri2 `npm test`（framing 11 + persist 12 + virtual 8）与 `npm run typecheck` 通过。

待补：日志选区在满速追加 / 30 万行裁头下的手感复核与「只显示命中行」筛选、
行淡色底；Windows 真机走查（中文 / IME / 满速日志 / 30 万行滚动 / Snap Layouts）、
与 Tauri2 的逐栏视觉比对、release 体积与冷启动测量、打包（manifest / 安装器）、
日志搜索在 30 万行下的输入延迟复核。
