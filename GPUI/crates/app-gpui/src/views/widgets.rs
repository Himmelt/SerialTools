//! 面板内共用的小部件：分区标题、分段按钮、chip、图标按钮、数值行、色块。
//!
//! 都只描述结构，配色与度量从 [`crate::theme::AppTheme`] 取，与 `app.css` 的
//! `.card-h` / `.seg` / `.chip` / `.ibtn` / `.slider-row` 对应。

use std::rc::Rc;

use gpui_kit::component::Sizable as _;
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

/// 表单标签字号（`.row > span`）：12px。
pub const FIELD_LABEL_SIZE: f32 = 12.;
/// 标签与控件之间的固定间距。
const FIELD_LABEL_GAP: f32 = 8.;

/// 估算一段文字的宽度：CJK 按 1 个字宽、ASCII 按 0.55 个字宽。
fn text_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| {
            if c as u32 >= 0x2E80 {
                size
            } else {
                size * 0.55
            }
        })
        .sum()
}

/// 标签列宽度：取本组最长标签的宽度 + 8px 间距。
///
/// 同一组（同一卡片 / 同一栏）的行必须共用同一个宽度，控件左边才能对齐；
/// 宽度只按最长标签算，短标签（端口、校验…）不再留一大片空白，控件能分到更多空间。
pub fn label_width(labels: &[&str]) -> f32 {
    labels
        .iter()
        .map(|l| text_width(l, FIELD_LABEL_SIZE))
        .fold(0.0f32, f32::max)
        + FIELD_LABEL_GAP
}

/// 开关标签字号（`.sw .lbl`）：12.5px。
pub const SWITCH_LABEL_SIZE: f32 = 12.5;
/// 开关标签与开关之间的固定间距（`.sw` 的 gap）：10px。
const SWITCH_LABEL_GAP: f32 = 10.;

/// 开关标签列宽度：取本组最长标签的宽度 + 10px 间距。
///
/// 开关统一「标签在左、开关紧跟其后」；同组开关共用一个标签宽度，
/// 开关才会整齐地排在同一个位置。
pub fn switch_label_width(labels: &[&str]) -> f32 {
    labels
        .iter()
        .map(|l| text_width(l, SWITCH_LABEL_SIZE))
        .fold(0.0f32, f32::max)
        + SWITCH_LABEL_GAP
}

/// 表单行标签（`.row > span`）：次要色、12px、不换行，宽度由 [`label_width`] 给出。
pub fn field_label(text: &str, width: f32, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .flex_none()
        .w(px(width))
        .text_size(px(FIELD_LABEL_SIZE))
        .text_color(theme.colors.dim)
        .whitespace_nowrap()
        .child(text.to_string())
}

/// 一行表单：左标签 + 右控件。
pub fn field_row(label: &str, width: f32, cx: &App, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(FIELD_LABEL_GAP))
        .min_h(px(26.))
        .child(field_label(label, width, cx))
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
    segmented_disabled(id, options, current, false, cx, on_pick)
}

/// 分段控件（可禁用）：已连接时禁止切换接口类型。
pub fn segmented_disabled<F>(
    id: &'static str,
    options: &[(&str, &str)],
    current: &str,
    disabled: bool,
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
        .bg(theme.colors.ctl)
        .when(disabled, |this| this.opacity(0.55));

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
                .when(!disabled, |this| {
                    this.cursor(CursorStyle::PointingHand)
                        .hover(|s| s.text_color(theme.colors.text))
                        .on_click(move |_, window, cx| call(&value, window, cx))
                })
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

/// 图标按钮（`.icon-btn`）：与下拉框同高的方块按钮，激活态用主题色。
///
/// GPUI 的 `svg()` **不继承**父级的 `text_color`（只在自身有颜色时绘制），
/// 所以图标颜色要自己给，悬停变色靠 `group_hover` 跟随按钮
/// （分组名用按钮自己的 id，一屏内唯一——同名分组会互相覆盖）。
pub fn icon_button(
    id: &'static str,
    icon: Svg,
    active: bool,
    disabled: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_button_with(id, id, icon, active, disabled, cx, handler)
}

/// 图标按钮（动态 id）：列表里每一行都要一个唯一 id，用这条。
///
/// `id` 是元素 id，`group` 是悬停变色的分组名（同名分组在 GPUI 里只保留最后一个，
/// 所以两者都必须是这一行独有的）。
pub fn icon_button_with(
    id: impl Into<ElementId>,
    group: impl Into<SharedString>,
    icon: Svg,
    active: bool,
    disabled: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_button_colored(id, group, icon, active, false, disabled, cx, handler)
}

/// 危险操作图标按钮：图标固定用错误红（悬停也保持红色），用于删除类按钮。
pub fn icon_button_danger(
    id: impl Into<ElementId>,
    group: impl Into<SharedString>,
    icon: Svg,
    disabled: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_button_colored(id, group, icon, false, true, disabled, cx, handler)
}

#[allow(clippy::too_many_arguments)]
fn icon_button_colored(
    id: impl Into<ElementId>,
    group: impl Into<SharedString>,
    icon: Svg,
    active: bool,
    danger: bool,
    disabled: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let theme = cx.design();
    let group: SharedString = group.into();
    let (base, hover) = if danger {
        (theme.colors.err, theme.colors.err)
    } else if active {
        (theme.accent, theme.accent)
    } else {
        (theme.colors.dim, theme.colors.text)
    };
    div()
        .id(id)
        .group(group.clone())
        .flex_none()
        .w(theme.metrics.ctl_h)
        .h(theme.metrics.ctl_h)
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_1()
        .border_color(if active {
            theme.accent
        } else {
            theme.colors.hairline
        })
        .cursor(CursorStyle::PointingHand)
        .when(!disabled, |this| {
            this.hover(|style| style.bg(theme.colors.hover).text_color(hover))
                .on_click(handler)
        })
        .when(disabled, |this| this.opacity(0.5))
        .child(
            icon.text_color(base)
                .group_hover(group, |style| style.text_color(hover)),
        )
}

/// 小号文字按钮（`.btn.sm.ghost`）。
pub fn text_button(
    id: impl Into<ElementId>,
    label: &str,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    text_button_with(id, label, false, cx, handler)
}

/// 小号文字按钮（可禁用）。
pub fn text_button_with(
    id: impl Into<ElementId>,
    label: &str,
    disabled: bool,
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
        .when(!disabled, |this| {
            this.cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
                .on_click(handler)
        })
        .when(disabled, |this| this.opacity(0.55))
        .child(label.to_string())
}

/// 带标签的数字输入一行：使用 gpui-kit 的 `NumberInput`。
///
/// **不要左右 ± 按钮**：单位（ms）放进输入框内部，数字居中；
/// 去掉按钮后上下方向键仍可增减（`NumberInput::stepper(false)` 的既定行为）。
/// 步进上下限与失焦 clamp 由 `InputState` 配置决定。
pub fn number_field(
    label: &str,
    width: f32,
    state: &Entity<gpui_kit::component::input::InputState>,
    unit: Option<&str>,
    cx: &App,
) -> Div {
    let theme = cx.design();
    let suffix = unit.map(|u| {
        div()
            .text_size(px(11.5))
            .text_color(theme.colors.dim_2)
            .child(u.to_string())
            .into_any_element()
    });
    let mut input = gpui_kit::component::input::NumberInput::new(state)
        .small()
        .h(theme.metrics.ctl_h)
        .w_full()
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .text_size(px(font::SIZE))
        .stepper(false);
    if let Some(suffix) = suffix {
        input = input.suffix(suffix);
    }
    div()
        .flex()
        .items_center()
        .gap(px(FIELD_LABEL_GAP))
        .child(field_label(label, width, cx))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(input.accessibility_label(label.to_string())),
        )
}

/// 带标签的输入框一行：直接输入文本的场景用（端口、网络地址等）。
pub fn input_field(
    label: &str,
    width: f32,
    state: &Entity<gpui_kit::component::input::InputState>,
    unit: Option<&str>,
    disabled: bool,
    cx: &App,
) -> Div {
    let theme = cx.design();
    div()
        .flex()
        .items_center()
        .gap(px(FIELD_LABEL_GAP))
        .child(field_label(label, width, cx))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(crate::components::text_input(state, cx).disabled(disabled)),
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
///
/// 用「外圈实心圆 + 内圈实心圆」画圆环，而不是给圆形节点加 1px 描边：
/// GPUI 的圆角描边在 125% 缩放下按四段弧栅格化，细描边容易出现毛边；
/// 两个实心圆叠出来的边缘更顺滑（选中时外圈用前景色，未选中用分隔线色）。
pub fn swatch(
    id: impl Into<ElementId>,
    hex: &str,
    selected: bool,
    cx: &App,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    let color = crate::theme::parse_hex_or(hex, theme.colors.ctl);
    let ring = if selected {
        theme.colors.text
    } else {
        theme.colors.hairline
    };
    div()
        .id(id)
        .w(px(20.))
        .h(px(20.))
        .flex_none()
        .rounded(px(10.))
        .bg(ring)
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .child(div().w(px(16.)).h(px(16.)).rounded(px(8.)).bg(color))
        .on_click(handler)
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

#[cfg(test)]
mod tests {
    use super::{label_width, switch_label_width, FIELD_LABEL_SIZE, SWITCH_LABEL_SIZE};

    #[test]
    fn label_width_takes_longest_label() {
        // 中文按 1 个字宽（12px）+ 8px 间距
        assert_eq!(label_width(&["端口"]), 2. * FIELD_LABEL_SIZE + 8.);
        assert_eq!(
            label_width(&["端口", "波特率", "数据位", "停止位"]),
            3. * FIELD_LABEL_SIZE + 8.
        );
        assert_eq!(label_width(&["校验", "流控"]), 2. * FIELD_LABEL_SIZE + 8.);
    }

    #[test]
    fn label_width_counts_ascii_narrower() {
        // ASCII 按 0.55 个字宽：「远端 IP」= 2 + 3 * 0.55 = 3.65 字宽
        let w = label_width(&["远端 IP"]);
        assert!((w - (3.65 * FIELD_LABEL_SIZE + 8.)).abs() < 0.01, "{w}");
    }

    #[test]
    fn label_width_of_empty_group() {
        assert_eq!(label_width(&[]), 8.);
    }

    #[test]
    fn switch_label_width_takes_longest_label() {
        // 开关标签 12.5px + 10px 间距
        assert_eq!(
            switch_label_width(&["HEX 显示", "空闲断帧", "间隔断帧", "自定义断帧"]),
            5. * SWITCH_LABEL_SIZE + 10.
        );
        // 「HEX 发送」= 3 * 0.55 + 0.55（空格）+ 2 = 4.2 字宽
        let w = switch_label_width(&["HEX 发送", "定时发送"]);
        assert!((w - (4.2 * SWITCH_LABEL_SIZE + 10.)).abs() < 0.01, "{w}");
    }

    #[test]
    fn switch_label_width_of_empty_group() {
        assert_eq!(switch_label_width(&[]), 10.);
    }
}
