//! 窗口外壳：无边框窗口选项、启动时的尺寸收敛、关闭拦截，以及把标题栏与
//! 三栏骨架组装起来的集成入口 [`AppShell`]。
//!
//! 行为参照 `Tauri2/src-tauri/src/window.rs`：
//! - `decorations: false` → 这里用自绘标题栏（`appears_transparent`），系统标题栏隐藏；
//! - `minWidth/minHeight` → [`MIN_WIDTH`] / [`MIN_HEIGHT`]；
//! - `fit_and_center`：窗口比屏幕大时先收缩再居中；
//! - `CloseRequested` 拦截：还有接口在连接 / 监听时阻止关闭，改为发出确认信号。

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, TITLE_BAR_HEIGHT, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::Registry;
use serialtools_core::types::Settings;

use crate::layout::{LayoutHost, LayoutState, ResizeDrag, ResizeKind, render_layout};
use crate::title_bar::{TitleBarHost, render_title_bar};
use crate::views::LogPanel;

// ── 窗口尺寸 ────────────────────────────────────────────────────────────

/// 窗口标题（任务栏 / Alt+Tab 显示）。
pub const WINDOW_TITLE: &str = "SerialTools 串口调试助手";
/// 应用标识（桌面环境用它归组窗口）。
pub const APP_ID: &str = "org.soraworld.serialtools";

/// 最小尺寸，与 Tauri2 的 `minWidth` / `minHeight` 一致。
pub const MIN_WIDTH: f32 = 900.0;
pub const MIN_HEIGHT: f32 = 600.0;
/// 启动尺寸，与 Tauri2 的 `width` / `height` 一致。
pub const DEFAULT_WIDTH: f32 = 1200.0;
pub const DEFAULT_HEIGHT: f32 = 780.0;

/// 收缩窗口时给任务栏和屏幕边缘留的余量（逻辑像素）。
const SCREEN_MARGIN_X: f32 = 80.0;
const SCREEN_MARGIN_Y: f32 = 120.0;

/// 默认窗口边界（原点为 0，由平台决定实际位置）。
pub fn default_bounds() -> Bounds<Pixels> {
    Bounds::new(
        point(px(0.), px(0.)),
        size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)),
    )
}

/// 主窗口的窗口选项：无边框（自绘标题栏）+ 最小尺寸约束。
///
/// 需要按屏幕尺寸收敛时用 [`app_window_options_for`]。
pub fn app_window_options() -> WindowOptions {
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some(WINDOW_TITLE.into());

    WindowOptions {
        titlebar: Some(titlebar),
        window_bounds: Some(WindowBounds::Windowed(default_bounds())),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        kind: WindowKind::Normal,
        is_resizable: true,
        is_minimizable: true,
        is_movable: true,
        focus: true,
        show: true,
        app_id: Some(APP_ID.to_string()),
        // 标题栏自己绘制并由系统处理拖拽（Windows 上是 HTCAPTION）
        ..TitleBar::window_options()
    }
}

/// 主窗口的窗口选项，边界已按当前屏幕做过 fit + 居中。
pub fn app_window_options_for(cx: &App) -> WindowOptions {
    let mut options = app_window_options();
    options.window_bounds = Some(WindowBounds::Windowed(fit_and_center_bounds(cx)));
    options
}

/// 启动时的目标边界：窗口比屏幕大时先收缩，再居中。
pub fn fit_and_center_bounds(cx: &App) -> Bounds<Pixels> {
    let display = cx.active_display().or_else(|| cx.primary_display());
    match display {
        Some(display) => fit_bounds(default_bounds(), display.bounds()),
        None => default_bounds(),
    }
}

/// 把期望边界收敛到屏幕内并居中。
///
/// 屏幕尺寸与窗口尺寸都是逻辑像素；收缩后的尺寸不低于最小尺寸。
pub fn fit_bounds(desired: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let screen_w = f32::from(screen.size.width);
    let screen_h = f32::from(screen.size.height);

    let max_w = (screen_w - SCREEN_MARGIN_X).max(MIN_WIDTH);
    let max_h = (screen_h - SCREEN_MARGIN_Y).max(MIN_HEIGHT);

    let width = f32::from(desired.size.width).clamp(MIN_WIDTH, max_w);
    let height = f32::from(desired.size.height).clamp(MIN_HEIGHT, max_h);

    let origin = point(
        screen.origin.x + px((screen_w - width) / 2.0),
        screen.origin.y + px((screen_h - height) / 2.0),
    );

    Bounds::new(origin, size(px(width), px(height)))
}

/// 窗口已打开后的兜底：仍然超出屏幕时收缩到屏幕内。
///
/// GPUI 的平台窗口没有「设置位置」的接口，所以这里只能收缩、不能重新居中；
/// 居中请用 [`app_window_options_for`] 在开窗前算好边界。
pub fn fit_and_center(window: &mut Window, cx: &App) {
    if window.is_maximized() {
        return;
    }
    let Some(display) = window.display(cx).or_else(|| cx.primary_display()) else {
        return;
    };
    let bounds = window.window_bounds().get_bounds();
    let fitted = fit_bounds(bounds, display.bounds());
    if fitted.size != bounds.size {
        window.resize(fitted.size);
    }
}

/// 退出整个应用（Tauri2 的 `force_exit`）。
pub fn quit_app(cx: &mut App) {
    cx.quit();
}

// ── 关闭拦截 ────────────────────────────────────────────────────────────

/// 注册关闭拦截：标题栏 ✕、Alt+F4、任务栏关闭都会走到这里。
///
/// - `open_count` 返回仍在连接 / 监听的会话数；`> 0` 时阻止关闭并调用 `on_intercept`
///   （对应 Tauri2 的 `close-confirm` 事件），由外壳弹确认框；
/// - 确认后外壳调用 [`AppShell::confirm_close`] 才会真正关闭；
/// - 没有连接时调用 `on_allow`（外壳可在这里落盘）并放行。
pub fn install_close_guard<V: 'static>(
    window: &Window,
    cx: &App,
    entity: &Entity<V>,
    open_count: impl Fn(&V, &App) -> usize + 'static,
    on_intercept: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + 'static,
    on_allow: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) {
    let entity = entity.downgrade();
    window.on_window_should_close(cx, move |window, cx| {
        let Some(entity) = entity.upgrade() else {
            return true;
        };
        entity.update(cx, |view, cx| {
            let open = open_count(view, cx);
            if open > 0 {
                on_intercept(view, open, window, cx);
                false
            } else {
                on_allow(view, window, cx);
                true
            }
        })
    });
}

/// 读取仍在连接 / 监听的会话数。
///
/// 关闭拦截跑在平台消息回调里，这里多一层防御：core 抛异常时按「没有连接」处理，
/// 避免一次关闭请求把整个外壳带崩。
fn safe_open_count(registry: &Registry) -> usize {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| registry.open_count())) {
        Ok(count) => count,
        Err(_) => {
            eprintln!("[serialtools] Registry::open_count() 抛出异常，关闭拦截按 0 处理");
            0
        }
    }
}

/// 关闭被拦截时发出的确认信号（对应 Tauri2 的 `close-confirm` 事件）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseConfirmRequested {
    /// 仍在连接 / 监听中的会话数
    pub open_count: usize,
}

// ── 集成入口 ────────────────────────────────────────────────────────────

/// 应用外壳：自绘标题栏 + 三栏骨架。
///
/// `main.rs` 只需要：
/// ```ignore
/// gpui_kit::open_window(window::app_window_options_for(cx), cx, |_, cx| {
///     cx.new(|_| AppShell::new(registry.clone(), settings))
/// })
/// .detach();
/// ```
pub struct AppShell {
    registry: Rc<Registry>,
    /// 完整配置：布局改动后回写到这里，再交给 [`AppShell::on_settings_changed`] 落盘
    settings: Settings,
    layout: LayoutState,
    drag: Option<ResizeDrag>,
    session_label: Option<SharedString>,
    /// 被拦截的关闭请求：待确认的连接数
    close_confirm: Option<usize>,
    close_guard_installed: bool,
    settings_sink: Option<Rc<dyn Fn(&Settings)>>,
    before_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    /// 中间栏上部的日志面板；未注入时回退到占位。
    log_panel: Option<Entity<LogPanel>>,
}

impl AppShell {
    /// `settings` 里的分栏字段决定初始布局。
    pub fn new(registry: Rc<Registry>, settings: Settings) -> Self {
        let layout = LayoutState::from_settings(&settings);
        Self {
            registry,
            settings,
            layout,
            drag: None,
            session_label: None,
            close_confirm: None,
            close_guard_installed: false,
            settings_sink: None,
            before_close: None,
            log_panel: None,
        }
    }

    /// 注入日志面板，替换中间栏上部的占位。
    pub fn set_log_panel(&mut self, panel: Entity<LogPanel>) {
        self.log_panel = Some(panel);
    }

    /// 取出日志面板（数据面接线用）。
    pub fn log_panel(&self) -> Option<&Entity<LogPanel>> {
        self.log_panel.as_ref()
    }

    /// 布局或折叠状态变化后调用：外壳据此落盘。
    pub fn on_settings_changed(mut self, f: impl Fn(&Settings) + 'static) -> Self {
        self.settings_sink = Some(Rc::new(f));
        self
    }

    /// 窗口真正关闭前调用（刷新各会话状态、停止录制等）。
    pub fn on_before_close(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.before_close = Some(Rc::new(f));
        self
    }

    /// 当前配置（含布局改动）。
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// 整体替换配置并按新配置重排布局。
    pub fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        self.layout = LayoutState::from_settings(&settings);
        self.settings = settings;
        cx.notify();
    }

    /// 当前布局尺寸状态。
    pub fn layout(&self) -> &LayoutState {
        &self.layout
    }

    /// 标题栏左侧显示的会话标签。
    pub fn session_label(&self) -> Option<SharedString> {
        self.session_label.clone()
    }

    /// 更新标题栏上的当前会话标签。
    pub fn set_session_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        self.session_label = label;
        cx.notify();
    }

    /// 正在等待确认的关闭请求：返回仍在连接 / 监听中的会话数。
    pub fn close_confirm(&self) -> Option<usize> {
        self.close_confirm
    }

    /// 主动请求关闭（与标题栏 ✕ / Alt+F4 走同一套判定）。
    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = safe_open_count(&self.registry);
        if open > 0 {
            self.on_close_intercepted(open, cx);
        } else {
            self.confirm_close(window, cx);
        }
    }

    /// 用户确认后真正关闭窗口。
    pub fn confirm_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_confirm = None;
        self.flush_before_close(window, cx);
        window.remove_window();
        cx.notify();
    }

    /// 用户取消关闭。
    pub fn cancel_close(&mut self, cx: &mut Context<Self>) {
        self.close_confirm = None;
        cx.notify();
    }

    /// 把布局写回配置并通知落盘。
    fn commit_layout(&mut self, cx: &mut Context<Self>) {
        self.layout.write_into(&mut self.settings);
        if let Some(sink) = self.settings_sink.clone() {
            sink(&self.settings);
        }
        cx.notify();
    }

    fn flush_before_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(hook) = self.before_close.clone() {
            hook(window, cx);
        }
    }

    fn on_close_intercepted(&mut self, open_count: usize, cx: &mut Context<Self>) {
        self.close_confirm = Some(open_count);
        cx.emit(CloseConfirmRequested { open_count });
        cx.notify();
    }

    /// 首帧渲染时注册一次关闭拦截。
    fn ensure_close_guard(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.close_guard_installed {
            return;
        }
        self.close_guard_installed = true;

        let registry = self.registry.clone();
        install_close_guard(
            window,
            &**cx,
            &cx.entity(),
            move |_view, _cx| safe_open_count(&registry),
            |view, open, _window, cx| view.on_close_intercepted(open, cx),
            |view, window, cx| view.flush_before_close(window, cx),
        );
    }
}

impl EventEmitter<CloseConfirmRequested> for AppShell {}

impl LayoutHost for AppShell {
    fn layout(&self) -> &LayoutState {
        &self.layout
    }

    fn resizing_kind(&self) -> Option<ResizeKind> {
        self.drag.as_ref().map(|drag| drag.kind)
    }

    fn begin_resize(
        &mut self,
        kind: ResizeKind,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let gap = self.layout.pane_gap;
        // 可分配总宽：扣掉左右外边距与三条分界线
        let avail_width = f32::from(viewport.width) - gap * 5.0;
        // 可分配总高：扣掉标题栏与上下外边距
        let avail_height =
            f32::from(viewport.height) - f32::from(TITLE_BAR_HEIGHT) - gap * 3.0;

        self.drag = Some(ResizeDrag::new(
            kind,
            origin,
            &self.layout,
            avail_width,
            avail_height,
        ));
        cx.notify();
    }

    fn update_resize(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(drag) = self.drag.as_ref() {
            // 拖动过程中只改本地状态，松手才写配置
            self.layout = drag.apply(position);
            cx.notify();
        }
    }

    fn end_resize(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.commit_layout(cx);
        }
    }

    fn toggle_side(&mut self, cx: &mut Context<Self>) {
        self.layout.toggle_side();
        self.commit_layout(cx);
    }

    fn toggle_right(&mut self, cx: &mut Context<Self>) {
        self.layout.toggle_right();
        self.commit_layout(cx);
    }

    fn log_slot(&self, _cx: &mut Context<Self>) -> AnyElement {
        match &self.log_panel {
            Some(panel) => panel.clone().into_any_element(),
            None => crate::layout::placeholder("日志区", _cx),
        }
    }
}

impl TitleBarHost for AppShell {
    fn session_label(&self) -> Option<SharedString> {
        self.session_label.clone()
    }

    fn side_collapsed(&self) -> bool {
        self.layout.side_collapsed
    }

    fn right_collapsed(&self) -> bool {
        self.layout.right_collapsed
    }

    fn toggle_side(&mut self, cx: &mut Context<Self>) {
        LayoutHost::toggle_side(self, cx);
    }

    fn toggle_right(&mut self, cx: &mut Context<Self>) {
        LayoutHost::toggle_right(self, cx);
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        AppShell::request_close(self, window, cx);
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_close_guard(window, cx);

        let resizing = self.resizing_kind();
        let cursor = resizing.map(ResizeKind::cursor).unwrap_or_default();
        let on_move = cx.listener(
            |this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.update_resize(ev.position, window, cx);
                } else {
                    // 指针在窗口外松开时收不到 mouse up：按键状态一变就收尾
                    this.end_resize(window, cx);
                }
            },
        );
        let on_up = cx.listener(|this, _: &MouseUpEvent, window, cx| this.end_resize(window, cx));
        let on_up_out =
            cx.listener(|this, _: &MouseUpEvent, window, cx| this.end_resize(window, cx));

        let background = cx.theme().background;

        div()
            .id("app-shell")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .child(render_title_bar(self, window, cx))
            .child(render_layout(self, cx))
            // 拖动期间铺一层全窗口捕获层，接管指针移动与松开
            .when(resizing.is_some(), |this| {
                this.child(
                    div()
                        .id("resize-overlay")
                        .absolute()
                        .inset_0()
                        .cursor(cursor)
                        .on_mouse_move(on_move)
                        .on_mouse_up(MouseButton::Left, on_up)
                        .on_mouse_up_out(MouseButton::Left, on_up_out),
                )
            })
    }
}
