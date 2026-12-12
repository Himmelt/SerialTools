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
//! serial / net / io / frame / logfile / config / codec（领域）
//!    ↓
//! event / types（内核）
//! ```
//!
//! 外壳只需要依赖 [`registry::Registry`] 与 [`event::CoreEvent`]。

pub mod event;
pub mod registry;
pub mod types;

mod codec;
mod config;
mod frame;
mod io;
mod lines;
mod logfile;
mod net;
mod serial;
mod state;

#[cfg(test)]
mod tests;

pub use event::{ConnInfo, CoreEvent, ExitHook, Notifier, RxBatch};
pub use registry::{Dirs, HistoryFile, PortItem, Registry};
pub use types::{
    AppConfig, ConnStatus, Density, DelimiterFrameRule, FrameConfig, FrameInclude, GapFrameRule,
    HistoryItem, LineDir, LogLine, NetMode, NetParams, Preset, RecvOptions, SendItem, SendOptions,
    Session, SessionParams, SessionSnapshot, SerialParams, Settings, ShortcutId, Shortcuts,
    StyleId, StylePreset, StyleValues, Tab, ThemeMode,
};

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
