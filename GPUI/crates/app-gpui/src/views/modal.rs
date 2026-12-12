//! 浮层：确认对话框与轻提示。
//!
//! GPUI 没有 Web 的 `position: fixed`，这里用绝对定位铺满窗口的内容层实现：
//! 遮罩在最底层接收点击（可选），卡片盖在遮罩上并 `occlude` 掉穿透。
//!
//! 确认框的按钮语义与 Tauri2 的 `ConfirmDialog` 一致：危险操作的确认按钮用危险色。

use gpui_kit::*;

use crate::theme::DesignTheme as _;

/// 确认框：遮罩 + 居中卡片。`on_confirm` / `on_cancel` 由外壳提供。
pub fn confirm_overlay(
    title: &str,
    description: &str,
    confirm_text: &str,
    cx: &App,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let theme = cx.design();
    let danger = theme.colors.err;

    let mut lines = div().flex().flex_col().gap(px(4.));
    for line in description.split('\n') {
        lines = lines.child(
            div()
                .text_size(px(12.))
                .text_color(theme.colors.dim)
                .child(line.to_string()),
        );
    }

    div()
        .id("confirm-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.colors.overlay)
        .occlude()
        .child(
            div()
                .id("confirm-card")
                .occlude()
                .w(px(360.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .rounded(theme.metrics.radius)
                .bg(theme.colors.panel)
                .border_1()
                .border_color(theme.colors.hairline)
                .shadow(theme.pop_shadows())
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.colors.text)
                        .child(title.to_string()),
                )
                .child(lines)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(2.))
                        .child(
                            div()
                                .id("confirm-cancel")
                                .h(theme.metrics.ctl_h)
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(theme.metrics.radius_ctl)
                                .bg(theme.colors.ctl)
                                .text_size(px(12.5))
                                .text_color(theme.colors.text)
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(theme.colors.ctl_hover))
                                .on_click(on_cancel)
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("confirm-ok")
                                .h(theme.metrics.ctl_h)
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(theme.metrics.radius_ctl)
                                .bg(danger)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.colors.panel)
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(theme.colors.err))
                                .on_click(on_confirm)
                                .child(confirm_text.to_string()),
                        ),
                ),
        )
        .into_any_element()
}

/// 快捷键说明弹窗：遮罩 + 居中卡片，逐行「说明 / 组合键」。
///
/// `rows` 的每一项是 `(说明, 组合键)`；组合键按 `+` 拆成小键帽，`双击`／`滚轮`
/// 这类单段文本整段显示。内容过高时卡片内部滚动。
pub fn shortcuts_overlay(
    rows: &[(String, String)],
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let theme = cx.design();

    let mut list = div()
        .id("shortcuts-list")
        .flex()
        .flex_col()
        .gap(px(2.))
        .max_h(px(420.))
        .overflow_y_scroll();

    for (label, combo) in rows {
        let mut keys = div().flex().items_center().gap(px(3.)).flex_none();
        for part in combo.split('+').filter(|p| !p.trim().is_empty()) {
            keys = keys.child(
                div()
                    .px(px(5.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .rounded(px(3.))
                    .bg(theme.colors.ctl)
                    .text_size(px(10.5))
                    .text_color(theme.colors.text)
                    .child(part.trim().to_string()),
            );
        }
        list = list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .py(px(4.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme.colors.dim)
                        .child(label.clone()),
                )
                .child(keys),
        );
    }

    div()
        .id("shortcuts-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.colors.overlay)
        .occlude()
        .child(
            div()
                .id("shortcuts-card")
                .occlude()
                .w(px(440.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(16.))
                .rounded(theme.metrics.radius)
                .bg(theme.colors.panel)
                .border_1()
                .border_color(theme.colors.hairline)
                .shadow(theme.pop_shadows())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.colors.text)
                                .child("快捷键"),
                        )
                        .child(
                            div()
                                .id("shortcuts-close")
                                .h(theme.metrics.ctl_h)
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(theme.metrics.radius_ctl)
                                .bg(theme.colors.ctl)
                                .text_size(px(12.5))
                                .text_color(theme.colors.text)
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(theme.colors.ctl_hover))
                                .on_click(on_close)
                                .child("关闭"),
                        ),
                )
                .child(hint_row("按 Esc 或点「关闭」退出", cx))
                .child(list),
        )
        .into_any_element()
}

/// 弹窗底部的小字提示。
fn hint_row(text: &str, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .text_size(px(11.5))
        .text_color(theme.colors.dim_2)
        .child(text.to_string())
}

/// 轻提示：窗口底部居中的胶囊。
pub fn toast_overlay(text: &str, cx: &App) -> AnyElement {
    let theme = cx.design();
    div()
        .id("toast-layer")
        .absolute()
        .bottom(px(24.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .id("toast-pill")
                .max_w(px(520.))
                .px(px(12.))
                .py(px(6.))
                .rounded(theme.metrics.radius_ctl)
                .bg(theme.colors.text)
                .text_size(px(12.))
                .text_color(theme.colors.panel)
                .shadow(theme.pop_shadows())
                .child(text.to_string()),
        )
        .into_any_element()
}
