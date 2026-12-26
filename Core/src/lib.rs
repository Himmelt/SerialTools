//! SerialTools 核心逻辑。
//!
//! **零 UI 依赖**：不得引入 `gpui` 或 `tauri`。串口 / 网络 / 帧组装 / 日志落盘 /
//! 配置都在这里，外壳（GPUI 或 Tauri）只负责把事件投递进来、把状态渲染出去。
//!
//! 模块划分按领域，依赖方向单向：
//!
//! ```text
//! registry（对外 API 面）
//!    ↓
//! serial / net / io / frame / logfile / rawlog / config / codec（领域）
//!    ↓
//! event / types（内核）
//! ```
//!
//! 外壳只需要依赖 [`registry::Registry`] 与 [`event::CoreEvent`]。

pub mod event;
pub mod hex;
pub mod lifecycle;
pub mod rawlog;
pub mod registry;
pub mod search;
pub mod types;
pub mod update;

mod codec;
mod config;
mod frame;
mod io;
mod lines;
mod local_ip;
mod logfile;
mod net;
mod serial;
mod state;
mod win_ports;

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
