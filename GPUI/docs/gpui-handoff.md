# GPUI 重构 交接备忘

> 状态：**暂停点**（2026-12-12）。本轮把 `views/` 六个区域 + 状态中心 + 数据面全部铺开，
> 代码已落盘并可编译；最后一次全量 `cargo build` 成功，`cargo test` 47 + 35/36 通过
> （`views::util::tests::parse_hex_rejects_bad_input` 失败，见「已知问题」）。
> 收尾时按用户要求**未再编译**，改动为原样提交。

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
| `views/widgets.rs` | 面板共用小部件（段标题、行标签、图标按钮、胶囊等） |
| `views/util.rs` | 纯函数：HEX 解析/格式化、端口名格式化、时间戳等（带单测） |

改动：`model.rs` 配套的 `window.rs`（AppShell 装配、事件订阅、快捷键、关闭拦截）、
`layout.rs`（四个槽位接到真实视图）、`main.rs`（`AppModel` 装配）、
`views/mod.rs`、`views/log_panel.rs`（对外暴露 palette/常量）、
`core/src/lib.rs`（`next_line_id()` 再导出）、`core/src/types.rs`（补 `Default`/`Copy` 等便于外壳使用）。

## 2. 已接线的数据面

- core `Notifier` → `LogInbox`（16 ms 合并）→ `AppModel` 按会话 `sid` 分派 → 对应 `LogPanel`
  `append`；续写行按 `id` 覆盖，不追加。
- TX / SYS 行由外壳用 `serialtools_core::next_line_id()` 编号，与 core 共用计数器。
- 连接 / 断开 / 端口枚举 / 循环发送 / 暂停 / 清屏 / 录制，均经由 `AppModel` 调 `Registry`。
- 配置：`patch_*` → `schedule_persist`（节流）→ `save_config_now`，字段与 Tauri2 共用 `serialtools.json`。

## 3. 已知问题（下次先处理）

1. **`parse_hex` 单测失败**：`views/util.rs:200` 断言 `parse_hex("123").is_err()`，
   实现接受奇数长度（按半字节补零/截断）。先定语义：Tauri2 `utils.ts` 的 `parseHex`
   对奇数位是「报错」还是「补 0」，按参照实现改，再让两端一致。
2. **51 条 warning**（未使用 import / 未用参数为主）+ core `crossbeam-channel` 已无引用。
   等交互稳定后一次性 `cargo fix` + 手动清理。
3. 图标：`gpui-kit` 的 `IconName` 由构建脚本生成，只认已内置的 svg；
   自定义图标要放进 assets 再走 `Icon` 组件，别直接枚举猜名字。
4. `gpui-base` 的 `Input` 无 `.tooltip()`，图标按钮的 tooltip 已暂时去掉（`widgets.rs`），
   需要提示时用自绘浮层。

## 4. 下一步建议顺序

1. 修 `parse_hex` 语义并补测试（半小时内，先把红灯清掉）。
2. 交互补完：左栏「打开串口」后的禁用态、发送区回车发送、右栏预设双击填入草稿。
3. 视觉对齐：拿 Tauri2 截图逐栏比对间距/字号（`theme.rs` 设计令牌够用，缺的补令牌）。
4. 性能复核：满速 10k 行/秒下日志面板帧预算、虚拟列表尺寸表 `Rc` 复用是否仍命中。
5. 收尾：`cargo fix`、warning 清零、`cargo test` 全绿、release 构建体积对比 Tauri2。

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
