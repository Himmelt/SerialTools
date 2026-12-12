//! 标签：日志方向标签（TX / RX / SYS）与不可见字符标签（LF / CR / TAB…）。
//!
//! 对应 `app.css` 的 `.ln .tag` 与 `.invis-tag`：
//! - 方向标签固定宽 32px（CSS `2.8em` + `min-width: 30px`）、居中、圆角 4px、
//!   半粗体；前景 / 背景取配置里的 `tag*Fg` / `tag*Bg`；
//! - 不可见字符标签内边距 `0 4px`、圆角 4px、字号约为正文的 0.86 倍。

use gpui_kit::component::tag::Tag;
use gpui_kit::*;

use serialtools_core::types::LineDir;

use crate::theme::{DesignTheme as _, font};

/// 方向标签的固定宽度（`.ln .tag { width: 2.8em; min-width: 30px }`）。
const DIR_TAG_W: f32 = 32.0;
/// 标签圆角（`.ln .tag { border-radius: 4px }`）。
const TAG_RADIUS: f32 = 4.0;

/// 方向标签取哪种配色。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DirTagStyle {
    /// 配置里的标签色（`tagTxFg` / `tagTxBg` …），与 Tauri2 的日志面板一致
    #[default]
    Configured,
    /// 主题色：实底（`tag_solid`）用控件底 + 正文色，否则透明底 + 方向色
    Themed,
}

/// 方向标签文字（`TX` / `RX` / `SYS`）。
pub fn dir_label(dir: LineDir) -> &'static str {
    match dir {
        LineDir::Tx => "TX",
        LineDir::Rx => "RX",
        LineDir::Sys => "SYS",
    }
}

/// 方向标签（默认用配置色）。
pub fn dir_tag(dir: LineDir, cx: &App) -> Tag {
    dir_tag_with(dir, DirTagStyle::Configured, cx)
}

/// 方向标签（主题色版本，配置页预览用）。
pub fn dir_tag_themed(dir: LineDir, cx: &App) -> Tag {
    dir_tag_with(dir, DirTagStyle::Themed, cx)
}

fn dir_tag_with(dir: LineDir, style: DirTagStyle, cx: &App) -> Tag {
    let theme = cx.design();
    let (fg, bg) = match style {
        DirTagStyle::Configured => theme.tag_colors(dir),
        DirTagStyle::Themed => theme.themed_tag_colors(dir),
    };

    Tag::custom(bg, fg, bg)
        .rounded(px(TAG_RADIUS))
        .border_0()
        .w(px(DIR_TAG_W))
        .justify_center()
        .px(px(4.))
        .py(px(0.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(theme.log_font_size.as_f32() * 0.88))
        .child(dir_label(dir))
}

/// 不可见字符标签的种类。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InvisKind {
    /// `\n`
    Lf,
    /// `\r`
    Cr,
    /// TAB / NUL 等其它不可见字符
    Other,
}

/// 不可见字符标签（`.invis-tag`）。
pub fn invis_tag(kind: InvisKind, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let theme = cx.design();
    let (fg, bg) = match kind {
        InvisKind::Lf => (theme.lf_fg, theme.lf_bg),
        InvisKind::Cr => (theme.cr_fg, theme.cr_bg),
        InvisKind::Other => (theme.invis_fg, theme.invis_bg),
    };

    div()
        .px(px(4.))
        .py(px(0.))
        .rounded(px(TAG_RADIUS))
        .bg(bg)
        .text_color(fg)
        .text_size(px(font::SIZE * 0.86))
        .child(text.into())
}
