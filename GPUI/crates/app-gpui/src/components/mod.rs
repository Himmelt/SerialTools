//! 基础组件封装：业务视图只通过这里使用 gpui-component，不直接接触底层样式。
//!
//! 每个封装都从 [`crate::theme::AppTheme`] 取当前主题与密度：
//! 控件高度、圆角、间距、描边 / 阴影 / 实底标签、胶囊按钮都由主题决定，
//! 视图侧只描述语义（主要 / 次要 / 危险、是否小号、是否禁用……）。

pub mod button;
pub mod card;
pub mod input;
pub mod select;
pub mod switch;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

pub use button::{ButtonKind, StButton};
pub use card::Card;
pub use input::{mono_textarea, new_textarea_state, search_input, text_input};
pub use select::{new_select_state, SelectEvent, SelectOption, StSelectState};
pub use switch::{
    switch_row, switch_row_cfg, switch_row_cfg_end, switch_row_cfg_end_extra, SwitchRow,
};

/// 悬浮提示：给带 id 的元素挂原生 tooltip（内容沿用组件的 `Tooltip` 样式）。
///
/// 对应 Tauri2 里按钮上的 `title=`；GPUI 没有这个属性，统一用这条扩展链补上。
pub trait HintExt: Sized {
    fn hint(self, text: impl Into<SharedString>) -> Self;
}

impl HintExt for Stateful<Div> {
    fn hint(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
    }
}
