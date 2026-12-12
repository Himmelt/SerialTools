//! 面板内共用的小部件：分区标题、分段按钮、chip、图标按钮、数值行、色块。
//!
//! 都只描述结构，配色与度量从 [`crate::theme::AppTheme`] 取，与 `app.css` 的
//! `.card-h` / `.seg` / `.chip` / `.ibtn` / `.slider-row` 对应。

use std::rc::Rc;

use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::font;
use crate::theme::DesignTheme as _;

/// 卡片小标题（`.card-h h4`）：11px、半粗、次要色。
pub fn card_title(text: &str, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(font::CAPTION_SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.colors.dim)
        .child(text.to_uppercase())
}

/// 表单行标签（`.row > span`）：次要色、12px、不换行。
pub fn field_label(text: &str, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .flex_none()
        .w(px(56.))
        .text_size(px(12.))
        .text_color(theme.colors.dim)
        .whitespace_nowrap()
        .child(text.to_string())
}

/// 一行表单：左标签 + 右控件。
pub fn field_row(label: &str, cx: &App, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(26.))
        .child(field_label(label, cx))
        .child(div().flex_1().min_w(px(0.)).child(control))
}

/// 分段控件（`.seg`）：按钮式单选。
pub fn segmented<F>(
    id: &'static str,
    options: &[(&str, &str)],
    current: &str,
    cx: &App,
    on_pick: F,
) -> impl IntoElement
where
    F: Fn(&str, &mut Window, &mut App) + 'static,
{
    let theme = cx.design();
    let on_pick = Rc::new(on_pick);
    let mut row = div()
        .id(id)
        .flex()
        .flex_row()
        .gap(px(2.))
        .p(px(2.))
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.ctl);

    for (value, label) in options {
        let value = value.to_string();
        let on = value == current;
        let id = ElementId::Name(format!("{id}-{value}").into());
        let call = on_pick.clone();
        row = row.child(
            div()
                .id(id)
                .flex_1()
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme.metrics.inset_radius())
                .when(on, |this| {
                    this.bg(theme.colors.panel)
                        .text_color(theme.colors.text)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!on, |this| this.text_color(theme.colors.dim))
                .text_size(px(12.))
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.text_color(theme.colors.text))
                .on_click(move |_, window, cx| call(&value, window, cx))
                .child(label.to_string()),
        );
    }
    row
}

/// chip 按钮（`.chip`）：小号圆角选项。
pub fn chip(
    id: impl Into<ElementId>,
    label: &str,
    on: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    div()
        .id(id)
        .flex_none()
        .px(px(8.))
        .h(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.metrics.radius_sm)
        .text_size(px(11.5))
        .cursor(CursorStyle::PointingHand)
        .when(on, |this| {
            this.bg(theme.accent)
                .text_color(theme.on_accent)
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!on, |this| {
            this.bg(theme.colors.ctl)
                .text_color(theme.colors.dim)
                .hover(|s| s.text_color(theme.colors.text))
        })
        .on_click(handler)
        .child(label.to_string())
}

/// 小号文字按钮（`.btn.sm.ghost`）。
pub fn text_button(
    id: impl Into<ElementId>,
    label: &str,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    div()
        .id(id)
        .h(px(24.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(theme.metrics.radius_ctl)
        .text_size(px(12.))
        .text_color(theme.colors.dim)
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
        .on_click(handler)
        .child(label.to_string())
}

/// 图标按钮（`.ibtn`）：`on` 时强调色底。
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    on: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    div()
        .id(id)
        .w(px(26.))
        .h(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.metrics.radius_sm)
        .cursor(CursorStyle::PointingHand)
        .when(on, |this| this.bg(theme.accent).text_color(theme.on_accent))
        .when(!on, |this| {
            this.text_color(theme.colors.dim)
                .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
        })
        .on_click(handler)
        .child(Icon::new(icon).small())
}

/// 数值行：标签 + `−` / 数值 / `+`（对应 Tauri2 的 `Stepper`）。
pub fn number_row<F>(
    id: &'static str,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &str,
    cx: &App,
    on_change: F,
) -> Div
where
    F: Fn(f32, &mut Window, &mut App) + 'static,
{
    let theme = cx.design();
    let on = Rc::new(on_change);

    let down = {
        let on = on.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            on((value - step).max(min), window, cx)
        }
    };
    let up = {
        let on = on.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            on((value + step).min(max), window, cx)
        }
    };

    let step_button = |id: ElementId, label: &'static str, handler: Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>| {
        div()
            .id(id)
            .w(px(22.))
            .h(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .text_size(px(13.))
            .text_color(theme.colors.dim)
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(theme.colors.ctl_hover).text_color(theme.colors.text))
            .on_click(move |ev, w, cx| handler(ev, w, cx))
            .child(label)
    };

    let text = if (value.fract()).abs() < f32::EPSILON {
        format!("{value:.0}{unit}")
    } else {
        format!("{value:.1}{unit}")
    };

    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .text_size(px(12.))
                .text_color(theme.colors.dim)
                .whitespace_nowrap()
                .child(label.to_string()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .h(px(24.))
                .px(px(2.))
                .rounded(theme.metrics.radius_sm)
                .bg(theme.colors.panel_2)
                .border_1()
                .border_color(theme.colors.hairline)
                .child(step_button(
                    ElementId::Name(format!("{id}-dec").into()),
                    "−",
                    Box::new(down),
                ))
                .child(
                    div()
                        .min_w(px(46.))
                        .text_center()
                        .text_size(px(12.))
                        .text_color(theme.colors.text)
                        .child(text),
                )
                .child(step_button(
                    ElementId::Name(format!("{id}-inc").into()),
                    "+",
                    Box::new(up),
                )),
        )
}

/// 带标签的输入框一行：直接输入数字 / 文本的场景用。
pub fn input_field(
    label: &str,
    state: &Entity<gpui_kit::component::input::InputState>,
    unit: Option<&str>,
    cx: &App,
) -> Div {
    let theme = cx.design();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .text_size(px(12.))
                .text_color(theme.colors.dim)
                .whitespace_nowrap()
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(crate::components::text_input(state, cx)),
        )
        .when_some(unit.map(|u| u.to_string()), |this, unit| {
            this.child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(theme.colors.dim_2)
                    .child(unit),
            )
        })
}

/// 颜色输入框外的预览色块（`.tag-preview`）。
pub fn color_preview(label: &str, fg: &str, bg: &str, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .flex_none()
        .w(px(32.))
        .h(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(crate::theme::parse_hex_or(fg, theme.colors.text))
        .bg(crate::theme::parse_hex_or(bg, theme.colors.ctl))
        .child(label.to_string())
}

/// 可点色块（主题色候选）。
pub fn swatch(
    id: impl Into<ElementId>,
    hex: &str,
    selected: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    let color = crate::theme::parse_hex_or(hex, theme.colors.ctl);
    div()
        .id(id)
        .w(px(20.))
        .h(px(20.))
        .rounded(px(10.))
        .bg(color)
        .cursor(CursorStyle::PointingHand)
        .when(selected, |this| {
            this.border_2().border_color(theme.colors.text)
        })
        .when(!selected, |this| {
            this.border_1().border_color(theme.colors.hairline)
        })
        .on_click(handler)
}

/// 分隔线。
pub fn hairline(cx: &App) -> Div {
    let theme = cx.design();
    div().h(px(1.)).w_full().bg(theme.colors.hairline)
}

/// 纵向分隔线。
pub fn hairline_vertical(cx: &App) -> Div {
    let theme = cx.design();
    div().w(px(1.)).h_full().bg(theme.colors.hairline)
}

/// 说明文字（`.hint`）。
pub fn hint(text: &str, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .text_size(px(11.5))
        .text_color(theme.colors.dim_2)
        .child(text.to_string())
}
