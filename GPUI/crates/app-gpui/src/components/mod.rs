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
pub mod tag;

pub use button::{ButtonKind, StButton};
pub use card::Card;
pub use input::{mono_textarea, new_input_state, new_textarea_state, text_input};
pub use select::{SelectOption, StSelectState, new_select_state, select};
pub use switch::{switch, switch_row};
pub use tag::{DirTagStyle, dir_label, dir_tag, dir_tag_themed, invis_tag, InvisKind};
