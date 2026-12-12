//! 视图层。
//!
//! 目前只有日志面板；其余区域（工具栏、发送区、侧栏…）由其他模块负责。

pub mod log_buffer;
pub mod log_inbox;
pub mod log_panel;

pub use log_buffer::{AppendOutcome, LogBuffer};
pub use log_inbox::LogInbox;
pub use log_panel::{
    CHAR_WIDTH_RATIO, FLUSH_WINDOW, LINE_HEIGHT_RATIO, LogPalette, LogPanel, MONO_FONT,
    STICK_THRESHOLD_PX, fmt_ts,
};
