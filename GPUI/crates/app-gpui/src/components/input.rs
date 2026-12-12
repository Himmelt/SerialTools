//! 文本输入：单行输入框与等宽多行发送框。
//!
//! 对应 `app.css` 的 `.input` / `textarea.input`：
//! 高度 `--ctl-h`、左右内边距 10px、描边 `--hairline`、底色 `--panel-2`、
//! 圆角 `--radius-ctl`；多行框占满高度并使用等宽字体。

use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::*;

use crate::theme::{font, mono_family, DesignTheme as _};

/// 新建多行文本框的状态（发送框）。
pub fn new_textarea_state(
    window: &mut Window,
    cx: &mut App,
    placeholder: impl Into<SharedString>,
) -> Entity<TextareaState> {
    let placeholder = placeholder.into();
    cx.new(|cx| TextareaState::new(window, cx).placeholder(placeholder))
}

/// 单行输入框（`.input`）。
pub fn text_input(state: &Entity<InputState>, cx: &App) -> Input {
    let theme = cx.design();
    let input = Input::new(state);
    // `Input` 自带一个只对多行生效的 `h`（固有方法优先于 trait 方法），
    // 这里必须用 UFCS 走 `Styled::h`，否则单行框的高度改不动。
    Styled::h(input, theme.metrics.ctl_h)
        .px(px(10.))
        .py(px(0.))
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_color(theme.colors.hairline)
        .text_size(px(font::SIZE))
}

/// 搜索框：右侧留出 88px 给浮在框内的 Aa / ab / .* 开关
/// （对应 `.searchbox .input { padding-right: 88px }`）。
pub fn search_input(state: &Entity<InputState>, cx: &App) -> Input {
    let theme = cx.design();
    let input = Input::new(state);
    Styled::h(input, px(28.))
        .pl(px(10.))
        .pr(px(88.))
        .py(px(0.))
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_color(theme.colors.hairline)
        .text_size(px(font::SIZE))
}

/// 等宽多行文本框（`textarea.input`）：占满高度，等宽字体。
pub fn mono_textarea(state: &Entity<TextareaState>, cx: &App) -> Textarea {
    let theme = cx.design();
    Textarea::new(state)
        .h_full()
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_color(theme.colors.hairline)
        .font_family(mono_family(cx))
        .text_size(px(font::SIZE))
}
