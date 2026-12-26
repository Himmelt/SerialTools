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
//!
//! **与 Tauri2 保持一致**：高度、左右留白、按钮宽度、图标、悬停 / 选中配色、
//! 分隔线全部对齐 `Tauri2/ui-react/src/styles/app.css` 的
//! `.titlebar` / `.tb-btn` / `.logo` / `.tb-sep` 规则，
//! 以及 `Tauri2/ui-react/src/components/TitleBar.tsx` 的结构与图标。
//! 改一边要同步另一边。

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::ThemeMode;

use crate::components::HintExt;
use crate::icons;
use crate::theme::DesignTheme as _;

/// 标题栏左侧的应用名。
pub const APP_NAME: &str = "SerialTools";

/// 标题栏高度（Tauri2 的 `--titlebar-h: 48px`）。
///
/// **不要**用 `gpui_kit::component::TITLE_BAR_HEIGHT`——那是 gpui-component 自己
/// 的 34px，和本项目自绘标题栏的 48px 对不上。
pub const TITLE_BAR_HEIGHT: Pixels = px(48.);

/// 标题栏内元素间距（Tauri2 `.titlebar { gap: 12px }`）。
const BAR_GAP: Pixels = px(12.);

/// 标题栏左侧留白（Tauri2 `.titlebar { padding: 0 0 0 14px }`）。
const BAR_PADDING_LEFT: Pixels = px(14.);

/// 工具按钮尺寸（Tauri2 `.tb-btn { width: 34px; height: 34px; border-radius: 50% }`）：
/// 正方形 + 圆形悬浮底色，在 48px 标题栏里垂直居中。
const TOOL_BUTTON_WIDTH: Pixels = px(34.);

/// 窗口控制按钮宽度（Tauri2 `.win-controls .tb-btn { width: 46px }`）。
const CONTROL_WIDTH: Pixels = px(46.);

/// 分隔线高度（Tauri2 `.tb-sep { height: 20px }`）。
const SEPARATOR_HEIGHT: Pixels = px(20.);

/// 关闭按钮悬浮底色（Tauri2 `.tb-btn.winbtn.close:hover { background: #e81123 }`）。
fn close_hover_bg() -> Hsla {
    rgb(0xe81123).into()
}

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

    /// 打开 / 关闭快捷键说明弹窗。
    fn toggle_shortcuts(&mut self, _cx: &mut Context<Self>) {}

    /// 当前主题模式（亮色 / 暗色 / 自动）。
    fn theme_mode(&self) -> ThemeMode {
        ThemeMode::Light
    }

    /// 切换主题模式（亮色 → 暗色 → 自动 → 亮色）。
    fn toggle_theme(&mut self, _cx: &mut Context<Self>) {}

    /// 打开设置页的「关于」页签。
    fn open_about(&mut self, _cx: &mut Context<Self>) {}

    /// 打开更新中心（标题栏云朵下载按钮）。
    fn request_update(&mut self, _cx: &mut Context<Self>) {}

    /// 是否有可用更新（标题栏更新按钮右上角红点）。
    fn update_available(&self) -> bool {
        false
    }

    /// 后台下载进度（0~1）；关闭更新弹窗且正在下载 / 校验时显示进度圈。
    fn update_background_progress(&self) -> Option<f32> {
        None
    }

    /// 更新按钮的悬浮提示（发现新版本 / 后台下载进度 / 更新中心）。
    fn update_hint(&self) -> String {
        "更新中心".to_string()
    }
}

#[derive(Clone, Copy)]
struct BarColors {
    /// 正文色（`--text`），标题栏图标按钮统一使用
    foreground: Hsla,
    /// 悬浮底色（`--hover`）
    hover: Hsla,
    /// 标题栏底色（`--panel`）
    bar_bg: Hsla,
    /// 描边 / 分隔线（`--hairline`）
    hairline: Hsla,
    /// 强调色（`--accent`）
    accent: Hsla,
    /// 强调色上的前景色（`--on-accent`）
    accent_foreground: Hsla,
    /// 关闭按钮悬浮时的前景色（白）
    on_danger: Hsla,
}

/// 渲染自绘标题栏。高度固定为 [`TITLE_BAR_HEIGHT`]。
pub fn render_title_bar<H: TitleBarHost>(
    host: &H,
    window: &Window,
    cx: &mut Context<H>,
) -> impl IntoElement {
    let theme = cx.design();
    let colors = BarColors {
        foreground: theme.colors.text,
        hover: theme.colors.hover,
        bar_bg: theme.colors.panel,
        hairline: theme.colors.hairline,
        accent: theme.accent,
        accent_foreground: theme.on_accent,
        on_danger: rgb(0xffffff).into(),
    };
    let bar_bg = colors.bar_bg;
    let bar_border = colors.hairline;

    let side_collapsed = host.side_collapsed();
    let right_collapsed = host.right_collapsed();
    let maximized = window.is_maximized();
    let show_theme = host.show_theme_toggle();
    let theme_mode = host.theme_mode();
    let has_update = host.update_available();
    let bg_progress = host.update_background_progress();
    let update_hint = host.update_hint();

    let on_toggle_side = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_side(cx));
    let on_toggle_right = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_right(cx));
    let on_toggle_theme = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_theme(cx));
    let on_update = cx.listener(|this, _: &ClickEvent, _window, cx| this.request_update(cx));
    let on_github = cx.listener(|_this, _: &ClickEvent, _window, cx| {
        cx.open_url("https://github.com/Himmelt/SerialTools");
    });
    let on_about = cx.listener(|this, _: &ClickEvent, _window, cx| this.open_about(cx));
    let on_shortcuts = cx.listener(|this, _: &ClickEvent, _window, cx| this.toggle_shortcuts(cx));
    let on_minimize = cx.listener(|_this, _: &ClickEvent, window, _cx| window.minimize_window());
    let on_maximize = cx.listener(|_this, _: &ClickEvent, window, _cx| window.zoom_window());
    let on_close = cx.listener(|this, _: &ClickEvent, window, cx| this.request_close(window, cx));

    div()
        .id("title-bar")
        .flex()
        .flex_row()
        .items_center()
        .gap(BAR_GAP)
        .h(TITLE_BAR_HEIGHT)
        .flex_shrink_0()
        .pl(BAR_PADDING_LEFT)
        .bg(bar_bg)
        .border_b_1()
        .border_color(bar_border)
        // 左侧：应用名。整块是拖拽区。
        .child(
            div()
                .id("title-bar-start")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .h_full()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(logo(colors))
                .child(
                    div()
                        .text_size(px(14.))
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
            icons::panel_left(18.),
            false,
            None,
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
            false,
            "快捷键说明",
            colors,
            icons::keyboard(18.),
            false,
            None,
            on_shortcuts,
        ))
        .when(show_theme, |this| {
            this.child(tool_button(
                "title-bar-toggle-theme",
                false,
                theme_tooltip(theme_mode),
                colors,
                theme_icon(theme_mode),
                false,
                None,
                on_toggle_theme,
            ))
        })
        // 更新 / GitHub / 关于：放在主题按钮右侧（快捷键 → 主题 → 更新 → GitHub → 关于 → 右栏）
        .child(tool_button(
            "title-bar-update",
            false,
            update_hint,
            colors,
            icons::cloud_download(18.),
            has_update && bg_progress.is_none(),
            bg_progress,
            on_update,
        ))
        .child(tool_button(
            "title-bar-github",
            false,
            "GitHub 仓库",
            colors,
            icons::github(18.),
            false,
            None,
            on_github,
        ))
        .child(tool_button(
            "title-bar-about",
            false,
            "关于",
            colors,
            icons::info(18.),
            false,
            None,
            on_about,
        ))
        .child(tool_button(
            "title-bar-toggle-right",
            !right_collapsed,
            "折叠 / 展开右栏",
            colors,
            icons::panel_right(18.),
            false,
            None,
            on_toggle_right,
        ))
        // 分隔线（Tauri2 `.tb-sep`）
        .child(
            div()
                .id("title-bar-separator")
                .w(px(1.))
                .h(SEPARATOR_HEIGHT)
                .flex_shrink_0()
                .bg(colors.hairline),
        )
        // 窗口控制按钮：三个紧挨在一起（Tauri2 `.win-controls`）
        .child(
            div()
                .id("title-bar-window-controls")
                .flex()
                .flex_row()
                .items_center()
                .h_full()
                .flex_shrink_0()
                .child(window_control(
                    "title-bar-minimize",
                    WindowControlArea::Min,
                    false,
                    colors,
                    control_icon(icons::minimize(18.), "title-bar-minimize", false, colors),
                    on_minimize,
                ))
                .child(window_control(
                    "title-bar-maximize",
                    WindowControlArea::Max,
                    false,
                    colors,
                    if maximized {
                        restore_icon(18., colors, "title-bar-maximize")
                    } else {
                        control_icon(icons::maximize(18.), "title-bar-maximize", false, colors)
                    },
                    on_maximize,
                ))
                .child(window_control(
                    "title-bar-close",
                    WindowControlArea::Close,
                    true,
                    colors,
                    control_icon(icons::close(18.), "title-bar-close", true, colors),
                    on_close,
                )),
        )
}

/// 应用标记：强调色圆角方块 + S 形描边 + 右上角青色圆点
/// （与 Tauri2 的 `LogoMark` 同一路径，`.logo` 30px / `.logo-mark` 22px）。
fn logo(colors: BarColors) -> AnyElement {
    /// Tauri2 `LogoMark` 里圆点的直径（SVG 视口 312 单位 → 22px 标记）。
    const DOT_DIAMETER: f32 = 3.44;
    /// 圆点左边界（圆心在标记内的 (18.74, 2.57)，减去半径）。
    const DOT_LEFT: f32 = 17.02;
    /// 圆点上边界。
    const DOT_TOP: f32 = 0.85;
    div()
        .w(px(30.))
        .h(px(30.))
        .flex_none()
        .rounded(px(8.))
        .bg(colors.accent)
        // Tauri2 `.logo { box-shadow: 0 2px 6px rgba(91, 75, 224, 0.28) }`，
        // 颜色跟随强调色（默认主题下与 Tauri2 的写死值相同）。
        .shadow(vec![BoxShadow::new(
            px(0.),
            px(2.),
            colors.accent.alpha(0.28),
        )
        .blur_radius(px(6.))])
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
                        .left(px(DOT_LEFT))
                        .top(px(DOT_TOP))
                        .w(px(DOT_DIAMETER))
                        .h(px(DOT_DIAMETER))
                        .rounded(px(DOT_DIAMETER / 2.))
                        .bg(crate::theme::parse_hex_or("#2dd4bf", colors.accent)),
                ),
        )
        .into_any_element()
}

/// 还原窗口图标：后框描边 + 前框实心（面板色）+ 前框描边，三层叠放。
///
/// Tauri2 的 `RestoreIcon` 靠 `fill="var(--panel)"` 遮住两个方框的交叉线，
/// 而 GPUI 的 `svg()` 只渲染单色 alpha 遮罩，一个 SVG 里做不了双色遮挡，
/// 所以拆成三层：后框用前景色描边 → 前框用面板色实心（挡住交叉线）→ 前框描边。
fn restore_icon(size: f32, colors: BarColors, group: &'static str) -> AnyElement {
    div()
        .relative()
        .w(px(size))
        .h(px(size))
        .child(button_icon(
            icons::restore_back(size)
                .absolute()
                .left(px(0.))
                .top(px(0.)),
            group,
            colors.foreground,
            colors.foreground,
        ))
        .child(
            icons::restore_front_fill(size)
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .text_color(colors.bar_bg)
                .into_any_element(),
        )
        .child(button_icon(
            icons::restore_front_edge(size)
                .absolute()
                .left(px(0.))
                .top(px(0.)),
            group,
            colors.foreground,
            colors.foreground,
        ))
        .into_any_element()
}

/// 主题按钮图标（与 Tauri2 的 `SunIcon` / `MoonIcon` / `AutoIcon` 同源）。
fn theme_icon(mode: ThemeMode) -> Svg {
    match mode {
        ThemeMode::Light => icons::sun(18.),
        ThemeMode::Dark => icons::moon(18.),
        ThemeMode::Auto => icons::auto_theme(18.),
    }
}

/// 主题按钮悬浮提示：只显示当前模式。
fn theme_tooltip(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Light => "主题·亮色",
        ThemeMode::Dark => "主题·暗色",
        ThemeMode::Auto => "主题·自动",
    }
}

/// 标题栏按钮图标：基础色 + 跟随按钮悬停态改色。
///
/// GPUI 的 `svg()` **不继承**父级的 `text_color`（只在自身 `text_color` 有值时绘制），
/// 所以图标要跟着按钮变hover色，只能用 `group_hover`：按钮作为分组锚点，
/// 图标订阅同一分组。分组名用按钮自己的 `id`（一屏内唯一——同名分组会互相覆盖）。
fn button_icon(svg: Svg, group: &'static str, base: Hsla, hover: Hsla) -> AnyElement {
    svg.text_color(base)
        .group_hover(group, |style| style.text_color(hover))
        .into_any_element()
}

/// 标题栏工具按钮：普通可点击元素，不上报 control area。
///
/// 配色对齐 Tauri2 `.tb-btn` / `.tb-btn.on`：
/// 默认与悬浮都使用正文色（不再由灰变黑），选中（展开）时用强调色。
fn tool_button<F>(
    id: &'static str,
    on: bool,
    hint: impl Into<SharedString>,

    colors: BarColors,
    icon: Svg,
    dot: bool,
    ring: Option<f32>,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let base = if on { colors.accent } else { colors.foreground };
    let hover_text = if on { colors.accent } else { colors.foreground };
    div()
        .id(id)
        .group(id)
        .w(TOOL_BUTTON_WIDTH)
        .h(TOOL_BUTTON_WIDTH)
        .rounded(px(17.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .text_color(base)
        .hover(|style| style.bg(colors.hover).text_color(hover_text))
        .active(|style| style.bg(colors.hover).text_color(hover_text))
        .on_click(on_click)
        .child(if dot {
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .child(button_icon(icon, id, base, hover_text))
                .child(
                    div()
                        .absolute()
                        .top(px(-1.))
                        .right(px(-1.))
                        .w(px(7.))
                        .h(px(7.))
                        .rounded(px(3.5))
                        .bg(rgb(0xef4444))
                        .border_1()
                        .border_color(colors.bar_bg),
                )
                .into_any_element()
        } else {
            button_icon(icon, id, base, hover_text)
        })
        // 后台下载进度圈：用强调色圆环的透明度表示进度（GPUI 不支持 conic-gradient）
        .when_some(ring, |this, p| {
            this.child(
                div()
                    .absolute()
                    .inset(px(3.))
                    .rounded_full()
                    .border_2()
                    .border_color(colors.accent.opacity(0.25 + 0.75 * p.clamp(0.0, 1.0))),
            )
        })
        .hint(hint)
}

/// 窗口控制按钮的图标：默认与悬浮都使用正文色（关闭按钮悬浮时转白）。
fn control_icon(svg: Svg, group: &'static str, danger: bool, colors: BarColors) -> AnyElement {
    button_icon(
        svg,
        group,
        colors.foreground,
        if danger {
            colors.on_danger
        } else {
            colors.foreground
        },
    )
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
        .group(id)
        .w(CONTROL_WIDTH)
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .text_color(colors.foreground)
        .hover(|style| {
            if danger {
                style.bg(close_hover_bg()).text_color(colors.on_danger)
            } else {
                style.bg(colors.hover).text_color(colors.foreground)
            }
        })
        .active(|style| {
            if danger {
                style.bg(close_hover_bg()).text_color(colors.on_danger)
            } else {
                style.bg(colors.hover).text_color(colors.foreground)
            }
        })
        .window_control_area(area)
        // Windows 上系统已经处理点击，再挂回调会重复触发
        .when(cfg!(not(target_os = "windows")), |this| {
            this.on_click(on_click)
        })
        .child(icon)
}
