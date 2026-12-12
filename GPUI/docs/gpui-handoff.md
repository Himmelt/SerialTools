# GPUI 重构 交接备忘

> 状态：**第二轮完成**（2026-12-12）。第一轮把 `views/` 六个区域 + 状态中心 + 数据面铺开；
> 第二轮修掉红灯、补齐接收选项接线、清零 warning、跑通 `cargo fmt`。
> 当前 `cargo test` 全绿（core 53 + app-gpui 31），`cargo check` 零 warning。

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

## 4. 下一步建议顺序

1. Windows 真机走查：中文 / 微软拼音候选框 / 115200 连续接收 / 30 万行滚动帧率 /
   无边框拖拽与 Snap Layouts（对应重构方案 §5 的 P1 五项硬指标）。
2. 视觉对齐：拿 Tauri2 截图逐栏比对间距/字号（`theme.rs` 设计令牌够用，缺的补令牌）。
3. 功能追平缺口：日志搜索（Tauri2 的 `searchbox`：区分大小写 / 全字 / 正则 / 仅显示匹配 /
   高亮）目前尚未移植，是两侧最大的功能差异。
4. 性能复核：满速 10k 行/秒下日志面板帧预算、虚拟列表尺寸表 `Rc` 复用是否仍命中。
5. 收尾：release 构建体积 / 冷启动对比 Tauri2，图标与 manifest 打包。

## 5. 构建（照 `AGENTS.md`）

```powershell
$env:PATH="D:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC\14.52.37025\bin\Hostx64\x64;C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64;" + $env:PATH
$env:INCLUDE='D:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC\14.52.37025\include;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\ucrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\um;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\shared;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\winrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\cppwinrt'
$env:LIB='D:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC\14.52.37025\lib\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.22621.0\ucrt\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.22621.0\um\x64'
cd D:\Projects\SerialTools\GPUI
cargo build; cargo test
```

产物：`D:\tools\cargo-target\debug\serialtools-gpui.exe`。
判定成败看 `$LASTEXITCODE`，不要用 `tail` 截断输出。
