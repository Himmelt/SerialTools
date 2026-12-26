//! SerialTools 核心逻辑。
//!
//! **零 UI 依赖**：不得引入 `gpui` 或 `tauri`。串口 / 网络 / 帧组装 / 日志落盘 /
//! 配置都在这里，外壳（GPUI 或 Tauri）只负责把事件投递进来、把状态渲染出去。
//!
//! 模块划分按领域与目录分层，依赖方向单向：
//!
//! ```text
//! transport/registry（对外 API 面）
//!    ↓
//! transport/{serial,net,win_ports,local_ip} · protocol/* · logging/* · config/*（领域）
//!    ↓
//! protocol/{event,state} · types/*（内核）
//! ```
//!
//! 目录：
//! - `config/`：配置文件位置、兼容解析与原子落盘
//! - `transport/`：串口 / TCP / UDP 连接、端口发现与 [`registry::Registry`]
//! - `protocol/`：断帧、编解码、十六进制、行缓冲、搜索、IO、事件
//! - `logging/`：自动日志库、导出、录制与原始日志文件
//! - `types/`：配置、会话、断帧、外观等数据模型
//! - `lifecycle.rs` / `update.rs`：统一安全退出与在线更新适配
//!
//! 外壳只需要依赖 [`registry::Registry`] 与 [`event::CoreEvent`]。

pub mod lifecycle;
pub mod types;
pub mod update;

mod config;
mod logging;
mod protocol;
mod transport;

// 对外模块与 crate 内领域模块统一从 crate 根暴露，保持原有路径与导出稳定。
pub use logging::rawlog;
pub use protocol::{event, hex, search};
pub use transport::registry;

pub(crate) use logging::logfile;
pub(crate) use protocol::{codec, frame, io, lines, state};
pub(crate) use transport::{local_ip, net, serial, win_ports};

#[cfg(test)]
mod tests;

pub use event::{ConnInfo, CoreEvent, ExitHook, Notifier, RxBatch};
pub use lifecycle::{ActiveConnection, ActiveRecording, ActiveWork, ExitReport};
pub use local_ip::local_ips;
pub use rawlog::{
    export_raw_db, export_raw_db_range, read_meta, AutoLogDb, ExportFormat, ExportOptions,
    ExportStats, Interval, RawLogMeta, RawRecord, RecordKind, RecordingDb, SeqRange,
};
pub use registry::{Dirs, HistoryFile, PortItem, Registry};
pub use types::{
    AppConfig, ConnStatus, CustomFrameRule, Density, FrameConfig, FrameInclude, HistoryItem,
    IdleFrameRule, IntervalFrameRule, LineDir, LogLine, NetMode, NetParams, Preset, RecvOptions,
    SendItem, SendOptions, SerialParams, Session, SessionParams, SessionSnapshot, Settings,
    ShortcutId, Shortcuts, StyleId, StylePreset, StyleValues, Tab, ThemeMode,
};
pub use update::{ShellVariant, UpdateInfo, UpdateSource};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// 申请一个全局唯一的日志行 id。
///
/// 接收流水线内部用它给 RX 行编号；外壳生成 TX / SYS 行时也必须用同一个计数器，
/// 否则外壳的 id 会与 core 的 id 交叉，缓冲按 id 排序时会把新行判成过期行丢掉。
pub fn next_line_id() -> u64 {
    lines::next_line_id()
}
