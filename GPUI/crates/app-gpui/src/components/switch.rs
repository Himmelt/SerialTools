//! 开关：对应 `app.css` 的 `.sw` / `.switch`。
//!
//! 轨道底色 `--track`，选中时换成强调色，滑块白色。点标签同样切换。
//!
//! 两种排布：
//! - [`switch_row_cfg`]：标签在左、开关紧跟其后（同组用 `switch_label_width`
//!   定宽对齐），用于设置页这类窄栏。
//! - [`switch_row_cfg_end`]：标签靠左、开关推到行尾，右对齐到**所在栏的右边缘**。
//!   行是左右两半分栏时（`1fr 1fr`），开关对齐到各自那一半的右边缘，
//!   不是整张卡片的右边缘。
//! - [`switch_row_cfg_end_extra`]：同上，但开关前面多一个附加按钮
//!   （如「自定义断帧」那一行的铅笔），「附加按钮 + 开关」一起靠行右端。

use std::sync::Arc;

use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::HintExt as _;
use crate::theme::DesignTheme as _;

/// 开关在行内的位置。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SwitchAlign {
    /// 紧跟标签其后（默认）：标签定宽，同组开关排成一列。
    Near,
    /// 推到行尾（右对齐）：标签靠左，开关对齐到**所在栏的右边缘**。
    End,
}

/// 「标签 + 开关」一行（`.sw`）。
///
/// 排布默认是**标签在左、开关紧跟其后**；同组开关用
/// [`crate::views::widgets::switch_label_width`] 算一个共用的标签宽度，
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
    switch_row_cfg(
        SwitchRow {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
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
///
/// 排布：**标签在左、开关紧跟其后**。同组开关靠 `label_width` 定宽对齐。
pub fn switch_row_cfg(
    row: SwitchRow,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    switch_row_impl(row, SwitchAlign::Near, None, cx, on_change)
}

/// 「标签 + 开关」一行，**开关右对齐**到所在栏的右边缘。
///
/// 标签靠左、开关推到行尾（两端对齐）。行是左右两半分栏时，
/// 开关对齐到各自那一半的右边缘，不是整张卡片的右边缘。
/// `label_width` 在这里不生效：开关已经贴到行尾，不再靠定宽对齐。
pub fn switch_row_cfg_end(
    row: SwitchRow,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    switch_row_impl(row, SwitchAlign::End, None, cx, on_change)
}

/// 「标签 + 附加按钮 + 开关」一行，**开关右对齐**到所在栏的右边缘。
///
/// 附加按钮（如「自定义断帧」那一行的铅笔）排在开关**前面**，
/// 和开关一起靠行右端：标签占满剩余空间，把这一组推到右边。
pub fn switch_row_cfg_end_extra(
    row: SwitchRow,
    extra: AnyElement,
    cx: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    switch_row_impl(row, SwitchAlign::End, Some(extra), cx, on_change)
}

/// 开关行的统一实现。
fn switch_row_impl(
    row: SwitchRow,
    align: SwitchAlign,
    extra: Option<AnyElement>,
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
    // 有附加按钮时标签要占满剩余空间，把「附加按钮 + 开关」推到行右端。
    let label_grows = extra.is_some();

    let mut out = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .when(!disabled, |this| this.cursor(CursorStyle::PointingHand))
        .when(disabled, |this| this.opacity(0.55));
    // `Near`：开关紧跟标签其后（不用两端对齐把开关推到行尾），
    // 标签定宽时同一列的开关才会对齐。
    // `End`：标签靠左，开关推到本行右端（右对齐到所在栏的右边缘）。
    // 行必须占满整栏（w_full），否则开关只会贴到内容宽度处。
    let label_width = match align {
        SwitchAlign::Near => row.label_width,
        SwitchAlign::End => None,
    };
    out = match (align, label_grows) {
        (SwitchAlign::Near, _) => out,
        // 有附加按钮时标签自己撑开，「附加按钮 + 开关」这组自然靠行右端，
        // 不用两端对齐（否则附加按钮会被顶到中间）。
        (SwitchAlign::End, true) => out.w_full(),
        (SwitchAlign::End, false) => out.w_full().justify_between(),
    };
    out = match label_width {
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
        None if label_grows => out.child(
            div()
                .id(label_id)
                .flex_1()
                .min_w(px(0.))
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

    // 附加按钮排在开关前面（紧挨开关）。
    if let Some(extra) = extra {
        out = out.child(div().flex_none().child(extra));
    }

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
