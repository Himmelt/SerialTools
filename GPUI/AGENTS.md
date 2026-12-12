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
│   │   └── src/{serial,net,io,frame,lines,logfile,config,codec,state,hex}.rs
│   └── app-gpui/           # GPUI 外壳
│       ├── src/main.rs     # 装配入口
│       ├── src/window.rs   # AppShell、无边框窗口、关闭拦截、快捷键
│       ├── src/title_bar.rs# 自绘标题栏
│       ├── src/layout.rs   # 三栏布局 + LayoutHost 槽位
│       ├── src/model.rs    # AppModel 状态中心（会话 / 发送 / 配置 / 录制）
│       ├── src/theme.rs    # 设计令牌 + 主题应用
│       ├── src/components/ # 基础组件封装（button/card/input/select/switch）
│       └── src/views/      # 六个区域 + 日志缓冲/收件箱 + 纯函数 util
└── docs/gpui-refactor-plan.md
```

依赖方向单向：`app-gpui → core`。core 不感知外壳。

## 构建

工具链：Rust stable（**1.100+**；`gpui-pre` 0.3.16 用到 `trim_prefix` / `drop_guard`，
1.95 实测编译失败）、MSVC、Windows SDK。
渲染后端是 Direct3D 11（feature level 11.0）。

PowerShell 工具里不能调 `cmd.exe`，因此**手动装配 MSVC 环境**（用 Bash 工具跑 cargo）：

```bash
export PATH="/d/Program Files/Microsoft Visual Studio/18/Community/VC/Tools/MSVC/14.52.37025/bin/Hostx64/x64:/c/Program Files (x86)/Windows Kits/10/bin/10.0.22621.0/x64:$PATH"
export INCLUDE='D:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC\14.52.37025\include;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\ucrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\um;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\shared;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\winrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.22621.0\cppwinrt'
export LIB='D:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC\14.52.37025\lib\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.22621.0\ucrt\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.22621.0\um\x64'

cd D:/Projects/SerialTools/GPUI
cargo build                       # debug
cargo build --release             # 发布
cargo test                        # core 47 项 + app-gpui 18 项
```

`target` 被全局 cargo 配置重定向到 `D:\tools\cargo-target`，产物在
`D:\tools\cargo-target\debug\serialtools-gpui.exe`（**不是** `GPUI/target/`）。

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
- **字体走主题**：日志等宽字体用 `theme::mono_family(cx)`，不硬编码字体名。
  Windows 的 DirectWrite 回退只查系统字体集合，内嵌字体作 fallback 命不中。
- **纯逻辑与 UI 分离**：不依赖 GPUI 的逻辑放 core，可直接单测。

## 已踩过的坑

| 现象 | 处理 |
|---|---|
| `open_window` 返回 `Task<Result<..>>` | 用 `.detach()`，**不能** `.expect()`（官网示例已过时） |
| `gpui_kit::init` 之前调 `cx.design()` panic | 主题必须在 `init` 之后应用 |
| 组件图标渲染为空白 | 入口必须 `.with_assets(gpui_kit::assets::Assets)` |
| `jiff::Zoned` 找不到 | jiff 1.x 的类型名是 `ZonedDateTime`；`Offset::seconds()`（不是 `seconds_since_utc`） |
| 编译"成功"但其实失败 | 不要用 `tail` 截断判断成败，看退出码：`cmd 2>&1 \| tail -30; echo "EXIT=${PIPESTATUS[0]}"` |
| PowerShell 跑 cargo 报 `NativeCommandError` | stderr 里的 `Compiling` 被误判成错误；用 Bash 工具跑 cargo |

## 当前进度

已完成：core（连接 / 帧组装 / 日志落盘 / 配置 / 编码 / HEX，53 测试）、窗口与标题栏、
三栏布局、主题与基础组件、六个视图区域（左栏 / 发送区 / 侧栏 / 右栏 / 设置页 / 确认框）、
`AppModel` 状态中心、数据面接线（`LogInbox` 16 ms 合并）、关闭拦截、快捷键。

验证状态：`cargo test` 全绿（core 53 + app-gpui 31），`cargo check` 零 warning，
`cargo fmt --check` 通过。

待补：Windows 真机走查（中文 / IME / 满速日志 / 30 万行滚动 / Snap Layouts）、
与 Tauri2 的逐栏视觉比对、release 体积与冷启动测量、打包（图标 + manifest）。
