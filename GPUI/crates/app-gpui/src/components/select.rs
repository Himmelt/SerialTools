//! 下拉选择：对应 `app.css` 的 `.select-trigger` / `.select-content` / `.select-item`。
//!
//! 触发器高度 `--ctl-h`、左右内边距 10px、描边 `--hairline`、底色 `--panel-2`、
//! 圆角 `--radius-ctl`；弹层最大高度 260px（CSS `max-height: 260px`）。
//!
//! 选项是 [`SelectOption`]：显示文字与取值分开（端口名 / 波特率这类场景
//! 取值与显示常常不同），取值用 `SharedString` 回报给 `SelectEvent::Confirm`。

use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::*;

use crate::theme::{DesignTheme as _, font};

/// 下拉选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    /// 取值（`SelectEvent::Confirm` 回报的就是它）
    pub value: SharedString,
    /// 显示文字
    pub label: SharedString,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }

    /// 取值与显示文字相同的简写。
    pub fn simple(value: impl Into<SharedString>) -> Self {
        let value = value.into();
        Self {
            label: value.clone(),
            value,
        }
    }
}

impl SearchableListItem for SelectOption {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

/// 本应用的下拉状态类型。
pub type StSelectState = SelectState<SearchableVec<SelectOption>>;

/// 新建下拉状态；`selected` 是当前取值的字符串形式。
pub fn new_select_state(
    options: Vec<SelectOption>,
    selected: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<StSelectState> {
    let index = selected.and_then(|value| {
        options
            .iter()
            .position(|option| option.value.as_ref() == value)
            .map(|row| IndexPath::default().row(row))
    });
    cx.new(|cx| SelectState::new(SearchableVec::new(options), index, window, cx))
}

/// 下拉触发器（`.select-trigger`）。
pub fn select(state: &Entity<StSelectState>, cx: &App) -> Select<SearchableVec<SelectOption>> {
    let theme = cx.design();
    Select::new(state)
        .menu_max_h(px(260.))
        .h(theme.metrics.ctl_h)
        .px(px(10.))
        .py(px(0.))
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_color(theme.colors.hairline)
        .text_size(px(font::SIZE))
}
