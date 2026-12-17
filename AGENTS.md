# AGENTS.md

本仓库包含**两个功能等价、架构不同的实现**，并行维护：

| 目录 | 技术栈 | 状态 | 定位 |
|---|---|---|---|
| `Tauri2/` | Tauri v2 + React 19 + Vite | 可正常使用 | 参照实现 / 兜底版本 |
| `GPUI/` | Rust + GPUI（Zed 的 GPU 加速 UI 框架） | 重构中 | 新架构，从零实施 |

两者**功能等价**：同一套业务能力（串口 / TCP 客户端 / TCP 服务端 / UDP 多会话、收发编码、断帧规则、日志落盘与录制、历史文件、配置持久化）。

## 协作原则

- **各自规范见子目录**：`Tauri2/AGENTS.md` 与 `GPUI/AGENTS.md`。进入哪个目录工作，就按哪个目录的规范来；本文件只规定跨目录的约定。
- **Tauri2 是参照，不是模板**。GPUI 版本按全新项目实施，不做代码搬运式改写；实现时以 `Tauri2/` 的行为为对照基准（功能清单、交互语义、边界处理），架构与代码结构独立决定。
- **新功能双端同步**：后续新增的功能需求，按要求同时在两个项目中实施，保持功能等价。实施时先在一方落地并验证，再同步到另一方。
- **配置格式通用**：两个项目共用 `%APPDATA%\SerialTools\serialtools.json`，字段名与结构必须保持一致，用户可在两个版本间切换而不丢设置。新增字段必须可选且带默认值。

## 通用约定

- **提交信息**用中文，格式 `类型: 摘要`（如 `fix:` / `feat:` / `build:` / `refactor:` / `docs:`）。
- **不提交构建产物**：`target/`、`gen/`、`dist/`、`node_modules/`、根目录 `*.exe` 已在 `.gitignore` 中。
- **不写死本机路径**：构建脚本按环境变量或现场探测决定工具链位置，不提交含绝对路径的脚本。
- **工具链**：Node.js 22+、Rust stable + Cargo（GPUI 要求 Rust 1.100+）、MSVC + Windows SDK。
- **国内镜像**：npm 用腾讯云镜像；cargo 用 rsproxy（腾讯镜像站不提供 crates.io 索引）。

## 目录结构

```
SerialTools/
├── TODO.md          # 跨端待办清单（新产品优化文档之外的新增需求）
├── Tauri2/          # Tauri v2 + React 实现（参照）
│   ├── AGENTS.md    # 该项目的构建与编码规范
│   ├── src-tauri/   # Rust 后端
│   ├── ui-react/    # 前端
│   ├── tests/       # Node 单测
│   └── docs/
└── GPUI/            # GPUI 实现（重构中）
    ├── AGENTS.md    # 该项目的构建与编码规范
    ├── docs/        # 重构方案
    └── crates/      # core（零 UI 依赖）+ app-gpui
```
