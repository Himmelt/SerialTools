# 只读 Editor 日志视图 · 交接文档

> 状态：原型已验证（分支 `proto/editor-log`），尚未接入正式日志视图。
> 目标：用 gpui-kit 的只读 `Editor` 替换现有“每行一个 SelectableText”的日志列表，
> 让拖选 / 复制 / 光标走单一文本文档，彻底消除 window selection 在虚拟列表上的边界问题。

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

## 5. 接入正式视图的改造点

1. 新增 `views/log_editor.rs`（建议保留旧 `LogPanel` 作为回退开关）：
   - `EditorState` + `LogHighlighter`；
   - 数据面：`LogInbox` 批次 → 拼批次文本 / 行元数据 → `insert`；
   - 严格行数上限：`cap` + 范围删除裁头；暂停时缓存批次、恢复时一次补发；
   - 清屏：`set_value("")`。
2. 复制：默认 `Ctrl+C` / 右键“复制”带前缀；新增“复制正文”（按行剥离前缀）。
3. 搜索：先接 Editor 内置 `Ctrl+F`；现有搜索栏的区分大小写 / 全字 / 正则 / 只看命中，
   后续通过 `set_search_query` 等 API 或自定义搜索框接回。
4. 行号 / 底色 / 字体：行号默认关；行底色按方向用 `LineDecoration`；
   等宽字体沿用 `theme::mono_family`。
5. 快捷键与工具栏：暂停 / 录制 / 导出 / 清空 / 历史文件等动作保持不变，
   只把“渲染与选区”换成 Editor。
6. 配置：新增字段必须可选、带默认值，与 Tauri2 共用 `serialtools.json` 的约定不变。

## 6. 风险与未验证项

- **拖选 / 复制只做了人工路径**：这台机器 GPUI 不接收注入的鼠标事件，无法自动化验证；
  需要手动试：向下拖选、向上拖选、拖到边缘自动滚动、`Ctrl+A`、`Ctrl+C`、右键复制。
- **撤销历史**：已实测（§3.5），有界且用户碰不到，不需要处理。
- **载入大文件**：一次性 `set_value` 30 万行峰值 731 MB（§3.6），接入时必须分批 insert。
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