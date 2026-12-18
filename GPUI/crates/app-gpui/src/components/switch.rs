//! 开关：对应 `app.css` 的 `.sw` / `.switch`。
//!
//! 轨道底色 `--track`，选中时换成强调色，滑块白色。
//! 标签在左、开关在右，两端对齐（`.sw { justify-content: space-between }`），
//! 点标签同样切换。

use std::sync::Arc;

use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::HintExt as _;
use crate::theme::DesignTheme as _;

/// 「标签 + 开关」一行（`.sw`）。
///
/// 排布统一：**标签在左、开关紧跟其后**（不用两端对齐把开关推到行尾）。
/// 同组开关用 [`crate::views::widgets::switch_label_width`] 算一个共用的标签宽度，
/// 开关才会整齐地排在同一个位置。
///
/// `on_change` 是受控回调：拿到想要的新值后写回状态并 `cx.notify()`。
pub fn switch_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    switch_row_disabled(id, label, checked, false, cx, on_change)
}

/// 「标签 + 开关」一行（可禁用）。
pub fn switch_row_disabled(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    switch_row_cfg(
        SwitchRow {
            id: id.into(),
            label: label.into(),
            checked,
            disabled,
            label_width: None,
            tip: None,
        },
        cx,
        on_change,
    )
}

/// 一行「标签 + 开关」的配置。
pub struct SwitchRow {
    pub id: ElementId,
    pub label: SharedString,
    pub checked: bool,
    pub disabled: bool,
    /// 标签列宽：`Some` 时标签定宽（同列的开关才能对齐）；`None` 时按自然宽度排。
    pub label_width: Option<f32>,
    /// 悬浮气泡里的说明文字。
    pub tip: Option<String>,
}

/// 「标签 + 开关」一行（可定宽标签 + 悬浮气泡）。
pub fn switch_row_cfg(
    row: SwitchRow,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let theme = cx.design();
    let id = row.id;
    let label = row.label;
    let checked = row.checked;
    let disabled = row.disabled;
    let label_id = ElementId::NamedChild(Arc::new(id.clone()), "label".into());
    let on_label = on_change.clone();
    // 可视标签在 Switch 外面（为了两端对齐），开关自身没有可见文字，
    // 必须显式补上无障碍名称，否则读屏软件只能读到一个匿名开关。
    let accessible = label.clone();

    let mut out = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .when(!disabled, |this| this.cursor(CursorStyle::PointingHand))
        .when(disabled, |this| this.opacity(0.55));
    // 开关紧跟标签其后（不用两端对齐把开关推到行尾）。
    // 标签定宽时同一列的开关才会对齐。
    out = match row.label_width {
        Some(w) => out.child(
            div()
                .id(label_id)
                .w(px(w))
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(12.5))
                .text_color(theme.colors.text)
                .when(!disabled, |this| {
                    this.cursor(CursorStyle::PointingHand)
                        .on_click(move |_, window, cx| on_label(!checked, window, cx))
                })
                .child(label),
        ),
        None => out.child(
            div()
                .id(label_id)
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(12.5))
                .text_color(theme.colors.text)
                .when(!disabled, |this| {
                    this.cursor(CursorStyle::PointingHand)
                        .on_click(move |_, window, cx| on_label(!checked, window, cx))
                })
                .child(label),
        ),
    };

    let tip_id = ElementId::NamedChild(Arc::new(id.clone()), "tip".into());
    let out = out.child(
        Switch::new(id)
            .checked(checked)
            .disabled(disabled)
            .color(theme.accent)
            .accessibility_label(accessible)
            .on_change(move |value, window, cx| on_change(*value, window, cx)),
    );

    match row.tip {
        Some(tip) => out.id(tip_id).hint(tip).into_any_element(),
        None => out.into_any_element(),
    }
}
