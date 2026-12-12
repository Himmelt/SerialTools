# GPUI 重构 交接备忘

> 状态：**第三轮完成**（2026-12-12）。第一轮把 `views/` 六个区域 + 状态中心 + 数据面铺开；
> 第二轮修掉红灯、补齐接收选项接线、清零 warning、跑通 `cargo fmt`；
> 第三轮补上日志搜索（Tauri2 侧最后一块功能缺口）。
> 当前 `cargo test` 全绿（core 65 + app-gpui 40），`cargo check` 零 warning。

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

## 4. 下一步建议顺序

1. Windows 真机走查：中文 / 微软拼音候选框 / 115200 连续接收 / 30 万行滚动帧率 /
   无边框拖拽与 Snap Layouts（对应重构方案 §5 的 P1 五项硬指标）。
2. 视觉对齐：拿 Tauri2 截图逐栏比对间距/字号（`theme.rs` 设计令牌够用，缺的补令牌）。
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
