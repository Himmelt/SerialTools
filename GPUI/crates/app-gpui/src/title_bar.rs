//! 自绘标题栏：左侧应用名与当前会话标签，右侧最小化 / 最大化 / 关闭。
//!
//! Windows 上**不自己处理拖拽与窗口按钮的点击**：
//! - 标题栏空白区标记为 [`WindowControlArea::Drag`]（等价 `HTCAPTION`），
//!   拖拽、双击最大化、Win11 Snap Layouts 都由系统处理；
//! - 最小化 / 最大化 / 关闭按钮上报各自的 control area（`HTMINBUTTON` /
//!   `HTMAXBUTTON` / `HTCLOSE`），点击由系统转成对应窗口消息；
//! - 因此**按钮绝不能放进拖拽区**——命中测试按绘制顺序取第一个命中的区域，
//!   放进拖拽区会被 `HTCAPTION` 吞掉点击。工具按钮与窗口按钮都是拖拽区的兄弟节点。
//!
//! 关闭按钮的点击最终走 `WM_CLOSE` → [`Window::on_window_should_close`]，
//! 关闭拦截见 `crate::window`。

use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, TITLE_BAR_HEIGHT};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::HintExt;
use crate::icons;

/// 标题栏左侧的应用名。
pub const APP_NAME: &str = "SerialTools";

/// 窗口控制按钮宽度（与 Tauri2 的 `.win-controls .tb-btn { width: 46px }` 一致）。
const CONTROL_WIDTH: Pixels = px(46.);
/// 标题栏工具按钮宽度。
const TOOL_BUTTON_WIDTH: Pixels = px(30.);

/// 标题栏宿主：外壳实现它，标题栏通过它取会话标签、切换折叠与请求关闭。
pub trait TitleBarHost: Sized + 'static {
    /// 侧栏是否已收起。
    fn side_collapsed(&self) -> bool;

    /// 右栏是否已收起。
    fn right_collapsed(&self) -> bool;

    /// 折叠 / 展开侧栏。
    fn toggle_side(&mut self, cx: &mut Context<Self>);

    /// 折叠 / 展开右栏。
    fn toggle_right(&mut self, cx: &mut Context<Self>);

    /// 请求关闭窗口。Windows 上系统会自己把 ✕ 转成关闭请求，
    /// 这里只在其它平台兜底，或由外壳主动调用。
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// 是否显示明暗主题切换按钮（主题由别的模块负责，默认不显示）。
    fn show_theme_toggle(&self) -> bool {
        false
    }

    /// 快捷键说明弹窗是否打开。
    fn shortcuts_open(&self) -> bool {
        false
    }

    /// 打开 / 关闭快捷键说明弹窗。
    fn toggle_shortcuts(&mut self, _cx: &mut Context<Self>) {}

    /// 当前是否为暗色主题。
    fn is_dark(&self) -> bool {
        false
    }

    /// 切换明暗主题。
    fn toggle_theme(&mut self, _cx: &mut Context<Self>) {}
}

#[derive(Clone, Copy)]
struct BarColors {
    foreground: Hsla,
    muted: Hsla,
    hover: Hsla,
    active: Hsla,
    danger: Hsla,
    danger_foreground: Hsla,
    accent: Hsla,
    accent_foreground: Hsla,
}

/// 渲染自绘标题栏。高度固定为 [`TITLE_BAR_HEIGHT`]。
pub fn render_title_bar<H: TitleBarHost>(
    host: &H,
    window: &Window,
    cx: &mut Context<H>,
) -> impl IntoElement {
    let theme = cx.theme();
    let colors = BarColors {
        foreground: theme.foreground,
        muted: theme.muted_foreground,
        hover: theme.secondary_hover,
        active: theme.secondary_active,
        danger: theme.danger,
        danger_foreground: theme.danger_foreground,
        accent: theme.accent,
        accent_foreground: theme.accent_foreground,
    };
    let bar_bg = theme.title_bar;
    let bar_border = theme.title_bar_border;

    let side_collapsed = host.side_collapsed();
    let right_collapsed = host.right_collapsed();
    let maximized = window.is_maximized();
    let show_theme = host.show_theme_toggle();
    let is_dark = host.is_dark();
    let shortcuts_open = host.shortcuts_open();

    let on_toggle_side = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_side(cx));
    let on_toggle_right = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_right(cx));
    let on_toggle_theme = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_theme(cx));
    let on_shortcuts = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_shortcuts(cx));
    let on_minimize = cx.listener(|_this, _: &ClickEvent, window, _cx| window.minimize_window());
    let on_maximize = cx.listener(|_this, _: &ClickEvent, window, _cx| window.zoom_window());
    let on_close = cx.listener(|this, _: &ClickEvent, window, cx| this.request_close(window, cx));

    div()
        .id("title-bar")
        .flex()
        .flex_row()
        .items_center()
        .h(TITLE_BAR_HEIGHT)
        .flex_shrink_0()
        .bg(bar_bg)
        .border_b_1()
        .border_color(bar_border)
        // 左侧：应用名与当前会话标签。整块是拖拽区。
        .child(
            div()
                .id("title-bar-start")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .h_full()
                .pl(px(12.))
                .pr(px(8.))
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(logo(colors))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.foreground)
                        .child(APP_NAME),
                ),
        )
        // 侧栏折叠：Tauri2 把它放在标题左侧、拖拽区之外
        .child(tool_button(
            "title-bar-toggle-side",
            !side_collapsed,
            "折叠 / 展开侧栏",
            colors,
            panel_toggle_icon(true, !side_collapsed, colors),
            on_toggle_side,
        ))
        // 中间空白：拖拽区（拖动窗口、双击最大化、Snap Layouts）
        .child(
            div()
                .id("title-bar-fill")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // 工具按钮：必须是拖拽区的兄弟节点，否则点击会被 HTCAPTION 吞掉
        .child(tool_button(
            "title-bar-shortcuts",
            shortcuts_open,
            "快捷键说明",
            colors,
            icons::keyboard(18.)
                .text_color(colors.foreground)
                .into_any_element(),
            on_shortcuts,
        ))
        .child(tool_button(
            "title-bar-toggle-right",
            !right_collapsed,
            "折叠 / 展开右栏",
            colors,
            panel_toggle_icon(false, !right_collapsed, colors),
            on_toggle_right,
        ))
        .when(show_theme, |this| {
            this.child(tool_button(
                "title-bar-toggle-theme",
                is_dark,
                "切换明暗主题",
                colors,
                theme_icon(is_dark, colors.foreground),
                on_toggle_theme,
            ))
        })
        // 窗口控制按钮
        .child(window_control(
            "title-bar-minimize",
            WindowControlArea::Min,
            false,
            colors,
            icons::minimize(18.)
                .text_color(colors.foreground)
                .into_any_element(),
            on_minimize,
        ))
        .child(window_control(
            "title-bar-maximize",
            WindowControlArea::Max,
            false,
            colors,
            if maximized {
                icons::restore(18.)
            } else {
                icons::maximize(18.)
            }
            .text_color(colors.foreground)
            .into_any_element(),
            on_maximize,
        ))
        .child(window_control(
            "title-bar-close",
            WindowControlArea::Close,
            true,
            colors,
            // 关闭按钮悬停时底色变红、前景转白，用会继承 `text_color` 的组件图标
            Icon::new(IconName::WindowClose)
                .with_size(px(18.))
                .into_any_element(),
            on_close,
        ))
}

/// 应用标记：强调色圆角方块 + S 形描边 + 右上角青色圆点
/// （与 Tauri2 的 `LogoMark` 同一路径，`.logo` 30px / `.logo-mark` 22px）。
fn logo(colors: BarColors) -> AnyElement {
    /// Tauri2 `LogoMark` 里圆点的位置（相对 22px 标记）。
    const DOT: f32 = 3.4;
    div()
        .w(px(30.))
        .h(px(30.))
        .flex_none()
        .rounded(px(8.))
        .bg(colors.accent)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .relative()
                .w(px(22.))
                .h(px(22.))
                .child(
                    icons::logo(22.)
                        .text_color(colors.accent_foreground)
                        .into_any_element(),
                )
                // 圆点圆心在 SVG 的 (365.8, 136.4)，换算到 22px 标记上约在右上角
                .child(
                    div()
                        .absolute()
                        .left(px(17.))
                        .top(px(0.))
                        .w(px(DOT))
                        .h(px(DOT))
                        .rounded(px(DOT / 2.))
                        .bg(crate::theme::parse_hex_or("#2dd4bf", colors.accent)),
                ),
        )
        .into_any_element()
}

/// 侧栏 / 右栏折叠图标：展开状态下用主题色描边并填充较窄的一侧。
fn panel_toggle_icon(left: bool, on: bool, colors: BarColors) -> AnyElement {
    let line = if on { colors.accent } else { colors.muted };
    let mut frame = div()
        .relative()
        .w(px(18.))
        .h(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(line);
    if on {
        let fill = div()
            .absolute()
            .top(px(1.))
            .bottom(px(1.))
            .w(px(5.))
            .rounded(px(1.))
            .bg(colors.accent);
        frame = frame.child(if left {
            fill.left(px(1.))
        } else {
            fill.right(px(1.))
        });
    }
    let divider = div()
        .absolute()
        .top(px(1.))
        .bottom(px(1.))
        .w(px(1.))
        .bg(line);
    frame = frame.child(if left {
        divider.left(px(6.))
    } else {
        divider.right(px(6.))
    });
    frame.into_any_element()
}

/// 明暗主题图标（Tauri2 的 `SunIcon` / `MoonIcon`）。
fn theme_icon(dark: bool, color: Hsla) -> AnyElement {
    let icon = if dark {
        icons::moon(18.)
    } else {
        icons::sun(18.)
    };
    icon.text_color(color).into_any_element()
}

/// 标题栏工具按钮：普通可点击元素，不上报 control area。
fn tool_button<F>(
    id: &'static str,
    on: bool,
    hint: &'static str,
    colors: BarColors,
    icon: AnyElement,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .id(id)
        .w(TOOL_BUTTON_WIDTH)
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .text_color(if on { colors.foreground } else { colors.muted })
        .hover(|style| style.bg(colors.hover).text_color(colors.foreground))
        .active(|style| style.bg(colors.active))
        .on_click(on_click)
        .child(icon)
        .hint(hint)
}

/// 窗口控制按钮。
///
/// Windows 上只上报 control area，点击由系统处理（最小化 / 最大化 / `WM_CLOSE`）；
/// 其它平台没有非客户区命中测试，兜底用点击回调。
fn window_control<F>(
    id: &'static str,
    area: WindowControlArea,
    danger: bool,
    colors: BarColors,
    icon: AnyElement,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div()
        .id(id)
        .w(CONTROL_WIDTH)
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .text_color(colors.foreground)
        .hover(|style| {
            if danger {
                style.bg(colors.danger).text_color(colors.danger_foreground)
            } else {
                style.bg(colors.hover)
            }
        })
        .active(|style| {
            if danger {
                style.bg(colors.danger).text_color(colors.danger_foreground)
            } else {
                style.bg(colors.active)
            }
        })
        .window_control_area(area)
        // Windows 上系统已经处理点击，再挂回调会重复触发
        .when(cfg!(not(target_os = "windows")), |this| {
            this.on_click(on_click)
        })
        .child(icon)
}
