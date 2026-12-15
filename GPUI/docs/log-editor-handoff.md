# 日志视图选区 · 交接文档

> **最终状态（2026-12-14）**：只读 `Editor` 路线经实测**否决**，未接线；
> 日志视图回到「虚拟列表 + 每行自绘」，选区改为自绘的**终端式选区**
> （`views/log_selection.rs` + `views/log_panel.rs`），已通过端到端走查。
> 本文前 8 节记录 Editor 路线的原型、压测与踩坑（仍有参考价值），
> 第 9 节是最终方案与结论。

## 1. 背景

现有 `views/log_panel.rs` 用 `v_virtual_list` + 每行一个 `SelectableText` 渲染日志：

- 所有行共用一个 `TextSelectionHandle` 时，`SelectableText::paint` 每行只上报自己的 run，
  投影文本随绘制顺序翻转，会触发 `window.refresh()` 循环（拖选卡顿、复制只拿到最后一行）；
- 改成每行独立句柄并由面板持有后，卡顿和复制问题缓解，但下行拖选仍会闪：
  锚点行滚出可视区、自动滚动的命中框滞后，都会让选区整段消失。

结论：这不是再打几个补丁能稳定解决的问题，而是渲染模型（“每个列表项一个选区参与者”）
与 GPUI window selection 的假设不一致。

## 2. 原型

- 代码：`GPUI/crates/app-gpui/examples/editor_log.rs`
  - `cargo build -p serialtools-gpui --example editor_log --release`
  - 产物：`D:\tools\cargo-target\release\examples\editor_log.exe`
  - 不依赖正式代码，不改现有日志视图。
- 运行参数（环境变量）：

| 变量 | 默认 | 说明 |
|---|---|---|
| `PROTO_LPS` | 10000 | 每秒追加行数；0 = 只预填不追加 |
| `PROTO_TICK_MS` | 16 | 追加定时器周期；1 = 模拟 1ms 一帧 |
| `PROTO_FILL` | 0 | 启动预填行数 |
| `PROTO_CAP` | 0 | 保留行数上限；0 = 不裁剪 |
| `PROTO_TRIM_EXTRA` | 0 | 超出上限多少行才裁一次 |
| `PROTO_TRIM_DELETE` | 0 | 1 = 用范围删除裁头；0 = `set_value` 整体重建 |
| `PROTO_WRAP` | 1 | 软换行 |
| `PROTO_FOLLOW` | 0 | 强制跟随底部 |
| `PROTO_LINENO` | 1 | 显示行号 |
| `PROTO_REBUILD_S` | 0 | 每隔 N 秒用 `set_value` 整体重建一次（回收 undo 历史），0 = 关闭 |
| `PROTO_STDOUT` | 1 | 每秒把统计打到控制台，便于离线分析内存曲线 |

- 快捷键：`Space` 暂停/继续，`F` 跟随，`S` 选区期间是否暂停追加，`R` 立即重建。

原型已包含：
- 只读 `Editor` + 行号 + 软换行，高度铺满窗口；
- 时间戳 / 方向 / 正文分色（`InputHighlighter`，见 §3.3）；
- 严格行数上限（范围删除裁头）；
- 统计：追加行/秒、批耗时、裁头耗时、FPS、选区长度、`styles()` 调用次数 / 字节 / 最大范围。

## 3. 已验证的技术结论

### 3.1 写入与裁头

公开 API 没有 `delete_range` / `replace_range`（内部的 `replace_text_in_ranges` 是
`pub(crate)`），但可以组合：

```rust
// 追加：光标移到末尾后插入
state.set_selected_range(len..len, cx);
state.insert(batch, window, cx);

// 删除头部 [0, n)
state.set_selected_range(0..n, cx);
state.replace("", window, cx);
```

- `insert` / `replace` 内部会临时放开 `readonly`，只读编辑器也能程序化写入；
- 追加到末尾后视图自然跟随（不需要手工算 `content_height`）；
- **裁头不要用 `set_value` 整体重建**。

实测（3000 行窗口，10k 行/秒，debug）：

| 裁头方式 | 追加速率 | 裁头耗时 | FPS |
|---|---|---|---|
| `set_value` 整段重建 | 3,357 行/秒 | 22.8 ms/批 | 21 |
| `set_selected_range(0..n)` + `replace("")` | 10,006 行/秒 | 0.4–0.5 ms/批 | 43 |

### 3.2 着色不能用 TextDecorationCollection

`TextDecorationCollection::append` 会重建集合索引，且绘制期按整份装饰列表处理。
3000 行约 9000 条装饰时，10k/s 下直接崩到 1.6k～5k 行/秒、FPS 0.2～0.5；
把装饰提交节流到 1 秒一次也几乎没有改善（瓶颈在绘制，不在追加）。

### 3.3 着色走 InputHighlighter

`InputHighlighter::styles(range)` 只对编辑器请求的**可见字节范围**调用，
不在内存里保存逐行装饰：

- `update` 里保存 `Rope`（ropey 的 clone 共享块，不复制正文）；
- `styles` 按固定列宽切分：时间戳 12 字节、两空格、方向 3 字节、两空格、正文；
- 自定义关键字（ERROR / INFO 等）在正文段内扫描即可，不需要固定样式段数。

实测 3000 行窗口、10k 行/秒：

| 构建 | 追加速率 | 批耗时 | 裁头 | FPS | styles |
|---|---|---|---|---|---|
| debug，着色 | 9,545 行/秒 | 4.2 ms | 0.5 ms | 27.8 | 48–51 次/秒，约 2.9 KB/次 |
| release，着色 | 10,004 行/秒 | 0.5–0.6 ms | 0.1 ms | **47.7** | 48–51 次/秒，约 2.9 KB/次 |
| release，不裁剪（18.1 万行） | 9,991 行/秒 | 0.3–0.4 ms | — | **50.7** | 149 KB/秒，约 2.9 KB/次 |

`styles` 每次约 2.9 KB，确认只请求可见区。**release 下 10k 行/秒 + 着色 ≈ 48–51 FPS，
不需要自适应间隔着色**；debug 数据不具代表性。

### 3.4 真实场景

按 1ms 一帧（约 1k 行/秒）模拟：debug 下 986 行/秒、批耗时 1.5–1.7 ms、FPS 49.2。
真实串口速率远低于 10k/s，着色与严格行数上限都绰绰有余。

### 3.5 撤销历史与内存

`EditorState` 的每个变更都会进 `UndoManager`（`gpui-base/src/input/base/undo_manager.rs`）：
最多保留 **1000 条事务**，每条事务里的 `Change` 会保存 `old_text` / `new_text`
的**正文拷贝**。`insert` 与 `set_selected_range + replace("")` 都不清历史，
唯一能清的是 `set_value`（内部 `undo_manager.clear()`）。

实测（release，3000 行上限窗口，`K32GetProcessMemoryInfo` 采私有字节，控制台每秒采样）：

| 场景 | 稳态内存 | 峰值 | 一次重建回收 | 重建耗时 | FPS |
|---|---|---|---|---|---|
| 空编辑器（基线） | 77.5 MB | 100.7 MB | — | — | — |
| 10k 行/秒，连续 5 分钟（≈300 万行，仅留 3000） | 101.6→103.5 MB（平稳） | 123.3 MB | — | — | 48–58 |
| 10k 行/秒 + 每 20 s 重建 | 重建后 83.4 MB | 128.6 MB | **19.8 MB** | 3.3 ms | 46–58 |
| 1k 行/秒 + 每 25 s 重建 | 重建后 86.3 MB | 101.7 MB | **6.1 MB** | 3.4 ms | 45–59 |

结论：

- 历史**有界**：10k 行/秒约 20 MB、1k 行/秒约 6 MB；5 分钟连续追加 300 万行后内存平稳，
  没有泄漏，只受 1000 条事务封顶约束。
- 只读编辑器里 Ctrl+Z 会被 `replay_history` 开头的 `is_editable()` 挡掉（什么都不发生），
  这份历史对用户没有价值——但也不值得为它付周期性重建的代价。
- **不做周期性重建**；只在「清空 / 加载历史文件」这类本来就要整体替换的时机重建。

### 3.6 一次性 set_value 大文档的峰值

| 载入方式 | 30 万行稳态 | 峰值 |
|---|---|---|
| 渐进 insert（10k 行/秒累加到 30 万） | 163.3 MB | 166.7 MB |
| 一次性 `set_value` | 154.0 MB | **731.0 MB** |

`set_value` 的瞬时峰值约 4 KB/行（3000 行一次性 `set_value` 时峰值也比基线高 11.7 MB，
比例一致）。**载入 30 万行历史文件必须分批 insert**，不能一次性 `set_value`。

顺带测得：30 万行稳态约 86 MB（正文约 27 MB，其余是 rope / 显示映射，
约 200 B/行），渐进追加全程 FPS 约 59。

### 3.7 两个真实崩溃（已修）

接入正式视图后，两个 TCP 会话互灌数据、来回切 tab 时连续踩到两个问题：

1. **隐藏 tab 差量重放**（卡死后 abort，事件日志 `ucrtbase.dll` / `0xC0000409`）。
   不在当前 tab 的面板不会被渲染，但 16 ms 合并窗口仍在攒差量。逐条排队会让一个
   隐藏几分钟的面板攒出上万条 `Append`，切回来那一帧全部重放——每条都按
   `from..缓冲末尾` 重新插入，同一条尾巴被反复追加，文本指数膨胀。
   改为**就地合并**的 `Pending { rebuild, head_drop, replace[], append_from, wrap }`，
   覆盖项超过 256 个直接退化成整篇重建；应用前若「投影行数 > 缓冲行数」也强制重建。
2. **行内偏移 u16 回绕**（`byte index is not on a char boundary`）。
   `LineSpan` 的 `body_off` / `eol_off` 原来用 `u16`，而 HEX 正文很容易到几十 KB
   （关断帧时一条记录能累积到 MB 级），回绕后高亮去切 UTF-8 字符中间。
   偏移一律改成 **u32**；`styles()` 里切片前再查 `is_char_boundary` 与越界，
   不合法就跳过该段上色（paint 里 panic 会直接 abort）。
   另外加了自愈：应用差量后若「投影结束字节 ≠ 文档长度」，下一帧整篇重建。

调试日志：`SERIALTOOLS_DEBUG_LOG=1`（或文件路径）启动后，`flush` / `apply` /
裁头 / 追加 / 重建 / 每秒渲染快照 / panic 位置与回溯都会写进
`%TEMP%\serialtools-gpui.log`。

## 4. 待定的产品决策

| 决策 | 选项 | 建议 |
|---|---|---|
| 时间戳 / 标签是否并入文本 | 并入（单文档选区的前提）/ 保留独立列 | **并入**；用等宽空格对齐列，标签用颜色 + 底色 |
| 复制是否带前缀 | 带 / 不带 / 两种都给 | **默认带**（与所见一致）；右键菜单加“复制正文”，按行剥离 12+2+3+2 前缀 |
| 行号是否保留 | 显示 / 关闭 | **默认关闭**（`line_number(false)`），设置页可开 |
| RX/TX 行底色 | 整行平铺 / 细缝 / 不做 | `LineDecoration` 只能整行平铺、无上下细缝；建议先接受平铺，或只给标签底色 |
| 选区期间是否暂停显示更新 | 暂停 / 继续追加 | 建议**暂停显示、继续接收**（原型默认），避免追加打断拖选 |
| 撤销历史是否周期性清理 | 清 / 不清 | **不清**：实测有界（10k 行/秒约 20 MB），只读下用户也用不到 |
| 载入历史文件的方式 | 一次性 `set_value` / 分批 insert | **分批 insert**：一次性 `set_value` 30 万行峰值 731 MB |
| 搜索 | Editor 内置 Ctrl+F / 接现有搜索栏 | 先用内置，后续统一搜索时再接自定义 |
| Tauri2 是否同步 | 同步 / 只改 GPUI | 建议 **GPUI 先行**，Tauri2 保持现有 DOM 实现，接受视觉分叉 |

## 5. 接入正式视图（已落地）

`views/log_editor.rs` 已替换 `model.rs` 里的 `Entity<LogPanel>` 接线；旧列表实现
（`views/log_panel.rs`）保留编译、不再接线，作为拖选 / 复制出问题时的对照与回退。

实现要点：

- **差量队列**：合并窗口（16 ms，`LogInbox`）只更新 `LogBuffer` 并把差量合并进
  `Pending { rebuild, head_drop, replace[], append_from, wrap }`；`EditorState` 的编辑 API
  需要 `&mut Window`，所以真正的文本编辑发生在 `render` 里。应用顺序固定为
  裁头 → 覆盖 → 追加（下标都按「裁头后的缓冲」算）。
  **必须就地合并**：面板所在 tab 没被渲染时，合并窗口仍在攒差量；逐条排队会在
  切回来那一帧把上万个 `Append` 全部重放（尾巴反复追加 → 内存暴涨 → abort，
  事件日志表现为 `ucrtbase.dll` / `0xC0000409`）。覆盖项超过 256 个直接退化成整篇重建。
- **行结构**：`LineSpan { start, end, ts_len, body_off, eol_off, dir }` 与缓冲一一对应；
  行文本是 `{ts}␣␣{dir 补齐 3 列}␣␣{body}{eol 标签}\n`，所以着色只需按固定列偏移切。
  续写行（同 id 重发整行）按 `start..end` 整行替换；行尾换行符也算在行区间内。
- **裁头**：删 `spans[n-1].end` 字节，剩余 span 整体左移；非贴底时滚动位置右移
  `n × line_h` 补偿，选区按删除字节数前移。
- **重建**：`set_value("")` 后按 `REBUILD_CHUNK_LINES`（2000 行）分批 `insert`；
  不可见字符 / HEX / 时间戳开关、清屏、首次渲染都走它。
- **显示类开关**：都靠整篇重建实现，不做逐行重写。
- **着色**：`InputHighlighter::styles` 只对可见字节范围调用，按 `LineSpan` 二分定位；
  正文里的搜索命中切成「正文段 / 命中段」交替的互不重叠区间。
  结尾符统一用 `invis_tag_*` 一套配色（列表版是 CR / LF 分开配色）。
- **搜索**：工具栏的区分大小写 / 全字 / 正则与高亮已接回；**「只显示命中行」这轮没做**
  （单文档下需要整篇重建，性能代价与续写行维护都不划算），过滤器按钮已从新工具栏移除。
- **字号**：`theme::install` 里把组件的 `mono_font_size` 绑到 `settings.log_font_size`，
  编辑器按主题取字号，因此 Ctrl+滚轮与设置页字号对日志生效
  （副作用：HEX 输入框等等宽控件跟着变）。
- **行号**关闭（`line_number(false)`）；等宽字体沿用 `theme::mono_family`。

暂缓 / 未做：

- 「只显示命中行」筛选（见上）。
- 行淡色底（`density.log_tint`）：Editor 里没有逐行背景层，需要 `LineDecoration` 或自绘。
- 「复制正文」右键项（目前用编辑器自带右键菜单的复制，带前缀）。

## 6. 风险与未验证项

- **拖选 / 复制只做了人工路径**：这台机器 GPUI 不接收注入的鼠标事件，无法自动化验证；
  需要手动试：向下拖选、向上拖选、拖到边缘自动滚动、`Ctrl+A`、`Ctrl+C`、右键复制。
- **数据面只做了单元测试与空窗口冒烟**：追加 / 覆盖 / 裁头 / 重建的字节对齐有纯函数单测，
  但「接上真实串口满速跑 + 同时拖选」还需要人工走查。
- **撤销历史**：已实测（§3.5），有界且用户碰不到，不需要处理。
- **载入大文件**：一次性 `set_value` 30 万行峰值 731 MB（§3.6），重建已改成分批 insert。
- **中文 / IME / 超长行 / 窗口缩放 / 高 DPR** 未在原型里覆盖。
- **内存**：严格 3000 行稳态约 103 MB、30 万行约 163 MB（含编辑器基线与字形缓存），已实测。
- **视觉分叉**：并入文本后，标签不再有圆角胶囊，列对齐依赖等宽空格；
  若必须保留胶囊/细缝，需要自绘背景层，成本另算。
- **与 Tauri2 的等价性**：行为可以一致，像素外观会开始分叉。


## 7. 验收基准

- release 构建，1k 行/秒（1ms 一帧）：≥ 55 FPS；
- release 构建，10k 行/秒：≥ 40 FPS（实测 48–58）；
- `styles()` 每次请求 < 5 KB（确认只算可见区）；
- 严格 3000 行上限 + 10k 行/秒，连续 5 分钟：内存平稳（实测 101.6–103.5 MB，无 creep）；
- 严格行数上限下，连续跑 30 分钟：行数稳定、内存稳定、拖选不闪、复制内容完整。


## 8. 原型提交记录（分支 `proto/editor-log`）

- `8772a26` 只读 Editor 日志原型与高频追加压测
- `448f0a2` 裁头改用范围删除（set_selected_range + replace）并压测
- `67699a2` 日志时间戳/方向/正文着色，编辑器铺满高度
- `62ac8ee` 日志着色改用 InputHighlighter，压测 10k 行/秒
- `3e63b2b` 支持自定义追加周期，实测 1ms 一帧场景
- `101687f` 统计 styles 请求范围，补 release 压测数据

## 9. 最终方案：虚拟列表 + 终端式选区（已落地）

### 9.1 为什么否决 Editor

Editor 的原型性能没问题（release 10k 行/秒仍有 48–58 FPS），问题出在**模型**：

- `EditorState` 是**光标驱动视口**，日志是 append-only 流。要「贴底跟随」就得每帧
  把光标写到末尾，而拖选又要用光标表达选区 —— 两者抢同一个状态，只能靠
  `settle_follow` / 拖选期间暂停应用差量之类的补丁互相避让；
- 裁头（删头部字节）会让光标与滚动位置全部错位，补偿逻辑越堆越多；
- 选区、滚动、跟随、追加四件事耦合在一个状态机里，每修一个现象就可能破坏另一个，
  实测下来是「一直打补丁」而不是收敛。

Zed 自己的终端面板也是 **GPUI + 自绘网格**，没有用 Editor。日志与终端同构
（只有查看 / 滚动 / 选择 / 复制，不编辑），因此按终端的方式做。

### 9.2 选区模型

`views/log_selection.rs`：

- 端点存**缓冲坐标** `Pos { row, col }`，`col` 是「该行显示文本」（正文 + 不可见字符
  标签 + 结尾符标签）的**字节**列；时间戳与方向标签不属于选区，复制天然排除；
- `ordered()` 归一化，`range_in_row(row, len)` 给出行内区间，`copy_text` 按行拼
  （首尾行按列截断，列号向前吸附到字符边界，多字节安全）；
- `on_evict(n)` 在缓冲头部被裁剪时把行号上移，整段都被裁掉才作废选区。

选区的生命期规则：HEX / 不可见字符 / 自动换行开关变化（显示文本重排）、
搜索或「只看命中」变化（显示行整批换）、清空日志 → 直接作废；单纯追加、滚动、
滚动到别处都不影响。

### 9.3 命中测试与绘制

- `pos_at(point)`：`content_y = point.y - 视口顶 - 纵向偏移`，按 `size_vec` 累加行高
  定位行（`row_at_content_y`，越界向首/末行吸附）；`content_x` 再减去横向偏移与
  `text_left()`（左内边距 + 时间戳 + 方向标签 + 间距）；
- `pos_in_text`：先按 `line_h` 定位视觉行（换行模式下按 `chars_per_line` 折算成段内
  字符下标），再在段内用 `col_in_line` 取「离字符中心最近」的边界；
  字符宽度用与行高估算同源的 `char_em`；
- 正文用 `StyledText::with_highlights` 渲染，选区底色作为 `background_color` 叠到
  搜索命中上（`overlay_selection` 负责切开相交区间并补齐空隙，
  输出必须**有序且不重叠**，否则 `with_highlights` 会 panic）。

### 9.4 交互

- 左键按下 → `track_focus` 拿焦点 + 重建塌缩选区；拖动由 `on_mouse_move` 更新焦点；
  `on_mouse_up` 结束；
- 指针进入视口上下 20 px 内时，16 ms 心跳（`start_drag_ticker`）持续滚动并重算焦点，
  松开鼠标丢弃 `Task` 即取消；
- `Ctrl+C` 与右键「复制」都走 `copy_text`。右键菜单的闭包拿不到面板状态，
  复制文本在 `render` 里就预先算好带进闭包。

### 9.5 验证

- 单元测试（`cargo test --workspace`：core 85 + app-gpui 98）：`row_at_content_y` /
  `pos_in_text` / `col_in_line` / `hard_lines` / `overlay_selection`（含穷举区间组合的有序性回归）
  / `LogSelection` 的复制与裁剪修正；
- 端到端走查：发送区连发 3 条（无连接 → SYS 行「尚未建立连接」）→ 日志区跨行拖选
  → `Ctrl+C` → 剪贴板内容为这三行文本；
- 压力走查：TCP 服务端连通后开 10 ms 定时发送，日志滚 20+ 页、连续 3 次拖到视口
  底部边缘触发自动滚动，进程存活；期间右键菜单「复制」可用、剪贴板拿到日志正文。

### 9.6 这轮修掉的两个崩溃（都是本方案自身引入的）

1. **边缘自动滚动的 `f32::clamp` panic**（用户报的「定时发送时滚动/选择卡死然后崩溃」）。
   现场：事件日志 `0xc0000409` / BEX64；开 `SERIALTOOLS_DEBUG_LOG=1` 后日志里是
   `PANIC .../num/f32.rs: f32.rs:1665:9: min > max, or either was NaN. min = 63909.5, max = 0.0`。
   成因：`(cur + step).clamp(max_offset, 0.0)`，而 `ScrollHandle::max_offset()` 在内容高已量到、
   视口高还是 0 时会返回**正数**，`min > max` 直接 panic；release 的绘制/事件期 panic 是
   fail-fast abort，所以用户侧只看到「卡死 + 进程消失」。修法：先把下界压到 0
   （`max.min(0.0)`）再夹紧。
2. **选区高亮区间乱序**。`overlay_selection` 原先把「选区剩余尾巴」追加在末尾，
   当选区落在两段高亮之间（典型：正文只有行尾 CRLF 标签高亮）时输出乱序，
   `StyledText::compute_runs` 的 `range.start - ix` 下溢 → `text.get()` 失败 → panic。
   修法：按「已铺到哪」单向推进，并补了穷举区间组合的有序性单测。

顺带修掉一个性能问题：右键菜单的复制文本原先在 `render` 里每帧预拼（大选区每帧几十 MB，
表现为定时发送时滚动卡顿）；现在渲染时只判断「有没有选区」，文本在点击回调里用 `Entity` 现取。

### 9.7 换方向：改用 GPUI 原生列表（当前实现）

`v_virtual_list` + 手接 `Scrollbar` 的组合踩了两个系统性坑：滚动条数据源是元素回写的
`ScrollHandle`（布局未稳定时 `max_offset` 异常 → 偏移越界 → 滑块被顶出视口），贴底跟随要自己
实现（`is_at_bottom` 判错 → 滚动被拽回）。现在换成 GPUI 原生 `list()` + `ListState`：

- 行高由列表测量（`list()` 的 `render_item` 直接返回行元素，不再自己维护 `size_vec`）；
- 贴底跟随由 `FollowMode::Tail` 负责，滚轮上滚自动暂停、滚回末尾自动恢复；
- 滚动条用 `Scrollbar::vertical(&list_state)`（`ListState` 实现了 `ScrollbarHandle`，
  内容高实时计算），滑块最小 40px；
- 追加用 `list.splice(item_count..item_count, n)`、裁头 `splice(0..evicted, 0)`、
  续写行 `remeasure_items(ix..ix+1)`；**过滤模式下每批直接 `reset(row_count())`**
  （显示行与缓冲行不是一回事，逐行推算不划算）；
- 命中测试用 `ListState::bounds_for_item(ix)` 问「这一行在窗口里的矩形」，列仍由
  `pos_in_text` 估算；行渲染闭包拿不到 `&self`，所以行数据与样式打包成 `RowCtx`
  （`buffer` / `filter_index` 用 `Rc<RefCell<_>>` 共享）。

实测（50ms/行持续灌数据）：跟随紧贴 RX/38、右侧滑块可见、跨行拖选高亮正常、进程稳定。

### 9.8 现状与遗留

- `views/log_editor.rs` 已删除：该原型已被 `log_panel.rs` + GPUI 原生列表取代，
  文档仅作历史记录，不要再恢复这个模块；
- 未覆盖：30 万行裁头区间的手感复核；关闭自动换行 + 超长行的命中精度
  （列宽是估算值，误差在一个字符内）；关闭断帧导致单条记录累积成 MB 级文本时，
  整行渲染与排版本身仍会变慢（既有问题，与列表实现无关）。
