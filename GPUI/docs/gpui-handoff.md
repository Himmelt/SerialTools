# GPUI 重构 交接备忘

> 状态：**第十二轮代码与自动化验证完成**（2026-12-13，独立复审 R5 通过；真机键鼠待人工走查）。第一轮铺开六个区域 + 状态中心 + 数据面；
> 第二轮修红灯、补接收选项；第三轮日志搜索；第四轮设置页取色器/滑块；
> 第五轮侧栏/标题栏图标同源；第六轮补齐日志工具栏动作；第七轮历史日志页 + 打开目录；
> 第八轮标题栏（彩色 logo / 窗口控制）、色块与布局细节、exe 图标；
> 第九轮日志显示开关与快捷键弹窗；第十轮搜索框与工具栏按钮对齐；
> 第十一轮日志卡片、发送区与右栏卡片结构；第十二轮对齐暂停恢复、会话默认值/恢复、
> 搜索聚焦、字号/分隔条操作、双击填充与预设表单状态。
> 第十二轮验证：最终 `cargo test --workspace --locked` 全绿（core 81 + app-gpui 62），
> `cargo check --workspace --locked` 零 warning，`cargo fmt --all -- --check` 通过；
> 构建、启动截图、独立复审与未完成的真机键鼠项见 §1.12。

## 1. 本轮新增/改动的文件

新增（`crates/app-gpui/src/`）：

| 文件 | 职责 |
|---|---|
| `model.rs` | `AppModel` 状态中心：配置读写、会话增删、连接/断开、发送与循环发送、录制落盘、预设/历史、设置、确认框、toast、持久化节流 |
| `views/left_column.rs` | 左栏：连接参数（串口/TCP）+ 接收参数 + 发送参数，含端口下拉与校验 |
| `views/send_bar.rs` | 底部发送区：草稿输入、HEX 开关、循环发送控制、快捷按钮 |
| `views/sidebar.rs` | 侧栏：页面切换（终端/设置）、会话列表、新建/关闭会话、连接状态点 |
| `views/right_panel.rs` | 右栏：预设列表（勾选批量发送）、发送历史、清理操作 |
| `views/settings_page.rs` | 设置页：外观 / 日志 / 快捷键 / 关于四个页签 |
| `views/modal.rs` | 关闭/删除确认框 + toast |
| `views/inputs.rs` | 受控文本输入封装（`gpui-base` InputState + 单向同步） |
| `views/widgets.rs` | 面板共用小部件（段标题、行标签、胶囊、数值行等） |
| `views/util.rs` | 纯函数：端口名格式化、时间戳、快捷键组合（HEX 已下沉 core） |

改动：`model.rs` 配套的 `window.rs`（AppShell 装配、事件订阅、快捷键、关闭拦截）、
`layout.rs`（四个槽位接到真实视图）、`main.rs`（`AppModel` 装配）、
`views/mod.rs`、`views/log_panel.rs`（对外暴露 palette/常量）、
`core/src/lib.rs`（`next_line_id()` 再导出）、`core/src/types.rs`（补 `Default`/`Copy` 等便于外壳使用）。

### 1.1 第二轮改动（2026-12-12）

| 改动 | 说明 |
|---|---|
| `core/src/hex.rs`（新增） | `parse_hex` / `to_hex` / `eol_text` / `item_key` 从外壳下沉 core，6 项单测；`util.rs` 只做再导出 |
| `model.rs` | `panel_for` / `patch_recv` 同步 `LogPanel::set_recv_options`：修 HEX、时间戳、自动换行开关不生效 |
| `Cargo.toml` / `core/Cargo.toml` | 移除未使用的 `crossbeam-channel`（Cargo.lock 同步） |
| 全仓 | 删除死代码（`components/tag.rs`、未用的访问器 / 常量），`cargo fix` + `cargo fmt`；warning 51 → 0 |
| `Cargo.toml` | `rust-version` 1.95 → 1.100（`gpui-pre` 需要 `trim_prefix` / `drop_guard`） |

### 1.2 第三轮改动（2026-12-12）：日志搜索

| 改动 | 说明 |
|---|---|
| `core/src/search.rs`（新增） | `SearchOptions` / `SearchFlag` / `SearchQuery`：转义、`\b` 全字、`case_insensitive`、`ranges()` / `runs()` 高亮分段；12 项单测 |
| `views/filter_index.rs`（新增） | 过滤表 `FilterIndex`：`rebuild` / `on_append` / `on_evict` / `update`，8 项单测 |
| `views/log_panel.rs` | 工具栏（搜索框 + `Aa` / `ab` / `.*` / 筛选）、命中行过滤、命中片段底色高亮、只读显示行数统计；尺寸表改为按**显示行**维护 |
| `views/log_buffer.rs` | `AppendOutcome` 增加 `changed`：续写行覆盖了哪些下标，供过滤表与折行高度就地修正 |
| `core/Cargo.toml`、`Cargo.toml` | 新增 `regex`（crates.io 国内镜像可拉取） |

行为对齐 Tauri2 `LogPanel.tsx`：

- 普通文本先整体转义，`.*` 打开才按正则编译；`\b(?:…)\b` 实现全字；
- **非法正则不报错**：退化为「无匹配」，工具栏显示「正则无效」（参照实现 `searchRe === undefined` 同样什么都不匹配）；
- 「筛选」只在查询非空且可编译时生效，切换查询 / 筛选后回到顶部；
- 高亮作用在**渲染后的正文**（HEX 模式下是 `hex_text`），`invis` 打开时按文本片段分别高亮。

实现要点：

- 过滤结果**不在每帧重建**：流式追加只判新行，续写行按 `changed` 二分定位插入 / 移除，
  缓冲裁剪时 `on_evict` 返回被剔除的显示行数，尺寸表同步 `drain` 头部；
- 尺寸表键从 `(行数, 度量)` 变成 `(显示行数, 度量, 过滤 epoch)`，`epoch` 只在结构性变化时自增，
  头部裁剪不触发整表重算；
- 换行模式下续写行会改变折行行数，按 `changed` 就地 `refresh_row_size`。

### 1.3 第四轮改动（2026-12-12）：设置页对齐 Tauri2

| 改动 | 说明 |
|---|---|
| `views/settings_controls.rs`（新增） | `ColorKey`（11 个颜色）/ `SliderKey`（9 个数值）到 `Settings` 的映射 + `SettingsControls`：惰性创建并复用 `ColorPickerState` / `SliderState`，订阅变化写回模型，`sync()` 处理外部改动（风格预设、十六进制输入） |
| `views/settings_page.rs` | 主题色加取色器（色板 + HSL 滑块 + 十六进制输入，Tauri2 的 `<input type="color">`）；标签配色由「预设色板」改为每行前景 / 背景各一个取色器；圆角、六项密度、日志字号、缓冲行数由 `+/-` 步进器改为滑块（对应 Tauri2 的 `SliderRow`） |
| `window.rs` | `AppShell` 持有 `SettingsControls`；首次渲染设置页时创建控件状态并每帧同步 |

`widgets::number_row`（步进器）保留：左栏「循环间隔」仍用它，对应 Tauri2 的 `Stepper`；
设置页里 Tauri2 用滑块的那几项已经换成滑块。

对齐说明：

- Tauri2 用系统 `input[type=color]`；GPUI 用 `gpui-component` 的取色器，功能是超集（预设色板 + H/S/L/A 滑块 + 十六进制），
  触发按钮显示当前颜色，外观与日志标签预览一致。
- 数值项范围与步进沿用 Tauri2：圆角 0–24、控件高度 24–40、卡片间距 4–20、分栏间距 4–14、
  表单行距 4–18、日志行圆角 0–12、日志行内距 0–6、日志字号 10–20（0.5）、缓冲行数 100–10000（100）。
- 尚存差异：设置页「打开目录」按钮已在第七轮补齐（见 §1.6）。

### 1.4 第五轮改动（2026-12-12）：图标与 Tauri2 同源

| 改动 | 说明 |
|---|---|
| `assets/fluent/*.svg`（新增 8 个） | 从 `Tauri2/ui-react/src/components/{icons,TitleBar}.tsx` 原样抽出的 Fluent / Office 路径：plug、globe、settings、add、panel-left、panel-right、sun、moon |
| `src/icons.rs`（新增） | `svg().data(include_bytes!(...))` 渲染单色图标；**颜色必须显式传入**（见下） |
| `views/sidebar.rs` | 会话图标（插头 / 地球）、新建（加号）、设置（齿轮）换成同源 SVG，尺寸 17px |
| `title_bar.rs` | 侧栏/右栏折叠、明暗主题三个按钮换成同源 SVG，尺寸 18px；窗口最小化/最大化/关闭仍是 `gpui-kit` 图标 |

关键坑：GPUI 的 `Svg` 只在**自身** `style.text.color` 有值时才绘制（`elements/svg.rs` 的 paint 分支），
颜色**不会**从父元素继承。第一版只给父容器设了 `text_color`，结果整排图标空白；
现在每个图标都在调用处 `.text_color(...)`。另外 `paint_svg` 是**按 alpha 遮罩**上色，
SVG 里的颜色值本身不生效，logo 那种多彩图标会退化成单色（所以标题栏 logo 暂时仍是自绘方块 + S）。

验证方式：启动后截屏 + 4/8 倍最近邻放大逐块核对（侧栏可见插头/地球/加号，标题栏可见
带竖条的面板框与太阳/月亮，窗口控制为横线/方框/叉号）。

### 1.5 第六轮改动（2026-12-12）：日志工具栏动作

| 改动 | 说明 |
|---|---|
| `assets/fluent/{pause,play,open,export,record,stop,clear}.svg` | 从 Tauri2 `LogPanel.tsx` 抽出的同一批图标 |
| `src/icons.rs` | 新增 7 个日志工具栏图标 |
| `views/log_panel.rs` | 工具栏改两行：搜索行 + 动作行（暂停/继续、打开记录文件、导出、录制/停止、清空），点击态用强调色；`attach()` 观察 `AppModel`，录制状态从会话 `rec_path` 读 |
| `core/src/registry.rs` | 新增 `log_path()`（自动记录文件路径）与 `log_export(id, dest)`（复制自动记录文件） |
| `app-gpui/src/model.rs` | 新增 `reveal_log`（`App::open_with_system`）、`export_log`（`prompt_for_new_path` + `log_export`）、`export_file_name` 及单测；`toggle_record` 拆出无窗口的 `toggle_record_ui` 供面板调用 |

关键坑：面板自己的点击回调里直接 `model.update(...)` 会 panic
`cannot update LogPanel while it is already being updated`（模型回头更新面板时重入）。
现在统一 `cx.defer(move |cx| model.update(...))` 排到本轮更新之后。

验证方式：启动后模拟点击并截屏核对——点「暂停」后首图标变为播放三角且出现橙色「已暂停」，
点「导出」弹出系统另存为（默认名 `[监听_502] 2026-12-12_185522.log`，落在日志目录），
其余按钮无崩溃。

### 1.6 第七轮改动（2026-12-12）：历史日志页 + 打开目录

| 改动 | 说明 |
|---|---|
| `assets/fluent/history.svg` + `src/icons.rs` | 侧栏「历史」入口图标，取自 Tauri2 `icons.tsx` |
| `views/history_page.rs`（新增） | 参照 `HistoryPage.tsx`：文件统计、刷新、一键清空、逐条「打开 / 删除」、空态提示；`fmt_size` 单测 |
| `views/sidebar.rs` | 底部新增「历史」按钮（在「设置」上方），选中态用 `ctl` 底色；折叠时只留图标 |
| `model.rs` | `Page::History`、`history_files` 缓存、`toggle_history_page` / `reload_history` / `open_history_file` / `request_delete_history` / `delete_history_file` / `request_clear_history` / `clear_history_files` / `open_dir`；`ConfirmRequest` 增加删除单个 / 清空全部两个变体；`resolve_dir` 单测 |
| `views/settings_page.rs` | 日志 / 录制目录行增加「打开」按钮（`App::open_with_system`），目录不存在时先 `create_dir_all` |
| `window.rs` / `layout.rs` | `ContentPage::History` 与 `page_slot` 分发；两个新确认框的模态接线 |

目录解析规则：`settings.log_dir` / `record_dir` 留空时回落到启动时算出的默认目录，
两者都空则提示「目录不可用」。文件扫描 / 删除 / 清空仍走 core 的
`Registry::history_list` / `history_delete` / `history_clear`（后者拒绝目录外路径，有 core 单测）。

验证方式：启动 → 点侧栏「历史」→ 列表显示 9 个文件（含 1 个录制）→ 点「删除」弹确认框、
点「取消」回到列表（文件数不变）；设置页「数据与存储」点两行「打开」，
系统资源管理器分别打开 `...\SerialTools\logs` 与 `...\SerialTools\records`。

### 1.7 第八轮改动（2026-12-12）：标题栏、色块与布局细节、exe 图标

| 改动 | 说明 |
|---|---|
| `assets/fluent/{logo,minimize,maximize,restore}.svg` + `icons.rs` | `LogoMark` 的 S 形描边、Tauri2 的最小化 / 最大化 / 还原图标 |
| `title_bar.rs` | logo 还原为 30px 强调色圆角块 + 22px S 描边 + 右上角青色 `#2DD4BF` 圆点（圆点是叠在上层的实心圆，避开 alpha 遮罩单色限制）；窗口控制按钮 46px 宽、图标 18px，与 `.win-controls .tb-btn` 对齐 |
| `views/widgets.rs` | 主题色块改成「外圈实心圆 + 内圈实心圆」：圆形描边在 125% 缩放下会有毛边，双层实心圆更顺滑；选中用前景色外圈 |
| `components/card.rs` | 非 `grow` 卡片加 `flex_none()`：窗口变矮时整列滚动，不再压扁卡片（修「打开连接」被下一张卡遮住） |
| `views/sidebar.rs` | 会话行用 `ClickEvent::click_count()` 区分单击切换 / 双击重命名，与 Tauri2 的「双击」一致 |
| `build.rs` + `assets/icon.ico` | 构建时用 SDK 的 `rc.exe` 编译 `IDI_ICON1` 资源并作为链接参数传给 bin，exe 在资源管理器 / 任务栏显示应用图标；找不到 rc 只告警不失败 |

坑：`.rc` 里的路径要写双反斜杠（`\a`、`\i` 会被当 C 转义吃掉，报 `RC2135`）。

验证方式：截屏放大核对 logo（S + 青点居中）、三个窗口控制图标（横线 / 方框 / 叉）、
主题色块边缘（2 倍下无锯齿、选中项外圈为前景色）；双击会话行出现内联输入框；
`ExtractAssociatedIcon` 取到深色圆角块 + 白色 S + 青点的图标。

### 1.8 第九轮改动（2026-12-12）：日志显示开关与快捷键弹窗

| 改动 | 说明 |
|---|---|
| `assets/fluent/{keyboard,filter,wrap,invis,clock}.svg` + `icons.rs` | Tauri2 的键盘、漏斗、换行、眼睛、时钟图标 |
| `views/log_panel.rs` | 第一行补上「筛选 / 自动换行 / 不可见字符 / 时间戳」四个开关（原来只有文字版「筛选」）；换行与时间戳走 `patch_recv`，不可见字符写 `settings.invis`；搜索框宽度改为 Tauri2 的 140–280 |
| `title_bar.rs` | 加键盘图标的「快捷键」按钮（放在拖拽区右侧、面板切换之前），侧栏折叠按钮移到标题左侧，与 Tauri2 的 `.titlebar` 顺序一致 |
| `views/modal.rs` | 新增 `shortcuts_overlay`：说明 / 组合键两列、卡片内滚动、关闭按钮 |
| `window.rs` | `AppShell.shortcuts_open`、`shortcut_rows`（设置里的组合键 + 日志字号 Ctrl+滚轮 + 重命名双击）、Esc 关闭 |

验证方式：点标题栏键盘图标弹出说明（11 行 + 关闭按钮，居中）；点时钟图标后按钮转强调色，
日志行前缀时间戳随之开关。

### 1.9 第十轮改动（2026-12-12）：搜索框与工具栏细节对齐

| 改动 | 说明 |
|---|---|
| `components/input.rs` | 新增 `search_input`：28px 高、右内边距 88px，给浮在框内的开关让位（对应 `.searchbox .input`） |
| `views/log_panel.rs` | Aa / ab / .* 从框外胶囊改成**浮在搜索框右端**的 `.sbtn` 小开关（20px 高、等宽 11.5、激活时强调色 + 浅底）；筛选/换行/不可见/时间戳四个按钮改为 `.ibtn` 尺寸（30×28、圆角 8，激活时强调色描边 + 面板底色）；工具栏行距 6、间距 8 与 `.toolbar` 一致 |
| `views/send_bar.rs` | 底栏间距 10、字号 12，与 `.sendopts` 对齐 |

### 1.10 第十一轮改动（2026-12-12）：日志卡片与右栏结构

| 改动 | 说明 |
|---|---|
| `views/log_panel.rs` | 工具栏回到页面底色上（去掉底部分隔线与左右内边距），日志本体改成独立卡片：面板底色 + 圆角 + 描边 + 阴影（`.logs`）；暂停提示行不再额外缩进 |
| `views/send_bar.rs` | 去掉外层卡片（底色/圆角/描边/内边距），输入框自己就是卡片，底栏落在页面底色上（`.sendbar` + `.sendopts`） |
| `views/right_panel.rs` | 发送预设 / 历史发送改成 `.rcard` 结构：标题行 12/14，内容区左右 14、底部 14、行距 8；列表项常态浅灰底（`ctl`）、内边距 8/7，悬停 `ctl-hover` |

### 1.12 第十二轮改动（2026-12-13）：功能与交互对齐

| 改动 | 说明 |
|---|---|
| 暂停显示恢复 | `RxPipeline` 暂停时保留原始帧并累计待显示批次，恢复时按当前编码一次补发；同一续写 id 只保留最新整行。清屏同时丢弃 core 暂停队列和外壳收件箱，并断开 `last_raw`，避免旧内容复活。RX 顺序锁保证恢复批次不被新数据越过。 |
| 会话默认值 / 恢复 | 网络默认端口 502；间隔断帧默认开启 30ms；起止标记默认保留边界；编码默认 `utf-8`；发送默认 `\r\n`、1000ms。恢复时强制 `paused=false`、`timer=false`，历史截断 20 条；快照缺少 `presets` 时使用全局模板，显式 `[]` 保持为空。连接前同步接收选项。 |
| 旧配置迁移 | 缺失快捷键逐项补默认值（显式空串仍表示未设置）；旧配置缺少 LF/CR 颜色时继承 `invisTagFg/Bg`。 |
| 键盘 / 鼠标 | `FocusSearch` 聚焦当前面板搜索框；发送快捷键仅在发送框聚焦时生效；重命名 Esc 取消；日志区 Ctrl+滚轮按 0.5px 在 10–20px 内调字号；发送高度与预设比例分隔条双击复位 170 / 0.55。 |
| 预设 / 历史 | 整行双击填充；按钮阻止冒泡；预设表单 HEX 使用独立局部状态，不再修改当前会话发送 HEX；内容框 Enter 与「添加」共用提交路径，成功后关闭并清空输入。 |
| R1/R2 复审修复 | 恢复行按是否有 TX/SYS 交错决定沿用旧 id 或重新编号；本地行立即断开无断帧续写，旧半行只补发新增后缀。清 core 队列、面板 inbox 与计数在同一 RX 顺序临界区。Ctrl+滚轮与拖动监听改到 paint 阶段的不可见 canvas；分隔条在第二次 mouse-down 复位，3px 后才进入拖动。StopLoops 在输入框/搜索框聚焦时不拦截 Esc。 |

最终验证（2026-12-13）：`cargo test --workspace --locked` 退出码 0，core 81 + app-gpui 62；
`cargo check --workspace --locked` 退出码 0、无 warning；`cargo fmt --all -- --check` 退出码 0。
debug 产物为 `F:\cargo-target\serialtools-check\debug\serialtools-gpui.exe`，已启动并截图确认完整界面。
真实键鼠注入一次返回 `input_borrow_unavailable`（`dispatch=not_sent`），因此快捷键、Ctrl+滚轮、
双击和拖动只完成代码/纯函数验证，仍需人工走查。暂停期间自动记录与 Tauri2 一致：
没有显示行时不追加，恢复补齐后由同一行增量机制补写。

构建环境注意：本轮机器 C 盘曾多次写满，导致编译失败，极端情况下截断过正在写入的
`window.rs` / `right_panel.rs` / `lines.rs`（均已从 Git 基线恢复并重做改动）。
若再次出现 `os error 112`，先清理 C 盘或把 `CARGO_TARGET_DIR` 指到可写的非系统盘，
不要在空间不足时连续编辑。`cargo fmt` 需要 `rustup component add rustfmt`。

### 1.13 第十三轮改动（2026-12-13）：界面细节修正

| 改动 | 说明 |
|---|---|
| 焦点框线 | `Theme::focus_ring = false`：框架原本在控件边框外再画 3px 焦点环，搜索框等会被卡片 / 工具栏边界裁掉一段，显得又粗又断。关掉后聚焦只保留 1px 强调色描边；`ThemeColor::ring` 改为实色强调色，细线才清晰。 |
| 悬浮提示 | 新增 `components::HintExt::hint()`（给任意带 id 的元素挂原生 tooltip，内容用组件 `Tooltip` 样式）与 `StButton::hint()`；日志工具栏（搜索三开关、四个显示开关、五个动作）、标题栏工具按钮、侧栏会话 / 关闭 / 新建 / 历史 / 设置、右栏预设按钮、发送区暂停 / 发送都已补上。 |
| 全字匹配图标 | 由纯文本 `ab` 改为「`ab` + 下划线」（VSCode whole-word 图标），与 `Aa` / `.*` 同一组等宽小字。 |
| 侧栏底部 | 历史 / 设置去掉 `justify_center`，图标放进与会话行相同的 14px 图标框、条目左对齐；`sess-bottom` 顶部加 1px `hairline` 分隔线、内边距 8px（对齐 `.side-bottom`）。 |
| 重命名行 | 重命名时保留会话图标，输入框只占图标之后的剩余宽度（对齐 Tauri2 `.sess.editing` + `.sess-input{flex:1}`），不再整行铺满。 |
| 收起 / 展开动画 | 侧栏与右栏折叠改为 220ms 缓入缓出宽度过渡：`LayoutState::{side_visual,right_visual}` 只影响渲染，`AppShell` 每帧推进并经 `Window::request_animation_frame()` 请求下一帧；右栏收起动画期间继续按动画宽度渲染；开始拖动或 `reduce_motion` 时直接切换。 |

验证：`cargo test --workspace --locked` 全绿（core 81 + app-gpui 62），`cargo check` 零 warning，
`cargo fmt --all -- --check` 通过。截图核对未完成：验证时 Windows 会话处于锁屏
（前台窗口为「Windows 默认锁屏界面」），截屏只能拿到锁屏底色，键鼠注入也被系统拒绝；
这几项视觉改动需在解锁后人工确认。

### 1.14 第十四轮改动（2026-12-13）：日志正文可选中 + 关闭换行后的横向滚动

| 改动 | 说明 |
|---|---|
| 日志正文可选中 | 每行正文换成一个 `gpui_base::SelectableText`，全面板共用同一个 `TextSelectionHandle`，`document_order` 取显示行下标，可跨行拖选、跨行复制。时间戳与方向标签不在 run 内，复制时天然排除（对齐 Tauri2 的 `user-select:none` + 只有 `.txt` 可选）。`Ctrl+C` 复用 `gpui_base::Root` 已绑定的 `Copy`（`TextSelection::selected_text().trim()` → 剪贴板），不再自绘。 |
| 右键「复制」 | 日志视口用 `gpui_component::menu::ContextMenuExt::context_menu` 挂菜单；**有选区才给**「复制」项（`PopupMenuItem::on_click` 里读窗口选区写剪贴板），无选区时返回空菜单、不弹出（对齐 Tauri2 `onContextMenu` 的 `if (!text) return`）。关闭菜单、归还焦点由组件负责。 |
| 关闭自动换行 → 横向滚动 | 不再用省略号截断：外层新增横向滚动视口（`overflow_hidden` + `track_scroll`），虚拟列表按内容宽显式布局（`list.w(content_w)`），`ScrollableMask::new(Axis::Horizontal, …)` 只吃横向滚轮、竖向滚轮继续交给虚拟列表，底部 `Scrollbar::horizontal` 显示横向条。行为对齐 Tauri2 的 `.logs{overflow:auto}` + `.logs.nowrap .ln{white-space:pre}`（整块日志共享一条横向滚动，而不是每行各滚）。 |
| 内容宽估算 | 尺寸表的每行现在同时记录「内容宽」（原来恒为 0），由显示文本逐字符估算：ASCII 0.6em、CJK / 全角 / emoji 1em、其余 1.08em（宁可略宽也不裁字）。宽度只在追加 / 覆盖 / 整表重建时增量维护，最宽的一行被裁掉时重扫一次；换行模式下宽度不进度量指纹，窗口改宽不再整表重算。 |
| 高亮统一 | 搜索命中与不可见字符标签都走 `SelectableText::highlights`（`HighlightStyle` 的 `color` / `background_color`），替代原来的分段 `<div>` 着色；标签不再单独占元素。纯函数 `body_render` 负责把命中区间换算到显示文本的字节下标，保证有序不重叠。 |

纯函数回归测试：`body_render_*`（命中换算、标签不参与命中、结尾符恒展开、区间有序不重叠）与 `char_width_estimate_*`。

验证：`cargo test --workspace --locked` 全绿（core 81 + app-gpui 67），`cargo check --workspace --locked` 零 warning，`cargo fmt --all` 已执行。
视觉 / 交互未截图确认（会话可能仍锁屏）：跨行拖选手感、Shift+滚轮 / 触控板横向滚动、右键菜单位置需人工走查。

## 2. 已接线的数据面

- core `Notifier` → `LogInbox`（16 ms 合并）→ `AppModel` 按会话 `sid` 分派 → 对应 `LogPanel`
  `append`；续写行按 `id` 覆盖，不追加。
- TX / SYS 行由外壳用 `serialtools_core::next_line_id()` 编号，与 core 共用计数器。
- 连接 / 断开 / 端口枚举 / 循环发送 / 暂停 / 清屏 / 录制，均经由 `AppModel` 调 `Registry`。
- 配置：`patch_*` → `schedule_persist`（节流）→ `save_config_now`，字段与 Tauri2 共用 `serialtools.json`。

## 3. 已知问题

1. ~~`parse_hex` 单测失败~~ **已修**：参照实现 `parseHex` 对末尾单 nibble 不报错
   （`"123"` → `0x12, 0x03`），原测试断言写错了。解析逻辑已移入
   `core::hex`，两端共用并有单测（`crates/core/src/hex.rs`）。
2. ~~51 条 warning / `crossbeam-channel` 无引用~~ **已清**：`cargo check` 零 warning，
   `crossbeam-channel` 已从 workspace 与 core 移除；`cargo fmt` 一次性归一化。
3. **接收选项此前没接到日志面板**：`patch_recv` 只更新了 core 与配置，
   `LogPanel.recv` 一直是默认值，导致 HEX / 时间戳 / 自动换行开关不生效。
   现在 `panel_for` 与 `patch_recv` 都会同步 `set_recv_options`（第二轮修复）。
4. 图标：`gpui-kit` 的 `IconName` 由构建脚本生成，只认已内置的 svg；
   自定义图标要放进 assets 再走 `Icon` 组件，别直接枚举猜名字。
5. `gpui-base` 的 `Input` 无 `.tooltip()`，图标按钮的 tooltip 已暂时去掉（`widgets.rs`），
   需要提示时用自绘浮层。
6. **工具链**：`gpui-pre` 0.3.16 用到 `trim_prefix` / `drop_guard`，Rust 1.95 编译失败；
   实测 1.100.1 通过。`Cargo.toml` 的 `rust-version` 已改为 `1.100`。
7. **MSVC 环境不要手抄目录**：只设 `INCLUDE` / `LIB` 很容易漏项，链接会报
   `LNK1104: 无法打开文件 msvcrt.lib`；按 `AGENTS.md` 用 `vswhere` + `vcvars64.bat` 一次性导入。
8. **搜索状态不持久化**（与 Tauri2 一致）：查询、三个开关、筛选开关都是面板内的临时状态；
   切换会话时随面板各自保留，退出重启后清空。
9. **搜索是每键 O(n)**：`apply_search` 会整表重算命中行（30 万行时有明显延迟风险），
   见 §4 第 3 条。
10. **不可见字符标签外观略变**：改用 `HighlightStyle` 后标签与正文同字号、无左右内边距
    （Tauri2 是 0.86em + `padding: 0 4px`）。要完全还原得在文本 run 里混排不同字号，
    那就得放弃 `SelectableText`（正文就不能跨行选中复制），当前按「可选中优先」取舍。

## 4. 下一步建议顺序

1. Windows 真机走查：中文 / 微软拼音候选框 / 115200 连续接收 / 30 万行滚动帧率 /
   无边框拖拽与 Snap Layouts（对应重构方案 §5 的 P1 五项硬指标）。
2. 视觉对齐：拿 Tauri2 截图逐栏比对间距/字号（`theme.rs` 设计令牌够用，缺的补令牌）。
   侧栏 / 标题栏折叠 / 主题切换的图标已与 Tauri2 同源；剩下的差异是标题栏 logo
   （Tauri2 是「S 形描边 + 青色圆点」的彩色 SVG，GPUI 的 `paint_svg` 按 alpha 遮罩单色渲染，
   要还原需要自定义绘制或双层叠色）与窗口最小化/最大化/关闭（仍用 `gpui-kit` 图标）。
3. 搜索性能复核：30 万行下每键重算过滤表（O(n) 正则匹配）的输入延迟；
   若超预算，可加 60~120 ms 防抖，或把 `runs()` 的字符串分配改成借用切片。
4. 性能复核：满速 10k 行/秒下日志面板帧预算、虚拟列表尺寸表 `Rc` 复用是否仍命中。
5. 收尾：release 构建体积 / 冷启动对比 Tauri2，图标与 manifest 打包。

## 5. 构建（照 `AGENTS.md`）

```powershell
cd D:\Projects\SerialTools\GPUI
.\build.ps1            # debug，产物复制到 dist\serialtools-gpui.exe
.\build.ps1 -Release   # 发布
cargo test             # 需先装配 MSVC 环境，见 AGENTS.md
```

脚本自己探测 VS（`vswhere` → `vcvars64.bat`），并用 `cargo metadata` 查真实 target 目录，
不假设本机路径。产物：`GPUI\dist\serialtools-gpui.exe`。
判定成败看 `$LASTEXITCODE`，不要用 `tail` 截断输出。
