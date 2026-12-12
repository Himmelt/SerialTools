# SerialTools GPUI 重构方案

> 状态：草案 v1 · 2026-12-12
> 依据：当前仓库代码实测统计 + GPUI 生态 2026-12 现状查证
> 结论先行：**可行，但必须分三段走，不允许一次性重写。**

---

## 0. 决策摘要

| 项 | 内容 |
|---|---|
| 目标 | 去掉 WebView2 运行时依赖；消除日志高频 IPC；单一语言、单一进程 |
| 非目标 | 新增业务功能；跨平台发布（macOS/Linux 暂不列为验收项）；移动端 |
| 框架选型 | `gpui` 0.3.x（2026-12-09 从 Zed 独立，Apache-2.0） |
| 组件库选型 | `gpui-kit` 0.13.x（Longbridge，75+ 组件，生产验证） |
| 迁移策略 | 先抽核（P0）→ 垂直切片（P1）→ 决策门 → 功能追平（P2）→ 打磨（P3） |
| 总工时 | 38–56 人日（单人，熟悉 Rust；首次用 GPUI 取上限或更高） |
| 硬决策门 | P1 结束时有 5 项硬指标（见 §6），任一不过则停在 P0，UI 保留 React |
| 最低系统基线 | Windows 10 1809+，Direct3D 11 feature level 11.0 |

**三条不可妥协的原则**

1. **核心 crate 不依赖 UI**：串口/TCP/UDP/日志逻辑与 GPUI 零耦合，可被任意外壳复用。
2. **双壳并行**：Tauri 版在整个迁移期保持可发布，配置格式与路径完全共用。
3. **不在 P1 之前写业务视图**：先用最小 demo 打通中文、IME、高频刷新三个死穴。

---

## 1. 现状盘点

### 1.1 代码资产（实测）

| 区域 | 规模 | 与框架的耦合 |
|---|---|---|
| 后端 `src-tauri/src/` | 2192 行（含 `tests.rs` 417 行） | 55 处 Tauri 调用 |
| 前端 `ui-react/src/` | 5694 行（TSX 3544 + 逻辑 1108 + CSS 942） | 强依赖 React/DOM |
| IPC 边界 | 30 个 command + 5 个事件 | — |
| Node 单测 | 371 行（帧组装/持久化/虚拟窗口） | 纯逻辑，可平移 |

**Tauri 调用点分布**（`grep -c tauri`）：

```
log.rs     18   ← 文件对话框 3 处、AppHandle 路径解析 15 处
window.rs  11   ← 无边框窗口控制、CloseRequested 拦截
config.rs   6   ← app_data_dir、目录选择
main.rs     5   ← 装配与命令注册
state.rs    4   serial.rs 3   io.rs 3   net.rs 2   webview2.rs 1
event.rs    1   codec.rs 1
tests.rs    0   ← 关键：核心逻辑已经与 Tauri 解耦
```

`tests.rs` 零引用说明：**环回自测不启动 Tauri，用本机 TCP/UDP 驱动同一套逻辑**。这是本次重构最重要的资产——移植的核心不是"重写逻辑"，而是"换外壳"。

### 1.2 真正的成本在哪里

| 工作类型 | 规模 | 占比判断 |
|---|---|---|
| 逻辑移植 | ~1000 行（`serial`/`net`/`io`/`codec`/`state`/`event`） | 20% |
| 界面重写 | 5694 行 TSX/CSS → 预计 7000–9000 行 Rust | **65%** |
| 外壳替换 | 窗口、对话框、打包（约 240 行） | 15% |

**结论：这是一次界面重写，不是一次后端迁移。** 后端已经足够干净。

### 1.3 为什么要重构（以及诚实的那一面）

动机，按可信度排序：

1. **WebView2 依赖**。`webview2.rs`（164 行）专门做运行时检测，这本身就是痛点证据：用户机器上缺失或版本异常时，应用起不来或白屏。
2. **日志通道的 IPC 开销**。当前每批日志都要 `serde` 序列化成 `number[]` 跨进程边界，30 万行场景下这是结构性开销，优化只能缓解不能消除。
3. **双语言维护**。同一套业务规则（帧组装、循环发送、持久化）在 `store.tsx` 与 Rust 侧存在职责暧昧。

诚实的反面：**当前版本没有阻塞性缺陷。** 最近一次提交是日志亚像素抖动修复，说明产品处在打磨期而非重构期。因此本次重构的正当性必须由"去 WebView2"和"长期维护成本"支撑，而不是"现在很卡"。如果 P1 验证后发现 GPUI 版本在目标机器上跑不动，**保住 P0 的架构收益、放弃 UI 重写**是完全可以接受的结果。

---

## 2. GPUI 生态现状与选型

### 2.1 框架层

| 项 | 事实 | 查证时间 |
|---|---|---|
| 发布形态 | 2026-12-09 从 Zed monorepo 拆出，`crates.io` 发布 `gpui` v0.3.0，Apache-2.0 | 2026-12-12 |
| 平台矩阵 | macOS / Windows / Linux first-class；WASM 可用；iOS 实验 | 2026-12-12 |
| Windows 后端 | Win32 窗口 + Direct3D 11 渲染 + DirectWrite 字形 | 2026-12-12 |
| 桌面服务 | 内置文本/图片剪贴板、文件对话框、通知、凭据存储、AccessKit | 2026-12-12 |
| 样式系统 | 无 CSS。链式方法（Tailwind 风格）+ Flexbox，无级联无选择器 | 2026-12-12 |
| 工具链要求 | Rust 1.95+、MSVC、Windows SDK、D3D11 FL11.0 | 2026-12-12 |

对本项目的直接对应关系：

- `tauri_plugin_dialog` → `cx.prompt_for_paths` / 平台 dialog
- `decorations: false` + 自绘标题栏 → `WindowOptions.titlebar` + `WindowControlArea::Drag`（Windows 上按 `HTCAPTION` 处理，保留 Snap Layouts）
- `CloseRequested` 拦截 → `Window::on_window_should_close`
- `webview2.rs` → **整文件删除**

### 2.2 组件库对比

| 维度 | **gpui-kit** 0.13 | gpui-toolkit / gpui-ui-kit | adabraka-ui | 裸 gpui |
|---|---|---|---|---|
| 组件数 | 75+ | ~40（Button/Input/Card/Dialog/Select/…） | 80+ | 0 |
| 生产验证 | Longbridge Pro（商业发布） | Spinorama 等自有项目 | 无公开案例 | Zed 自身 |
| Windows | 是 | 是 | 是 | 是 |
| 虚拟列表 | 有，支持不等高 | 未明确 | 有 | 需自写 |
| 大表格 | 有（十万行级、固定列、列宽调整） | 无 | 有 | 需自写 |
| IME / CJK | 有 IME 优化记录，中文文档齐全 | Input 有剪贴板/Emacs 键位，CJK 未验证 | 未验证 | 完全自写 |
| UI 测试 | headless 渲染 + 程序化输入 + 断言 | 无 | 无 | 仅 AccessKit 原语 |
| 许可 | Apache-2.0 | ISC / Apache-2.0（分 crate） | 待确认 | Apache-2.0 |
| 生态风险 | 单一出资人（Longbridge）；锁定上游 GPUI 版本 | pre-1.0，crates.io 发布面窄，多依赖 git | 上游标记休眠 | 无依赖但也无产出 |

**选型结论：`gpui-kit`。** 理由按权重排序：

1. 唯一有商业产品长期验证的库（信息密集型金融终端，与串口调试工具的界面密度高度相似）。
2. 虚拟列表 + 大表格是日志面板和预设/历史列表的直接答案，省掉最容易出错的一块自研。
3. headless UI 测试意味着**串口工具的界面交互可以被自动化验证**——这是 React 版本没有的能力。
4. 官方中文文档，降低团队上手成本。

`gpui-toolkit` 作为备选保留：它覆盖 iOS/Android/WASM 并有 3D 可视化能力，若将来要做移动端或信号波形三维展示再评估；当前需求下它的组件面和成熟度都不如 gpui-kit。

**不采用**：`adabraka-ui`（上游休眠，80+ 组件但无常青维护）；`gpui-react` / `GPUIX`（保留 React 语法但引入 FFI 桥接层，等于把要消灭的复杂度换个位置）；裸 gpui 自绘（等于重造组件库，工期翻倍）。

### 2.3 硬件与系统基线（必须前置确认）

- **D3D11 feature level 11.0 是硬门槛**。GPUI 无软件渲染兜底，WebView2 有。
- 集成显卡可运行，但老 iGPU（如 HD 4600 级别）在复杂界面下会掉帧；本项目的界面密度中等（多面板 + 长列表），需在目标机型实测。
- 官方支持 Windows 10+；Windows 7 仅有社区移植（`gpui-pre-windows7`），不作为方案前提。
- **远程桌面 / 虚拟机 / 工控机**是串口工具的典型部署环境，这类场景的 D3D11 能力经常缺失或退化。这是本方案最大的外部风险，见 §7 R1。

---

## 3. 目标架构

### 3.1 Crate 结构

```
SerialTools/
├── crates/
│   ├── core/                 # 无 UI 依赖，可被任意外壳复用
│   │   ├── src/serial.rs     # 移植：端口枚举、USB 芯片识别、打开
│   │   ├── src/net.rs        # 移植：TCP client/server、UDP
│   │   ├── src/io.rs         # 移植：读线程、收包、发送通道
│   │   ├── src/codec.rs      # 移植：发送端编码
│   │   ├── src/frame.rs      # 新增：从 framing.ts 平移的帧组装规则
│   │   ├── src/session.rs    # 改造：Session 模型 + 生命周期
│   │   ├── src/logfile.rs    # 移植：落盘、录制、导出、历史
│   │   ├── src/config.rs     # 移植：schema 与读写（保持现有 JSON 格式）
│   │   └── src/event.rs      # 改造：Notice → CoreEvent（UI 无关）
│   ├── app-gpui/             # 新外壳（GPUI + gpui-kit）
│   │   ├── src/main.rs       # application().run + 窗口创建
│   │   ├── src/views/        # 重写：左栏 / 日志 / 右栏 / 标题栏 / 历史
│   │   ├── src/state.rs      # Entity 化的界面状态
│   │   └── src/theme.rs      # 设计令牌（对齐现有 tokens.css）
│   └── app-tauri/            # 现有外壳，保留至 P3 之后
└── ui-react/                 # 保留，与 app-tauri 配套
```

依赖方向严格单向：`app-gpui → core`，`app-tauri → core`，两个 app 之间零依赖。

### 3.2 三通道事件模型

现有 `event.rs` 的 `Notice` 枚举已接近正确抽象，只需去掉 Tauri 类型。重构后按频率拆成三条通道：

| 通道 | 方向 | 载体 | 频率 | 处理方式 |
|---|---|---|---|---|
| **数据面** | core → UI | `RxBatch { session_id, lines: Vec<LogLine> }` | 高（可达 10k 行/秒） | 读线程入 `crossbeam` channel，**16 ms 定时器合并**后单次投递 |
| **状态面** | core → UI | `ConnState { session_id, status, local, reason }` | 低 | 事件驱动，立即 `cx.notify()` |
| **命令面** | UI → core | `CoreCmd::{Connect, Disconnect, Send, ...}` | 中 | 直接调用 + `oneshot` 回执 |

**数据面是唯一需要设计的部分。** 关键约束：不可"每包 notify"。沿用现有 `store.tsx` 里 `flush`/`schedule` 的思路，在 Rust 侧重写为：

```
读线程 push → 无锁队列 → 后台任务每 16ms drain → 合并成一批 →
cx.update(|cx| { session.log.push_batch(batch); cx.notify() })
```

帧率预算：屏幕 120 Hz 时每帧 8.3 ms，16 ms 合并相当于每 2 帧渲染一次日志更新，视觉上仍是连续滚动，但把 notify 次数压到原来的 1/50 以下。

### 3.3 线程与帧模型

| 线程 | 职责 | 变更 |
|---|---|---|
| UI 线程（GPUI main） | 渲染、事件分发、Entity 更新 | 新建 |
| 串口/TCP 读线程 | 现有逻辑，改为写 channel 而非 `AppHandle::emit` | 小改 |
| 合并定时器 | 16 ms 批量投递 | 新增（`cx.spawn` + `background_executor`） |
| 落盘线程 | 现有异步日志写入 | 平移 |

GPUI 是单 UI 线程模型，所有 `Entity` 变更必须在 UI 线程；后台线程只能通过 channel + `cx.update` 回主线程。这一点与 Tauri 的"任意线程 emit"不同，是移植时最容易踩的坑。

### 3.4 代码映射表

| 现有资产 | 处理 | 说明 |
|---|---|---|
| `serial.rs` / `net.rs` / `io.rs` / `codec.rs` | **平移** ~700 行 | 仅去掉 `AppHandle` 参数，改为回调/channel |
| `tests.rs` 417 行 | **平移** | 去掉 `tauri::test` 包装即可 |
| `event.rs` 94 行 | 改写 | `Notice` → `CoreEvent`，`Notifier` → `Sender<CoreEvent>` |
| `state.rs` 182 行 | 改写 | `AppState` → `core::Registry`（`Mutex` 保留） |
| `log.rs` 360 行 | 拆分 | 文件逻辑进 `core/logfile.rs`；3 处对话框调用进外壳 |
| `config.rs` 90 行 | 平移 | **保持 `%APPDATA%\SerialTools\serialtools.json` 与字段名不变** |
| `window.rs` 75 行 | **废弃** | GPUI 窗口 API 重写（约 60 行） |
| `webview2.rs` 164 行 | **删除** | 重构后无意义 |
| `main.rs` 93 行 | 废弃 | 由 `app-gpui/main.rs` 重写 |
| `framing.ts` 184 行 | 翻译 | → `core/frame.rs` |
| `session.ts` 163 行 | 翻译 | 持久化迁入 `core/config.rs` |
| `virtual.ts` 49 行 | **删除** | 由 `VirtualList` 替代 |
| `ipc.ts` 103 行 | **删除** | 无 IPC |
| `store.tsx` 1009 行 | 拆分 | 业务逻辑下沉 core；纯 UI 状态进 `app-gpui/state.rs` |
| `components/*.tsx` 3544 行 | **重写** | 预计 5000–6500 行 Rust |
| `styles/*.css` 942 行 | 重写 | → 设计令牌 + 组件样式参数 |

---

## 4. 关键技术决策

**D1｜组件库选 gpui-kit**
见 §2.2。锁版本（`=0.13.x`），不跟随 minor 自动升级。

**D2｜核心 crate 零 UI 依赖**
`core` 的 `Cargo.toml` 不允许出现 `gpui` 或 `tauri`，用 CI 脚本卡住。这条规则保证：任何时候放弃 UI 重写，核心资产仍然可用。

**D3｜高频数据批量合并，绝逐包 notify**
16 ms 合并窗口，可配置。合并逻辑放在 core 之外的适配层，让 core 保持"收到什么就投什么"的纯粹语义。

**D4｜日志渲染用 `VirtualList`，但数据不全量进元素树**
日志存储保持环形缓冲（与现有行为一致），渲染时只 slice 可见区间。每帧 clone 大 `Vec` 绝对禁止——用 `Arc<[LogLine]>` + 区间索引。若 `VirtualList` 的不等高支持不合用，退化为自算 offset（GPUI 下比 DOM 简单，无需占位高度技巧）。

**D5｜中文渲染显式指定字体族**
**不依赖字体回退链。** Windows 的 DirectWrite 回退只查系统字体集合，内嵌字体写进 fallback 命不中（GitButler 在 `gpui_windows/src/direct_write.rs` 踩过，症状是满屏豆腐块）。做法：界面字体显式 `Microsoft YaHei UI`，等宽显式 `Cascadia Mono` → `Consolas`，仅在系统缺字时才走 fallback。若仍出现豆腐块，改为按 Unicode 脚本分段排版。

**D6｜配置格式冻结**
字段名、目录、JSON 结构完全沿用现状。迁移期两个外壳读写同一份配置，用户可以来回切换而不丢设置。新增字段必须可选且有默认值。

**D7｜无边框窗口用系统 hit-test，不自绘拖拽逻辑**
`WindowControlArea::Drag` 让 Windows 按 `HTCAPTION` 处理，原生拖拽、双击最大化、Win11 Snap Layouts 全部免费。自绘最小化/最大化/关闭按钮上报对应 control area，由系统执行。

**D8｜样式降级策略**
现有 CSS 有 19 处 `box-shadow`、10 处 transition/animation。GPUI 有 `BoxShadow` 与动画 API，但语义与 CSS 不同：**逐项映射，映射不了的降级为"边框 + 分层色块"**，不追求像素级还原。设计稿以现有 `tokens.css` 的令牌为准，视觉允许微调。

---

## 5. 迁移路线

### P0｜抽核（5–8 人日）

**目标**：`core` crate 独立可测，Tauri 版功能零变化。

任务：
1. 新建 workspace，`crates/core`，把 `serial/net/io/codec/state/event/config` 迁入。
2. `AppHandle` 参数全部替换为 `Sender<CoreEvent>` 或回调 trait。
3. `framing.ts` / `session.ts` 逻辑翻译进 `core`，Node 单测改为 Rust 单测（保持等价用例）。
4. `app-tauri` 改为薄适配层：命令注册 + `Tauri` 事件转发 + 对话框。
5. 配置读写保持在 `core`，路径逻辑从 `AppHandle` 改为显式传入。

**验收**：`cargo test` 全绿（原 12 项 + 迁移的 3 组）；Tauri 版功能与重构前一致；`core` 的依赖树中无 `tauri`/`gpui`。

> **这一步与 GPUI 无关，无论后续是否重构都应执行。**

### P1｜垂直切片（8–10 人日）

**目标**：跑通一个能用的最小版本，验证全部死穴。只做单串口会话，不做 TCP/UDP。

任务：
1. `app-gpui` 骨架：`application().run` + 无边框窗口 + 自绘标题栏 + 关闭拦截。
2. 单串口连接：端口枚举、打开、接收、发送（复用 `core`）。
3. 日志面板：`VirtualList` + 批量刷新 + 贴底滚动。
4. 发送区：多行输入（IME）+ 十六进制/文本切换。
5. 主题令牌：从 `tokens.css` 抽 12 个核心令牌（背景/面板/文字/边框/强调/危险/成功/等宽字体/圆角/行高/间距）。

**验收（硬指标，逐条打勾，缺一不可）**：

| # | 指标 | 判定方法 |
|---|---|---|
| 1 | 中文正常显示，无豆腐块 | 界面全中文走查 + 混排标点 |
| 2 | 中文输入法可用，候选框跟随光标 | 微软拼音实测，含长句、删除、撤销 |
| 3 | 115200 连续接收 30 分钟不卡顿、不丢帧 | 串口环回，比对日志行数 |
| 4 | 30 万行日志滚动 ≥ 30 fps | 目标机型实测（含集显机） |
| 5 | 无边框窗口拖拽/双击最大化/Snap Layouts 正常 | 手动 + Win+方向键 |

> **决策门：5 项全过 → 进 P2；有任何一项不过 → 停在 P0，保留 Tauri 外壳。**

### P2｜功能追平（20–30 人日）

按模块推进，每模块独立可验收：

| 模块 | 内容 | 估时 |
|---|---|---|
| 会话模型 | 多会话、侧栏、切换、关闭确认 | 5d |
| 网络会话 | TCP client/server、UDP、本地地址绑定 | 5d |
| 发送与预设 | 发送列表、预设、历史、循环发送与定时器 | 5d |
| 日志能力 | 录制、导出、历史文件管理、暂停 | 4d |
| 配置与主题 | 设置页、四套风格、密度、快捷键、持久化 | 4d |
| 打磨项 | 右键菜单、Toast、快捷键、工具提示 | 3d |

**验收**：与 Tauri 版逐项对照功能清单，无缺失；`core` 单测 + UI headless 测试通过。

### P3｜切换与打磨（5–8 人日）

1. 打包：`cargo build --release` 单 exe，图标复用现有 `icons/icon.ico`（`embed-resource` 或 `winres`）。
2. 冷启动、内存、安装体积与 Tauri 版对比测量并记录。
3. 灰度：先在开发者本机与 1–2 台目标机器上替换，收集 2 周问题。
4. 决定 React 外壳去留：保留一个版本周期后归档。

---

## 6. Spike 清单（P1 开工前，2–3 天）

按顺序做，每项都要有可运行的 demo，不允许"文档说可以"就通过。

| # | 验证项 | 通过标准 | 失败后的备选 |
|---|---|---|---|
| S1 | 最小窗口 + 中文文本 | 中文正常，无豆腐块 | 分段排版 / 换字体族 |
| S2 | 多行输入 + IME | 微软拼音可用，候选框跟随 | 自研 `EntityInputHandler` |
| S3 | 高频批量刷新 | 伪造 10k 行/秒，UI 不卡 | 降低合并频率 / 减少 notify 粒度 |
| S4 | `VirtualList` 30 万行 | 滚动流畅，不等高正常 | 自算 offset |
| S5 | 无边框标题栏 + 关闭拦截 | 拖拽、双击、Snap 正常 | 回退系统 decorations |
| S6 | 文件对话框 + 剪贴板 | 保存/打开/粘贴正常 | `rfd` crate |
| S7 | D3D11 能力探测 | 目标机型（含虚拟机/RDP）能起窗口 | **触发方案否决** |
| S8 | 打包体积与启动时间 | 冷启动 ≤ 300 ms，体积 ≤ 15 MB | 可接受范围放宽 |

S7 是唯一可能导致方案整体否决的项，**必须最先做**，且必须在真实目标环境（不是开发机）验证。

---

## 7. 风险登记册

| ID | 风险 | 概率 | 影响 | 缓解 |
|---|---|---|---|---|
| R1 | 目标机器 D3D11 能力不足（虚拟机/工控机/RDP） | 中 | **致命** | S7 前置验证；保留 Tauri 版作为兜底发布；必要时双版本分发 |
| R2 | GPUI 0.3 API churn | 高 | 中 | 锁版本；每季度集中升级一次；业务代码不直接依赖底层 API，收口在少量适配函数 |
| R3 | gpui-kit 锁定上游 GPUI 版本 | 高 | 中 | 接受；不在同项目混用多个 GPUI 分支（gpui-ce / gpui-fast / gpui-pre-*） |
| R4 | 中文字体/IME 边界情况 | 中 | 高 | S1/S2 前置；准备"分段排版"备选实现 |
| R5 | 界面重写超出预估（7000–9000 行 Rust） | 中 | 中 | P2 按模块验收，任何模块超时 50% 即复盘；允许降级视觉复杂度 |
| R6 | 迭代效率下降（无热重载） | 高 | 中 | 把样式抽成令牌与组件参数，减少编译次数；必要时用 `gpui-shell` 的 JS 热重载做原型 |
| R7 | 生态单一出资人（Longbridge / Zed） | 中 | 中 | 核心逻辑放 `core`，UI 层薄；保留 Tauri 外壳一个周期 |
| R8 | 无障碍覆盖不如 Web | 低 | 低 | gpui-kit 内置 AccessKit；不作为验收门槛 |
| R9 | 样式还原度不足（阴影/渐变/过渡） | 中 | 低 | D8 降级策略；视觉允许微调 |

---

## 8. 回滚与共存

- `app-tauri` + `ui-react` 在整个 P0–P2 期间保持可构建、可发布，**任何时刻都能出包**。
- 配置格式共用（D6），用户可在两个版本间来回切换而不丢设置。
- 回滚触发条件：P1 决策门任一项不过；或 P2 期间发现 R1 在真实客户环境成立。
- 回滚成本：P0 的产出（`core` crate）100% 保留，损失仅为 P1/P2 的 UI 工作量。

---

## 9. 需要先确认的问题

这些问题会直接改变方案结论，请在 P0 启动前回答：

1. **是否必须支持 Windows 7？** 是 → 本方案不成立（官方 Win10+，社区移植不可依赖）。
2. **用户实际部署环境是什么？** 物理机 / 虚拟机 / 远程桌面 / 工控机的比例？若虚拟机或 RDP 占比高，需先跑 S7。
3. **是否有跨平台（macOS/Linux）或 Web 版计划？** 有 → 组件库选型需重新评估 `gpui-toolkit`。
4. **可接受的发布中断期有多长？** 决定是"双壳并行"还是"直接切换"。
5. **界面视觉是否允许微调？** 允许 → 样式映射压力大幅下降；不允许 → P2 需增加视觉走查工时。

---

## 10. 参考资料

- GPUI 官方站点与文档：<https://www.gpui.rs/> ｜ <https://docs.rs/gpui>
- GPUI 独立仓库：<https://github.com/zed-industries/gpui>（Apache-2.0，v0.3.0，2026-12-09）
- GPUI Kit（组件库选型）：<https://gpui-kit.com/>（v0.13.0，75+ 组件，Longbridge Pro 生产验证）
- GPUI Toolkit（备选，含移动/3D）：<https://github.com/pierreaubert/gpui-toolkit> ｜ <https://pierreaubert.github.io/gpui-toolkit/>
- 生态索引：<https://github.com/edo-zhou/awesome-gpui>
- 字体回退问题实录：GitButler `#17227`（Windows DirectWrite 只查系统字体集）
- 本项目现状依据：`AGENTS.md`、`docs/log-flicker-analysis.md`、`ui-react/src/store.tsx`

> 注：GPUI 生态处于高速演进期，本文所有版本号与平台能力均在 2026-12-12 查证，实施前需复核一次。
