//! 下拉选择：对应 `app.css` 的 `.select-trigger` / `.select-content` / `.select-item`。
//!
//! 这里没有用 gpui-component 的 `Select`：框架的弹层固定左对齐、宽度只取触发器宽度，
//! 而本应用要求「默认与下拉框一样宽；内容更长时按最长内容展开；默认与下拉框右对齐
//! （超出的部分往左展开），左侧放不下才左对齐往右展开」，所以触发器与弹层都自己画。
//!
//! 宽度与对齐规则（与 Tauri2 的 `align="end"` + floating-ui `flip` 等价）：
//! - 弹层宽度 = max(下拉框宽度, 最长选项文字宽度 + 行内边距)
//! - 往左展开后仍落在窗口内 → 与下拉框右对齐；否则与下拉框左对齐，往右展开
//!
//! 选项是 [`SelectOption`]：显示文字与取值分开（端口名 / 波特率这类场景
//! 取值与显示常常不同），取值用 `SharedString` 回报给 `SelectEvent::Confirm`。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::{Align, Placement, Positioner, POPUP_PRIORITY};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::icons;
use crate::theme::{font, DesignTheme as _};

/// 菜单内边距（`.select-content { padding: 4px }`）。
const MENU_PAD: f32 = 4.;
/// 选项行左右内边距（`.select-item { padding: 0 8px }`）。
const ITEM_PAD: f32 = 8.;
/// 选项行高（`.select-item { height: 28px }`）。
const ITEM_H: f32 = 28.;
/// 选项字号（`.select-item { font-size: 12.5px }`）。
const ITEM_FONT: f32 = 12.5;
/// 选项文字与勾选标记之间的间距（`.select-item { gap: 8px }`）。
const ITEM_GAP: f32 = 8.;
/// 勾选标记宽度（与 Tauri2 的 12×12 勾一致）。
const TICK_W: f32 = 12.;
/// 弹层与下拉框的间距（对应 Tauri2 的 `sideOffset={4}`）。
const MENU_OFFSET: f32 = 4.;
/// 弹层与窗口边缘的最小距离（框架 `Positioner::margin`）。
const EDGE_MARGIN: f32 = 8.;
/// 菜单最大高度（`.select-content { max-height: 260px }`）。
const MENU_MAX_H: f32 = 260.;
/// 空列表时图标上下的留白（框架的空状态用 `py-6`）。
const EMPTY_PAD: f32 = 24.;
/// 空列表时的图标尺寸（框架的空状态用 28px）。
const EMPTY_ICON: f32 = 28.;

/// 选项行与菜单自身的固定内边距之和：文字宽度之外还要放得下勾选标记。
const MENU_CHROME: f32 = ITEM_PAD * 2. + ITEM_GAP + TICK_W + MENU_PAD * 2.;

/// 选项前置图标（目前用于更新源选择）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectIcon {
    GitHub,
    AtomGit,
}

/// 下拉选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    /// 取值（`SelectEvent::Confirm` 回报的就是它）
    pub value: SharedString,
    /// 显示文字（选中后触发框里显示的就是它）
    pub label: SharedString,
    /// 列表里跟在主文字后面的灰色说明（串口的设备友好名）。
    /// 只出现在展开的列表里，选中后触发框只显示 `label`。
    pub desc: Option<SharedString>,
    /// 主文字前显示的小图标。
    pub icon: Option<SelectIcon>,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            desc: None,
            icon: None,
        }
    }

    /// 取值与显示文字相同的简写。
    pub fn simple(value: impl Into<SharedString>) -> Self {
        let value = value.into();
        Self {
            label: value.clone(),
            value,
            desc: None,
            icon: None,
        }
    }

    /// 追加灰色说明：列表里跟在主文字后面（选中后触发框里不显示）。
    pub fn desc(mut self, desc: impl Into<SharedString>) -> Self {
        let desc = desc.into();
        if !desc.trim().is_empty() {
            self.desc = Some(desc);
        }
        self
    }

    /// 设置前置图标。
    pub fn icon(mut self, icon: SelectIcon) -> Self {
        self.icon = Some(icon);
        self
    }
}

fn select_icon(icon: SelectIcon, size: f32, color: Hsla) -> AnyElement {
    // AtomGit 使用品牌色 rgb(218, 32, 62)，GitHub 跟随当前文字颜色。
    let icon_color = match icon {
        SelectIcon::GitHub => color,
        SelectIcon::AtomGit => rgb(0xda203e).into(),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            match icon {
                SelectIcon::GitHub => icons::github(size),
                SelectIcon::AtomGit => icons::atomgit(size),
            }
            .text_color(icon_color)
            .into_any_element(),
        )
        .into_any_element()
}

/// 下拉状态发出的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectEvent {
    /// 用户选中了某一项（`None` 表示清空选择）。
    Confirm(Option<SharedString>),
}

/// 下拉控件的状态。
pub struct StSelectState {
    options: Vec<SelectOption>,
    selected: Option<SharedString>,
    /// 菜单是否展开。
    open: bool,
    /// 未选中时的占位文字。
    placeholder: SharedString,
    /// 当前值不在候选里时，仍显示当前值并在后面追加这段灰色提示（如「 (无效)」）。
    missing_suffix: Option<SharedString>,
    /// 禁用标记：连接中 / 已连接时禁止改连接参数；`None` 表示始终可用。
    disabled: Option<Rc<Cell<bool>>>,
    /// 无缝嵌入外部容器：去掉自身边框 / 圆角 / 背景，由外层统一绘制。
    seamless: bool,
    /// 键盘高亮项下标（菜单展开时有效）。
    highlight: usize,
    /// 触发器在窗口中的位置（`on_prepaint` 量出来的），弹层按它定位。
    bounds: Cell<Bounds<Pixels>>,
    /// 最长选项文字的宽度（文本系统量出来的），决定弹层宽度与展开方向。
    label_width: Cell<Pixels>,
    /// 选项变了，要重量最长文字宽度。
    dirty: Cell<bool>,
    /// 最近一次「点击外部关掉菜单」时的鼠标位置：用来判断这一次按下是不是
    /// 正是把菜单关掉的那一下（点在触发器上时不该又把它打开）。
    closed_at: Cell<Option<Point<Pixels>>>,
    /// 键盘焦点句柄。
    focus: FocusHandle,
}

impl EventEmitter<SelectEvent> for StSelectState {}

impl StSelectState {
    /// 新建下拉状态；`selected` 是当前取值的字符串形式。
    pub fn new(
        options: Vec<SelectOption>,
        selected: Option<&str>,
        disabled: Option<Rc<Cell<bool>>>,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let focus = cx.focus_handle();
            Self {
                options,
                selected: selected.map(SharedString::from),
                open: false,
                placeholder: "请选择...".into(),
                missing_suffix: None,
                disabled,
                seamless: false,
                highlight: 0,
                bounds: Cell::new(Bounds::new(point(px(0.), px(0.)), size(px(0.), px(0.)))),
                label_width: Cell::new(px(0.)),
                dirty: Cell::new(true),
                closed_at: Cell::new(None),
                focus,
            }
        })
    }

    /// 替换选项（端口列表刷新、波特率候选变化时调用）。
    pub fn set_items(&mut self, options: Vec<SelectOption>, cx: &mut Context<Self>) {
        if self.options == options {
            return;
        }
        self.options = options;
        self.dirty.set(true);
        if self.selected_index().is_none() {
            self.highlight = 0;
        }
        cx.notify();
    }

    /// 无缝嵌入外部容器（更新源下拉与外层链接 / 复制按钮拼成一个整体）。
    pub fn set_seamless(&mut self, seamless: bool, cx: &mut Context<Self>) {
        if self.seamless != seamless {
            self.seamless = seamless;
            cx.notify();
        }
    }

    /// 设置当前取值（模型 → 控件）。
    pub fn set_selected_value(&mut self, value: &SharedString, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(value) {
            return;
        }
        self.selected = Some(value.clone());
        self.highlight = self.selected_index().unwrap_or(0);
        cx.notify();
    }

    /// 配置「当前值不在候选里」时显示的灰色后缀（如「 (无效)」）。
    pub fn set_missing_suffix(&mut self, suffix: Option<&str>, cx: &mut Context<Self>) {
        let next = suffix.map(SharedString::from);
        if self.missing_suffix == next {
            return;
        }
        self.missing_suffix = next;
        cx.notify();
    }

    /// 当前值不在候选列表里，但需要继续显示时返回它（不含后缀）。
    fn missing_value(&self) -> Option<SharedString> {
        if self.selected_index().is_some() {
            return None;
        }
        self.missing_suffix.as_ref()?;
        self.selected
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .cloned()
    }

    /// 收起菜单（切换会话、连接状态变化时复位）。
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        cx.notify();
    }

    fn is_disabled(&self) -> bool {
        self.disabled.as_ref().is_some_and(|flag| flag.get())
    }

    fn selected_index(&self) -> Option<usize> {
        let value = self.selected.as_ref()?;
        self.options
            .iter()
            .position(|option| &option.value == value)
    }

    fn selected_label(&self) -> Option<SharedString> {
        let index = self.selected_index()?;
        self.options.get(index).map(|option| option.label.clone())
    }

    fn selected_icon(&self) -> Option<SelectIcon> {
        let index = self.selected_index()?;
        self.options.get(index).and_then(|option| option.icon)
    }

    /// 量出最长选项文字的宽度：弹层宽度与展开方向都按它算。
    fn measure_label_width(&self, window: &Window) -> Pixels {
        let style = window.text_style();
        let font_size = px(ITEM_FONT);
        let measure = |text: &str| -> Pixels {
            // `shape_line` 不接受换行，端口描述里偶尔会带换行
            let text: SharedString = text.replace('\n', " ").into();
            let run = style.to_run(text.len());
            window
                .text_system()
                .shape_line(text, font_size, &[run], None)
                .width()
        };
        let mut width = px(0.);
        for option in &self.options {
            // 灰色说明也占宽度：列表里它跟在主文字后面
            let mut w = measure(&option.label);
            if option.icon.is_some() {
                w += px(15. + ITEM_GAP);
            }
            if let Some(desc) = &option.desc {
                w += px(ITEM_GAP) + measure(desc);
            }
            width = width.max(w);
        }
        width
    }

    /// 弹层宽度：默认与下拉框一样宽；内容更长时按最长内容展开。
    fn menu_width(&self, trigger_width: Pixels) -> Pixels {
        (self.label_width.get() + px(MENU_CHROME)).max(trigger_width)
    }

    /// 展开方向：默认与下拉框右对齐（超出的往左展开），左侧放不下才左对齐往右展开。
    fn menu_align(&self, trigger_width: Pixels, bounds: Bounds<Pixels>) -> Align {
        menu_align(self.menu_width(trigger_width), trigger_width, bounds.left())
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
        } else {
            self.open = true;
            self.highlight = self.selected_index().unwrap_or(0);
        }
        cx.notify();
    }

    /// 选中某一项：写回取值、收起菜单并发出事件。
    fn confirm(&mut self, value: SharedString, cx: &mut Context<Self>) {
        self.selected = Some(value.clone());
        self.open = false;
        cx.notify();
        cx.emit(SelectEvent::Confirm(Some(value)));
    }

    /// 点击菜单外部：收起菜单。
    fn close_from_outside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        // 记住这一次鼠标位置：紧接着点到触发器上时，别又把菜单打开
        self.closed_at.set(Some(window.mouse_position()));
        cx.notify();
    }

    /// 触发器上的按下：展开 / 收起菜单。
    fn on_trigger_mouse_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_disabled() {
            return;
        }
        // 刚才那次「点击外部」就是这一下按出来的（点在触发器上），不要再展开
        if self.closed_at.replace(None) == Some(window.mouse_position()) {
            return;
        }
        self.focus.focus(window, cx);
        self.toggle(cx);
    }

    /// 键盘操作：上下移动高亮、回车选中、Esc 取消、首字母定位。
    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.is_disabled() {
            return;
        }
        let len = self.options.len();
        if len == 0 {
            return;
        }
        match event.keystroke.key.as_str() {
            "down" => {
                if !self.open {
                    self.open = true;
                    self.highlight = self.selected_index().unwrap_or(0);
                } else {
                    self.highlight = (self.highlight + 1) % len;
                }
                cx.notify();
            }
            "up" => {
                if !self.open {
                    self.open = true;
                    self.highlight = self.selected_index().unwrap_or(0);
                } else {
                    self.highlight = (self.highlight + len - 1) % len;
                }
                cx.notify();
            }
            "enter" | "space" => {
                if self.open {
                    if let Some(option) = self.options.get(self.highlight) {
                        let value = option.value.clone();
                        self.confirm(value, cx);
                    }
                } else {
                    self.open = true;
                    self.highlight = self.selected_index().unwrap_or(0);
                    cx.notify();
                }
            }
            "escape" => {
                if self.open {
                    self.open = false;
                    cx.notify();
                }
            }
            _ => {
                // 首字母定位：跳到下一个以该字符开头的选项
                let Some(ch) = event.keystroke.key.chars().next() else {
                    return;
                };
                if !ch.is_alphanumeric() {
                    return;
                }
                let ch = ch.to_lowercase().next().unwrap_or(ch);
                let start = if self.open {
                    (self.highlight + 1) % len
                } else {
                    0
                };
                for step in 0..len {
                    let index = (start + step) % len;
                    let label = self.options[index].label.to_lowercase();
                    if label.starts_with(ch) {
                        self.open = true;
                        self.highlight = index;
                        cx.notify();
                        return;
                    }
                }
            }
        }
    }
}

/// 新建下拉状态；`selected` 是当前取值的字符串形式。
pub fn new_select_state(
    options: Vec<SelectOption>,
    selected: Option<&str>,
    disabled: Option<Rc<Cell<bool>>>,
    cx: &mut App,
) -> Entity<StSelectState> {
    StSelectState::new(options, selected, disabled, cx)
}

/// 弹层的展开方向。
///
/// 默认与下拉框右对齐（超出的部分往左展开）；只有左侧（到窗口边缘）确实
/// 放不下时才左对齐、往右展开。
fn menu_align(menu_width: Pixels, trigger_width: Pixels, trigger_left: Pixels) -> Align {
    let extra = (menu_width - trigger_width).max(px(0.));
    if trigger_left - extra >= px(EDGE_MARGIN) {
        Align::End
    } else {
        Align::Start
    }
}

impl Render for StSelectState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.design();
        let disabled = self.is_disabled();
        if self.dirty.replace(false) {
            self.label_width.set(self.measure_label_width(window));
        }

        let selected = self.selected_label();
        let selected_icon = self.selected_icon();
        let missing_value = self.missing_value();
        let has_value = selected.is_some() || missing_value.is_some();
        let entity_id = cx.entity_id();

        let label = if let Some(value) = missing_value {
            let suffix = self.missing_suffix.clone().unwrap_or_default();
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .truncate()
                        .child(value),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.colors.dim)
                        .child(suffix),
                )
        } else if let Some(icon) = selected_icon {
            let display = selected.unwrap_or_else(|| self.placeholder.clone());
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .gap(px(6.))
                .overflow_hidden()
                .child(select_icon(icon, 15., theme.colors.text))
                .child(
                    div()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .truncate()
                        .child(display),
                )
        } else {
            let display = selected.unwrap_or_else(|| self.placeholder.clone());
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .child(display)
        };
        let seamless = self.seamless;
        let trigger = div()
            .id(("select-trigger", entity_id))
            .relative()
            .w_full()
            .when(seamless, |this| this.h_full())
            .when(!seamless, |this| this.h(theme.metrics.ctl_h))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .when(!seamless, |this| {
                this.rounded(theme.metrics.radius_ctl)
                    .bg(theme.colors.panel_2)
                    .border_1()
                    .border_color(if self.open {
                        theme.accent
                    } else {
                        theme.colors.hairline
                    })
            })
            .text_size(px(font::SIZE))
            .text_color(if has_value {
                theme.colors.text
            } else {
                theme.colors.dim
            })
            .cursor(CursorStyle::PointingHand)
            .when(disabled, |this| {
                this.opacity(0.5).cursor(CursorStyle::Arrow)
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.on_key_down(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.on_trigger_mouse_down(window, cx)),
            )
            .on_prepaint({
                let entity = cx.entity();
                move |bounds, _, cx| entity.update(cx, |state, _| state.bounds.set(bounds))
            })
            .child(label)
            .child(
                icons::chevron_down(12.)
                    .flex_none()
                    .text_color(theme.colors.dim),
            );

        let mut root = div().w_full().when(seamless, |this| {
            this.h_full().flex().items_center()
        });
        root = root.child(trigger);

        if self.open {
            let bounds = self.bounds.get();
            // 触发器还没量过位置（第一帧）时先不弹层
            if bounds.size.width > px(0.) {
                let trigger_width = bounds.size.width;
                let align = self.menu_align(trigger_width, bounds);
                let menu = self.render_menu(cx, trigger_width);
                root = root.child(
                    deferred(
                        Positioner::side(bounds)
                            .placement(Placement::Bottom)
                            .align(align)
                            .offset(px(MENU_OFFSET))
                            .margin(px(EDGE_MARGIN))
                            .occlude()
                            .child(menu),
                    )
                    .with_priority(POPUP_PRIORITY),
                );
            }
        }

        root
    }
}

impl StSelectState {
    /// 菜单（`.select-content` / `.select-item`）。
    fn render_menu(&mut self, cx: &mut Context<Self>, trigger_width: Pixels) -> Stateful<Div> {
        let theme = cx.design();
        let entity_id = cx.entity_id();

        let mut list = div()
            .id(ElementId::named_usize(
                format!("select-menu-{entity_id}"),
                0,
            ))
            .flex()
            .flex_col()
            .min_w(trigger_width)
            .max_h(px(MENU_MAX_H))
            .overflow_y_scroll()
            .p(px(MENU_PAD))
            .bg(theme.colors.panel)
            .border_1()
            .border_color(theme.colors.hairline)
            .rounded(theme.metrics.radius_ctl)
            .shadow(theme.pop_shadows())
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.close_from_outside(window, cx)),
            );

        // 空列表：给一个空状态图标（与 gpui-component 的 Select 一致），
        // 否则弹层只剩一条扁扁的边。
        if self.options.is_empty() {
            return list.child(
                div().flex().justify_center().py(px(EMPTY_PAD)).child(
                    Icon::new(IconName::Inbox)
                        .size(px(EMPTY_ICON))
                        .text_color(theme.colors.dim.opacity(0.6)),
                ),
            );
        }

        for index in 0..self.options.len() {
            let option = self.options[index].clone();
            let is_selected = self.selected.as_ref() == Some(&option.value);
            let is_highlight = self.highlight == index && self.open;
            let value = option.value.clone();

            list = list.child(
                div()
                    .id(ElementId::named_usize(
                        format!("select-item-{entity_id}"),
                        index,
                    ))
                    .h(px(ITEM_H))
                    .px(px(ITEM_PAD))
                    .flex()
                    .items_center()
                    .gap(px(ITEM_GAP))
                    .rounded(theme.metrics.radius_sm)
                    .text_size(px(ITEM_FONT))
                    .text_color(theme.colors.text)
                    .whitespace_nowrap()
                    .cursor(CursorStyle::PointingHand)
                    .when(is_highlight, |this| this.bg(theme.colors.hover))
                    .hover(|this| this.bg(theme.colors.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.confirm(value.clone(), cx)))
                    // 主文字 + 灰色说明（说明只在列表里出现，触发框只显示主文字）
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(ITEM_GAP))
                            .flex_1()
                            .min_w(px(0.))
                            .when_some(option.icon, |this, icon| {
                                this.child(select_icon(icon, 15., theme.colors.text))
                            })
                            .child(div().flex_none().child(option.label.clone()))
                            .when_some(option.desc.clone(), |this, desc| {
                                this.child(
                                    div()
                                        .min_w(px(0.))
                                        .flex_1()
                                        .truncate()
                                        .text_color(theme.colors.dim)
                                        .child(desc),
                                )
                            }),
                    )
                    .child(
                        icons::checkmark(12.)
                            .flex_none()
                            .text_color(theme.accent)
                            .opacity(if is_selected { 1. } else { 0. }),
                    ),
            );
        }

        list
    }
}

#[cfg(test)]
mod tests {
    use super::{menu_align, SelectIcon, SelectOption, EDGE_MARGIN, MENU_CHROME};
    use gpui_kit::base::Align;
    use gpui_kit::px;

    #[test]
    fn option_keeps_value_label_and_desc_apart() {
        let option = SelectOption::new("COM3", "COM3").desc("USB-SERIAL");
        assert_eq!(&*option.value, "COM3");
        // 主文字与灰色说明分开：触发框只显示主文字
        assert_eq!(&*option.label, "COM3");
        assert_eq!(option.desc.as_deref(), Some("USB-SERIAL"));
    }

    #[test]
    fn empty_desc_is_dropped() {
        let option = SelectOption::new("COM3", "COM3").desc("  ");
        assert!(option.desc.is_none());
    }

    #[test]
    fn option_can_carry_icon() {
        let option = SelectOption::new("github", "GitHub").icon(SelectIcon::GitHub);
        assert_eq!(option.icon, Some(SelectIcon::GitHub));
        assert_eq!(SelectOption::simple("x").icon, None);
    }

    #[test]
    fn simple_option_uses_value_as_label() {
        let option = SelectOption::simple("115200");
        assert_eq!(&*option.value, "115200");
        assert_eq!(&*option.label, "115200");
    }

    #[test]
    fn menu_chrome_covers_item_padding_and_checkmark() {
        // 选项行 8+8 内边距 + 8 间距 + 12 勾 + 菜单 4+4 内边距
        assert_eq!(MENU_CHROME, 44.);
    }

    #[test]
    fn menu_is_right_aligned_while_the_left_side_has_room() {
        // 与下拉框一样宽：右对齐
        assert_eq!(menu_align(px(200.), px(200.), px(100.)), Align::End);
        // 宽出 20px，往左展开后仍落在窗口里：右对齐
        assert_eq!(menu_align(px(220.), px(200.), px(100.)), Align::End);
        // 刚好顶到窗口左边缘：仍算放得下
        assert_eq!(
            menu_align(px(100. + EDGE_MARGIN), px(200.), px(100.)),
            Align::End
        );
    }

    #[test]
    fn menu_falls_back_to_left_alignment_when_the_left_side_is_too_small() {
        // 宽出 100px，左侧只剩 100px：放不下 → 左对齐往右展开
        assert_eq!(menu_align(px(300.), px(200.), px(100.)), Align::Start);
        // 下拉框本身就贴着窗口左边缘：任何超出都放不下
        assert_eq!(menu_align(px(210.), px(200.), px(8.)), Align::Start);
    }
}
