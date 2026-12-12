//! 视图层。
//!
//! 每个区域一个模块：侧栏、左栏（连接 / 接收 / 发送参数）、日志面板、发送区、
//! 右栏（预设 / 历史）、设置页；`widgets` 是面板共用的小部件，`util` 是纯函数。

pub mod inputs;
pub mod left_column;
pub mod log_buffer;
pub mod log_inbox;
pub mod log_panel;
pub mod modal;
pub mod right_panel;
pub mod send_bar;
pub mod settings_page;
pub mod sidebar;
pub mod util;
pub mod widgets;

pub use log_buffer::{AppendOutcome, LogBuffer};
pub use log_inbox::LogInbox;
pub use log_panel::{
    CHAR_WIDTH_RATIO, FLUSH_WINDOW, LINE_HEIGHT_RATIO, LogPalette, LogPanel, MONO_FONT,
    STICK_THRESHOLD_PX, fmt_ts,
};
