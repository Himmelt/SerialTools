//! 窗口外壳：无边框窗口选项、启动时的尺寸收敛、关闭拦截，以及把标题栏、
//! 三栏骨架、各面板与模型组装起来的集成入口 [`AppShell`]。
//!
//! 行为参照 `Tauri2/src-tauri/src/window.rs` 与 `App.tsx`：
//! - `decorations: false` → 自绘标题栏，窗口按钮交给系统 hit-test；
//! - 还有接口在连接 / 监听时拦截关闭，改为弹确认框；
//! - 关闭前先把各会话的最新状态落盘。

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::InputEvent;
use gpui_kit::component::{ActiveTheme as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{FrameInclude, NetMode, Tab, ThemeMode};
use serialtools_core::update::UpdateSource;

use crate::components::{switch_row_cfg, HintExt as _, StButton, SwitchRow};
use crate::layout::{render_layout, ContentPage, LayoutHost, LayoutState, ResizeDrag, ResizeKind};
use crate::model::{
    AppModel, ConfirmRequest, DragSource, ExportDialogState, ExportFlag, Page, SettingsTab,
    UpdatePhase,
};
use crate::theme::DesignTheme as _;
use crate::title_bar::{render_title_bar, TitleBarHost, TITLE_BAR_HEIGHT};
use crate::views::inputs::{
    baud_options, local_ip_options, port_options, Inputs, SelectEvent, StSelectState,
};
use crate::views::settings_controls::SettingsControls;
use crate::views::util;
use crate::views::{
    history_page, left_column, modal, right_panel, send_bar, settings_page, sidebar, widgets,
};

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

// ── 关闭拦截 ────────────────────────────────────────────────────────────

/// 注册关闭拦截：标题栏 ✕、Alt+F4、任务栏关闭都会走到这里。
///
/// - `open_count` 返回仍在连接 / 监听的会话数；`> 0` 时阻止关闭并调用 `on_intercept`，
///   由外壳弹确认框；
/// - 确认后外壳调用 [`AppShell::confirm_close`] 才会真正关闭；
/// - 没有连接时调用 `on_allow`（外壳在这里落盘）并放行。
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

// ── 集成入口 ────────────────────────────────────────────────────────────

/// 输入同步的失效键：这些字段变化时才把模型值写回控件。
type SyncKey = (String, Tab, NetMode, bool, Option<String>);

/// 一次同步所需的全部字段快照。
///
/// 先把模型里的值全部取出来，再改控件：`set_*` 需要 `&mut App`，
/// 与 `model.read(cx)` 的不可变借用不能同时存在。
struct FieldSnapshot {
    id: String,
    tab: Tab,
    mode: NetMode,
    custom_enabled: bool,
    renaming: Option<String>,
    draft: String,
    net_host: String,
    local_host: String,
    net_port: String,
    local_port: String,
    idle_ms: String,
    interval_ms: String,
    loop_ms: String,
    reconnect_ms: String,
    custom_start: String,
    custom_end: String,
    accent: String,
    serial_port: String,
    baud: String,
    data_bits: String,
    parity: String,
    stop_bits: String,
    flow: String,
    encoding: String,
    send_encoding: String,
    eol: String,
    newline: String,
    ports: Vec<serialtools_core::PortItem>,
    local_ips: Vec<String>,
}

/// 侧栏 / 右栏收起展开动画时长（与 Tauri2 的 CSS `0.22s ease` 一致）。
const PANE_ANIM_DURATION: Duration = Duration::from_millis(220);

/// 一次宽度过渡：只影响渲染，不写回配置。
#[derive(Clone, Copy)]
struct PaneAnim {
    started: Instant,
    from: f32,
    to: f32,
}

impl PaneAnim {
    fn new(from: f32, to: f32) -> Self {
        Self {
            started: Instant::now(),
            from,
            to,
        }
    }

    /// 当前帧的宽度；动画结束后返回 `None`。
    fn value(&self, now: Instant) -> Option<f32> {
        let total = PANE_ANIM_DURATION.as_secs_f32();
        let t = ((now - self.started).as_secs_f32() / total).clamp(0.0, 1.0);
        if t >= 1.0 {
            return None;
        }
        Some(self.from + (self.to - self.from) * ease_in_out(t))
    }
}

/// 与 CSS `ease` 近似的三次缓入缓出。
fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// 应用外壳。
pub struct AppShell {
    model: Entity<AppModel>,
    inputs: Rc<Inputs>,
    layout: LayoutState,
    drag: Option<ResizeDrag>,
    /// 侧栏 / 右栏收起展开动画
    side_anim: Option<PaneAnim>,
    right_anim: Option<PaneAnim>,
    close_guard_installed: bool,
    subscriptions_installed: bool,
    /// 上一次把模型值写回控件时的状态签名
    sync_key: Option<SyncKey>,
    /// 上一次重建端口下拉时的候选签名
    ports_sig: Option<Vec<(String, String)>>,
    /// 上一次重建「本地 IP」下拉时的候选签名
    local_ips_sig: Option<Vec<String>>,
    /// 缓存的页面 / 标题栏信息：`LayoutHost` / `TitleBarHost` 的只读方法不带上下文，
    /// 每帧渲染前刷新这几个字段
    page: Page,
    /// 当前主题模式（亮色 / 暗色 / 自动）
    mode: ThemeMode,
    /// 是否有可用更新（标题栏更新按钮红点）
    update_available: bool,
    /// 更新源地址刚复制完成（复制图标临时变为绿色对号）
    update_copied: bool,
    /// 设置页的取色器 / 滑块状态（首次打开设置页时创建）
    controls: SettingsControls,
    /// 快捷键说明弹窗是否打开
    shortcuts_open: bool,
}

impl AppShell {
    pub fn new(model: Entity<AppModel>, inputs: Rc<Inputs>, cx: &App) -> Self {
        let layout = LayoutState::from_settings(model.read(cx).settings());
        Self {
            model,
            inputs,
            layout,
            drag: None,
            side_anim: None,
            right_anim: None,
            close_guard_installed: false,
            subscriptions_installed: false,
            sync_key: None,
            ports_sig: None,
            local_ips_sig: None,
            page: Page::Session,
            mode: ThemeMode::Light,
            update_available: false,
            update_copied: false,
            controls: SettingsControls::new(),
            shortcuts_open: false,
        }
    }

    /// 刷新给无上下文 trait 方法使用的缓存字段。
    fn refresh_cache(&mut self, cx: &App) {
        let app = self.model.read(cx);
        self.page = app.page();
        self.mode = app.settings().theme;
        self.update_available = app.has_update_available();
    }

    /// 用户确认后真正关闭窗口。
    pub fn confirm_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.save_config_now());
        self.model.update(cx, |m, cx| m.cancel_confirm(cx));
        window.remove_window();
        cx.quit();
    }

    /// 主动请求关闭（与标题栏 ✕ / Alt+F4 走同一套判定）。
    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.model.read(cx).open_count();
        if open > 0 {
            self.model.update(cx, |m, cx| {
                m.set_confirm(ConfirmRequest::ExitApp { open_count: open }, cx)
            });
        } else {
            self.confirm_close(window, cx);
        }
    }

    /// 设置页的取色器 / 滑块只在真正打开设置页时创建（`ColorPickerState` 需要 `Window`），
    /// 之后每帧把设置值同步回控件，保证预设、十六进制输入等外部改动能反映出来。
    fn ensure_settings_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Config {
            return;
        }
        let model = self.model.clone();
        self.controls.ensure(&model, window, cx);
        let settings = model.read(cx).settings().clone();
        self.controls.sync(&settings, window, cx);
    }

    /// 推进侧栏 / 右栏的收起展开动画，并在动画结束前请求下一帧。
    fn step_pane_anims(&mut self, window: &mut Window) {
        let now = Instant::now();
        let mut ticking = false;
        if let Some(anim) = self.side_anim {
            match anim.value(now) {
                Some(width) => {
                    self.layout.side_visual = Some(width);
                    ticking = true;
                }
                None => {
                    self.layout.side_visual = None;
                    self.side_anim = None;
                }
            }
        }
        if let Some(anim) = self.right_anim {
            match anim.value(now) {
                Some(width) => {
                    self.layout.right_visual = Some(width);
                    ticking = true;
                }
                None => {
                    self.layout.right_visual = None;
                    self.right_anim = None;
                }
            }
        }
        if ticking {
            window.request_animation_frame();
        }
    }

    fn commit_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.layout.clone();
        self.model.update(cx, |m, cx| {
            m.set_layout(
                layout.side_w,
                layout.left_w,
                layout.right_w,
                layout.side_collapsed,
                layout.right_collapsed,
                layout.preset_ratio,
                layout.send_height,
                cx,
            );
        });
    }

    // ── 首帧注册 ────────────────────────────────────────────────────────

    fn ensure_close_guard(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.close_guard_installed {
            return;
        }
        self.close_guard_installed = true;

        let model = self.model.clone();
        install_close_guard(
            window,
            &**cx,
            &cx.entity(),
            move |_view, cx| model.read(cx).open_count(),
            |view, open, _window, cx| {
                let model = view.model.clone();
                model.update(cx, |m, cx| {
                    m.set_confirm(ConfirmRequest::ExitApp { open_count: open }, cx)
                });
            },
            |view, _window, cx| {
                view.model.update(cx, |m, _| m.save_config_now());
                cx.quit();
            },
        );
    }

    fn ctrl_scroll_canvas(&self) -> AnyElement {
        // Window 鼠标监听只能在 paint 阶段注册；视图 render 处于 prepaint，
        // 因此借不可见 canvas 的 paint 回调安装，且每一帧重新注册。
        let model = self.model.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _cx| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !event.modifiers.control {
                        return;
                    }
                    let panel = {
                        let app = model.read(cx);
                        if app.page() != Page::Session {
                            return;
                        }
                        let id = app.active_id();
                        let Some(panel) = app.panel_entities().get(id).cloned() else {
                            return;
                        };
                        panel
                    };
                    panel.update(cx, |panel, cx| {
                        panel.handle_ctrl_scroll(event, window, cx);
                    });
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// 拖动中的会话悬浮卡片：跟随指针的半透明卡片（列表里的原行淡化为占位）。
    fn render_session_drag_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let app = self.model.read(cx);
        let (id, _x, y) = app.dragging_card()?;
        let session = app.session(&id)?;
        let name = AppModel::display_name(session);
        let tab = session.tab;
        let theme = cx.design();
        let left = px(self.layout.pane_gap + 8.0);
        let width = px((self.layout.side_width() - 16.0).max(48.0));
        let top = px(y - 15.0);
        Some(
            div()
                .absolute()
                .left(left)
                .top(top)
                .w(width)
                .h(px(30.))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .rounded(theme.metrics.radius_sm)
                .bg(theme.colors.panel)
                .border_1()
                .border_color(theme.colors.hairline)
                .shadow(theme.pop_shadows())
                .opacity(0.92)
                .child(sidebar::tab_icon(tab, 17., theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.5))
                        .text_color(theme.colors.text)
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(name),
                )
                .into_any_element(),
        )
    }

    /// 拖动中的右栏条目悬浮卡片：跟随指针的半透明卡片（列表里的原行淡化为占位）。
    ///
    /// 与侧栏会话拖动同一套做法：左边缘与宽度取预设卡的位置，垂直方向跟指针。
    fn render_item_drag_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let app = self.model.read(cx);
        let drag = app.item_drag.as_ref().filter(|d| d.moved)?;
        let session = app.active()?;
        let item = match &drag.source {
            DragSource::Preset { id } => {
                session.presets.iter().find(|p| &p.id == id)?.to_send_item()
            }
            DragSource::History { key } => session
                .history
                .iter()
                .find(|h| &h.key == key)?
                .to_send_item(),
        };
        let looping = app.is_looping(&session.id, &item);
        let label = right_panel::item_first_line(&item);
        let theme = cx.design();
        let card = self.inputs.preset_card_bounds.get();
        let left = f32::from(card.origin.x);
        let width = f32::from(card.size.width);
        let top = drag.pointer_y - 15.0;
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(30.))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .rounded(theme.metrics.radius_sm)
                .bg(theme.colors.panel)
                .border_1()
                .border_color(theme.colors.hairline)
                .shadow(theme.pop_shadows())
                .opacity(0.92)
                .child(right_panel::badge(
                    if item.hex { "HEX" } else { "TEXT" },
                    item.hex,
                    cx,
                ))
                .when(looping, |this| {
                    this.child(right_panel::badge("循环中", true, cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(theme.colors.text)
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(label),
                )
                .into_any_element(),
        )
    }

    /// 侧栏会话拖动排序使用窗口级事件：指针离开侧栏后仍能收到移动 / 松手。
    fn session_drag_events_canvas(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.model.read(cx).session_dragging() {
            return None;
        }
        let this = cx.entity();
        let move_entity = this.clone();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _cx| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            move_entity.update(cx, |this, cx| {
                                this.model.update(cx, |m, cx| m.end_session_drag(cx));
                            });
                            return;
                        }
                        let x = event.position.x.as_f32();
                        let y = event.position.y.as_f32();
                        let active = move_entity.update(cx, |this, cx| {
                            this.model.update(cx, |m, cx| m.drag_session_to(x, y, cx))
                        });
                        if active {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                            return;
                        }
                        if !this.read(cx).model.read(cx).session_dragging() {
                            return;
                        }
                        let moved = this.update(cx, |this, cx| {
                            this.model.update(cx, |m, cx| m.end_session_drag(cx))
                        });
                        // 只是普通点击（没有真正拖动）时不能吞掉 mouse-up，
                        // 否则后续 click 不会派发，选项卡和关闭按钮都没有反应。
                        if moved {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// 右栏条目拖动（预设排序 / 历史拖进预设）使用窗口级事件：
    /// 指针离开条目后仍能收到移动 / 松手，落点按预设各行的窗口 bounds 换算。
    fn item_drag_events_canvas(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.model.read(cx).item_dragging() {
            return None;
        }
        let this = cx.entity();
        let move_entity = this.clone();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _cx| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            move_entity.update(cx, |this, cx| {
                                this.model.update(cx, |m, cx| m.end_item_drag(cx));
                            });
                            return;
                        }
                        let y = event.position.y.as_f32();
                        let active = move_entity.update(cx, |this, cx| {
                            let over_card = this
                                .inputs
                                .preset_card_bounds
                                .get()
                                .contains(&event.position);
                            // 落点下标 = 中点在指针上方的行数（行按渲染顺序收集）
                            let rows = this.inputs.preset_row_bounds.borrow();
                            let mut target = rows
                                .iter()
                                .filter(|(_, top, bottom)| (top + bottom) / 2.0 < y)
                                .count();
                            if !rows.is_empty() {
                                target = target.min(rows.len() - 1);
                            }
                            drop(rows);
                            this.model
                                .update(cx, |m, cx| m.drag_item_to(y, over_card, Some(target), cx))
                        });
                        if active {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                            return;
                        }
                        if !this.read(cx).model.read(cx).item_dragging() {
                            return;
                        }
                        let moved = this.update(cx, |this, cx| {
                            this.model.update(cx, |m, cx| m.end_item_drag(cx))
                        });
                        // 只是普通点击（没有真正拖动）时不能吞掉 mouse-up，
                        // 否则后续 click 不会派发，按钮就没有反应。
                        if moved {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// 分隔条拖动使用窗口级事件：指针离开窄分隔条或遮罩后仍能收到移动 / 松手。
    /// 监听随每一帧重建，因此只在存在待判定或生效中的拖动时注册。
    fn resize_events_canvas(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.drag.is_none() {
            return None;
        }
        let this = cx.entity();
        let move_entity = this.clone();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, _cx| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            // 丢失 mouse-up 时，下一次无按键移动也能结束拖动。
                            move_entity.update(cx, |this, cx| this.end_resize(window, cx));
                            return;
                        }
                        let active = move_entity.update(cx, |this, cx| {
                            this.update_resize(event.position, window, cx)
                        });
                        if active {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                            return;
                        }
                        let was_active =
                            this.read(cx).drag.as_ref().is_some_and(|drag| drag.active);
                        this.update(cx, |this, cx| this.end_resize(window, cx));
                        if was_active {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    fn ensure_subscriptions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.subscriptions_installed {
            return;
        }
        self.subscriptions_installed = true;

        // 模型变化 → 外壳重绘
        let model = self.model.clone();
        cx.observe(&model, |_this, _model, cx| cx.notify()).detach();

        // 系统外观变化（亮 / 暗切换）→ 自动模式下重新应用主题
        let model_theme = self.model.clone();
        window
            .observe_window_appearance(move |_window, cx| {
                model_theme.update(cx, |m, cx| m.sync_system_theme(cx));
            })
            .detach();

        // 发送框
        let draft = self.inputs.draft.clone();
        cx.subscribe_in(&draft, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                this.model.update(cx, |m, cx| m.set_draft(text, cx));
            }
        })
        .detach();

        // 侧栏重命名：回车或失焦提交
        let rename = self.inputs.rename.clone();
        cx.subscribe_in(
            &rename,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let Some(id) = this.model.read(cx).renaming.clone() else {
                        return;
                    };
                    let value = state.read(cx).value().to_string();
                    this.model
                        .update(cx, |m, cx| m.rename_session(&id, &value, cx));
                    // 改名结束后输入框已不在树上，GPUI 不会自动交还焦点：
                    // 不清掉的话焦点会一直挂在这个看不见的输入框上。
                    if state.read(cx).focus_handle(cx).is_focused(window) {
                        window.blur(cx);
                    }
                }
            },
        )
        .detach();

        // 文本输入 → 模型
        let net_host = self.inputs.net_host.clone();
        cx.subscribe_in(&net_host, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = state.read(cx).value().to_string();
                this.model
                    .update(cx, |m, cx| m.patch_net(cx, |p| p.host = v));
            }
        })
        .detach();

        let net_port = self.inputs.net_port.clone();
        cx.subscribe_in(&net_port, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = state.read(cx).value().to_string();
                if let Some(port) = left_column::parse_port(&v, false) {
                    this.model
                        .update(cx, |m, cx| m.patch_net(cx, |p| p.port = port));
                }
            }
        })
        .detach();

        let local_port = self.inputs.local_port.clone();
        cx.subscribe_in(
            &local_port,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    if let Some(port) = left_column::parse_port(&v, true) {
                        this.model
                            .update(cx, |m, cx| m.patch_net(cx, |p| p.local_port = port));
                    }
                }
            },
        )
        .detach();

        // 波特率自定义输入（铅笔按钮打开时）
        let baud_custom = self.inputs.baud_custom.clone();
        cx.subscribe_in(
            &baud_custom,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model
                        .update(cx, |m, cx| m.patch_serial(cx, |p| p.baud = v));
                }
            },
        )
        .detach();

        let idle_ms = self.inputs.idle_ms.clone();
        cx.subscribe_in(
            &idle_ms,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                let v = state.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(ms) = left_column::parse_u32(&v, 1, 5000) {
                            this.model.update(cx, |m, cx| {
                                m.patch_recv(cx, |r| r.frame_rules.idle.idle_ms = ms)
                            });
                        }
                    }
                    // NumberInput 失焦时静默 clamp，不发 Change：这里补一次同步；
                    // 空串等仍非法的值则回写模型当前值，避免显示与模型脱节。
                    InputEvent::Blur => match left_column::parse_u32(&v, 1, 5000) {
                        Some(ms) => {
                            this.model.update(cx, |m, cx| {
                                m.patch_recv(cx, |r| r.frame_rules.idle.idle_ms = ms)
                            });
                        }
                        None => {
                            let want = this
                                .model
                                .read(cx)
                                .active()
                                .map(|s| s.recv.frame_rules.idle.idle_ms.to_string())
                                .unwrap_or_default();
                            set_input(state, want, window, cx);
                        }
                    },
                    _ => {}
                }
            },
        )
        .detach();

        let interval_ms = self.inputs.interval_ms.clone();
        cx.subscribe_in(
            &interval_ms,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                let v = state.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(ms) = left_column::parse_u32(&v, 1, 5000) {
                            this.model.update(cx, |m, cx| {
                                m.patch_recv(cx, |r| r.frame_rules.interval.interval_ms = ms)
                            });
                        }
                    }
                    InputEvent::Blur => match left_column::parse_u32(&v, 1, 5000) {
                        Some(ms) => {
                            this.model.update(cx, |m, cx| {
                                m.patch_recv(cx, |r| r.frame_rules.interval.interval_ms = ms)
                            });
                        }
                        None => {
                            let want = this
                                .model
                                .read(cx)
                                .active()
                                .map(|s| s.recv.frame_rules.interval.interval_ms.to_string())
                                .unwrap_or_default();
                            set_input(state, want, window, cx);
                        }
                    },
                    _ => {}
                }
            },
        )
        .detach();

        let loop_ms = self.inputs.loop_ms.clone();
        cx.subscribe_in(
            &loop_ms,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                let v = state.read(cx).value().to_string();
                match ev {
                    // 间隔以秒为单位输入（可带小数），模型里存毫秒
                    InputEvent::Change => {
                        if let Some(ms) = left_column::parse_seconds(&v, 10, 60_000) {
                            this.model.update(cx, |m, cx| {
                                m.patch_send(cx, |s| s.loop_ms = ms);
                                m.sync_timers(cx);
                            });
                        }
                    }
                    InputEvent::Blur => match left_column::parse_seconds(&v, 10, 60_000) {
                        Some(ms) => {
                            this.model.update(cx, |m, cx| {
                                m.patch_send(cx, |s| s.loop_ms = ms);
                                m.sync_timers(cx);
                            });
                        }
                        None => {
                            let want = this
                                .model
                                .read(cx)
                                .active()
                                .map(|s| left_column::fmt_seconds(s.send.loop_ms))
                                .unwrap_or_default();
                            set_input(state, want, window, cx);
                        }
                    },
                    _ => {}
                }
            },
        )
        .detach();

        let reconnect_ms = self.inputs.reconnect_ms.clone();
        cx.subscribe_in(
            &reconnect_ms,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                let v = state.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(ms) = left_column::parse_seconds(&v, 100, 60_000) {
                            this.model.update(cx, |m, cx| {
                                m.patch_send(cx, |s| s.reconnect_ms = ms);
                                m.sync_reconnects(cx);
                            });
                        }
                    }
                    InputEvent::Blur => match left_column::parse_seconds(&v, 100, 60_000) {
                        Some(ms) => {
                            this.model.update(cx, |m, cx| {
                                m.patch_send(cx, |s| s.reconnect_ms = ms);
                                m.sync_reconnects(cx);
                            });
                        }
                        None => {
                            let want = this
                                .model
                                .read(cx)
                                .active()
                                .map(|s| left_column::fmt_seconds(s.send.reconnect_ms))
                                .unwrap_or_default();
                            set_input(state, want, window, cx);
                        }
                    },
                    _ => {}
                }
            },
        )
        .detach();

        // 预设弹窗：这条自己的循环间隔（秒输入，模型存毫秒）
        let preset_loop_ms = self.inputs.preset_loop_ms.clone();
        cx.subscribe_in(
            &preset_loop_ms,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                let v = state.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(ms) = left_column::parse_seconds(&v, 10, 60_000) {
                            this.model
                                .update(cx, |m, cx| m.set_preset_form_loop_ms(ms, cx));
                        }
                    }
                    InputEvent::Blur => match left_column::parse_seconds(&v, 10, 60_000) {
                        Some(ms) => {
                            this.model
                                .update(cx, |m, cx| m.set_preset_form_loop_ms(ms, cx));
                        }
                        None => {
                            let want =
                                left_column::fmt_seconds(this.model.read(cx).preset_form.loop_ms);
                            set_input(state, want, window, cx);
                        }
                    },
                    _ => {}
                }
            },
        )
        .detach();

        let custom_start = self.inputs.custom_start.clone();
        cx.subscribe_in(
            &custom_start,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.custom.start_hex = v)
                    });
                }
            },
        )
        .detach();

        let custom_end = self.inputs.custom_end.clone();
        cx.subscribe_in(
            &custom_end,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.custom.end_hex = v)
                    });
                }
            },
        )
        .detach();

        let accent = self.inputs.accent.clone();
        cx.subscribe_in(&accent, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = state.read(cx).value().trim().to_string();
                if crate::theme::parse_hex(&v).is_some() {
                    this.model
                        .update(cx, |m, cx| m.update_settings(cx, |s| s.accent = v));
                }
            }
        })
        .detach();

        // 下拉选择
        self.bind_select(window, cx, &self.inputs.port.clone(), |this, v, _w, cx| {
            this.model
                .update(cx, |m, cx| m.patch_serial(cx, |p| p.port = v.to_string()));
        });
        self.bind_select(window, cx, &self.inputs.baud.clone(), |this, v, _w, cx| {
            this.model
                .update(cx, |m, cx| m.patch_serial(cx, |p| p.baud = v.to_string()));
        });
        self.bind_select(
            window,
            cx,
            &self.inputs.data_bits.clone(),
            |this, v, _w, cx| {
                this.model.update(cx, |m, cx| {
                    m.patch_serial(cx, |p| p.data_bits = v.to_string())
                });
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.parity.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.patch_serial(cx, |p| p.parity = v.to_string()));
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.stop_bits.clone(),
            |this, v, _w, cx| {
                this.model.update(cx, |m, cx| {
                    m.patch_serial(cx, |p| p.stop_bits = v.to_string())
                });
            },
        );
        self.bind_select(window, cx, &self.inputs.flow.clone(), |this, v, _w, cx| {
            this.model
                .update(cx, |m, cx| m.patch_serial(cx, |p| p.flow = v.to_string()));
        });
        self.bind_select(
            window,
            cx,
            &self.inputs.net_mode.clone(),
            |this, v, _w, cx| {
                let mode = match v {
                    "tcp-server" => NetMode::TcpServer,
                    "udp" => NetMode::Udp,
                    _ => NetMode::TcpClient,
                };
                this.model
                    .update(cx, |m, cx| m.patch_net(cx, |p| p.mode = mode));
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.encoding.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.patch_recv(cx, |r| r.encoding = v.to_string()));
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.send_encoding.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.patch_send(cx, |s| s.encoding = v.to_string()));
            },
        );
        self.bind_select(window, cx, &self.inputs.eol.clone(), |this, v, _w, cx| {
            this.model
                .update(cx, |m, cx| m.patch_send(cx, |s| s.eol = v.to_string()));
        });
        self.bind_select(
            window,
            cx,
            &self.inputs.newline.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.patch_send(cx, |s| s.newline = v.to_string()));
            },
        );
        // 本地 IP：下拉选中的值直接写回模型（空字符串 = 自动）
        self.bind_select(
            window,
            cx,
            &self.inputs.local_host.clone(),
            |this, v, _w, cx| {
                this.model.update(cx, |m, cx| {
                    m.patch_net(cx, |p| p.local_host = v.to_string())
                });
            },
        );
        // 预设弹窗：这条自己的发送设置（随条目保存，不改会话发送卡）
        self.bind_select(
            window,
            cx,
            &self.inputs.preset_encoding.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.set_preset_form_encoding(v, cx));
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.preset_eol.clone(),
            |this, v, _w, cx| {
                this.model.update(cx, |m, cx| m.set_preset_form_eol(v, cx));
            },
        );
        self.bind_select(
            window,
            cx,
            &self.inputs.preset_newline.clone(),
            |this, v, _w, cx| {
                this.model
                    .update(cx, |m, cx| m.set_preset_form_newline(v, cx));
            },
        );
        // 更新中心：切换更新源（写入设置并立即重新检查）。
        self.bind_select(
            window,
            cx,
            &self.inputs.update_source.clone(),
            |this, v, _w, cx| {
                let source = UpdateSource::from_id(v);
                this.update_copied = false;
                this.model.update(cx, |m, cx| m.set_update_source(source, cx));
            },
        );

        // 首帧同步一次控件。
        self.sync_inputs(window, cx);
    }

    fn bind_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        state: &Entity<StSelectState>,
        handler: fn(&mut Self, &str, &mut Window, &mut Context<Self>),
    ) {
        let state = state.clone();
        cx.subscribe_in(
            &state,
            window,
            move |this, _state, ev: &SelectEvent, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = ev {
                    let value = value.to_string();
                    handler(this, &value, window, cx);
                }
            },
        )
        .detach();
    }

    // ── 模型 → 控件 ────────────────────────────────────────────────────

    /// 收起所有还开着的下拉菜单。
    fn close_selects(&mut self, cx: &mut Context<Self>) {
        for state in [
            &self.inputs.port,
            &self.inputs.baud,
            &self.inputs.data_bits,
            &self.inputs.parity,
            &self.inputs.stop_bits,
            &self.inputs.flow,
            &self.inputs.net_mode,
            &self.inputs.encoding,
            &self.inputs.send_encoding,
            &self.inputs.eol,
            &self.inputs.newline,
            &self.inputs.local_host,
            &self.inputs.preset_encoding,
            &self.inputs.preset_eol,
            &self.inputs.preset_newline,
            &self.inputs.update_source,
        ] {
            state.update(cx, |state, cx| state.close(cx));
        }
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let update_source = self.model.read(cx).settings().update_source;
        set_select(&self.inputs.update_source, update_source.id(), cx);
        let fields = {
            let m = self.model.read(cx);
            let s = m.active();
            let ports = m.ports().to_vec();
            s.map(|s| FieldSnapshot {
                id: m.active_id().to_string(),
                tab: s.tab,
                mode: s.params.net.mode,
                custom_enabled: s.recv.frame_rules.custom.enabled,
                renaming: m.renaming.clone(),
                draft: s.draft.clone(),
                net_host: s.params.net.host.clone(),
                local_host: s.params.net.local_host.clone(),
                net_port: s.params.net.port.to_string(),
                local_port: s.params.net.local_port.to_string(),
                idle_ms: s.recv.frame_rules.idle.idle_ms.to_string(),
                interval_ms: s.recv.frame_rules.interval.interval_ms.to_string(),
                loop_ms: left_column::fmt_seconds(s.send.loop_ms),
                reconnect_ms: left_column::fmt_seconds(s.send.reconnect_ms),
                custom_start: s.recv.frame_rules.custom.start_hex.clone(),
                custom_end: s.recv.frame_rules.custom.end_hex.clone(),
                accent: m.settings().accent.clone(),
                serial_port: s.params.serial.port.clone(),
                baud: s.params.serial.baud.clone(),
                data_bits: s.params.serial.data_bits.clone(),
                parity: s.params.serial.parity.clone(),
                stop_bits: s.params.serial.stop_bits.clone(),
                flow: s.params.serial.flow.clone(),
                encoding: s.recv.encoding.clone(),
                send_encoding: s.send.encoding.clone(),
                eol: s.send.eol.clone(),
                newline: s.send.newline.clone(),
                ports,
                local_ips: m.local_ips.clone(),
            })
        };
        let Some(f) = fields else {
            // 没有打开任何接口时，发送框也清空（发送区仍保留空白壳子）
            set_textarea(&self.inputs.draft, "", window, cx);
            return;
        };

        // 发送框内容可能被「填充」改动：与模型不一致时同步（set_value 不触发 Change）
        {
            let current = self.inputs.draft.read(cx).value().to_string();
            if current != f.draft {
                set_textarea(&self.inputs.draft, &f.draft, window, cx);
            }
        }

        // 预设弹窗打开时回填一次输入框：新增 = 清空，编辑 = 这一条的内容。
        // 必须在下面的「没换会话就提前返回」之前处理。
        let prefill = self.model.read(cx).preset_form.prefill.clone();
        if let Some((name, text)) = prefill {
            set_input(&self.inputs.preset_name, &name, window, cx);
            set_textarea(&self.inputs.preset_text, &text, window, cx);
            // 发送设置同样回填（新增 = 默认值，编辑 = 这一条的设置）
            let form = self.model.read(cx).preset_form.clone();
            set_select(&self.inputs.preset_encoding, &form.encoding, cx);
            set_select(&self.inputs.preset_newline, &form.newline, cx);
            set_select(&self.inputs.preset_eol, &form.eol, cx);
            set_input(
                &self.inputs.preset_loop_ms,
                left_column::fmt_seconds(form.loop_ms),
                window,
                cx,
            );
            self.inputs.preset_enc_locked.set(form.use_recv_encoding);
            self.model.update(cx, |m, _| m.preset_form.prefill = None);
        }

        let key: SyncKey = (
            f.id.clone(),
            f.tab,
            f.mode,
            f.custom_enabled,
            f.renaming.clone(),
        );
        let ports_sig: Vec<(String, String)> = f
            .ports
            .iter()
            .map(|p| (p.name.clone(), p.desc.clone()))
            .collect();
        let ports_changed = self.ports_sig.as_ref() != Some(&ports_sig);
        let switched = self.sync_key.as_ref() != Some(&key);
        // 主题色可被色块/取色器/预设直接修改，必须独立于会话切换条件同步
        set_input(&self.inputs.accent, &f.accent, window, cx);
        // 波特率：自定义值要同时出现在下拉候选与自定义输入框里，
        // 波特率本身可以在会话不变的情况下被改，所以放在提前返回之前
        set_input(&self.inputs.baud_custom, &f.baud, window, cx);
        let baud_options = baud_options(&f.baud);
        self.inputs.baud.update(cx, |state, cx| {
            state.set_items(baud_options, cx);
        });
        set_select(&self.inputs.baud, &f.baud, cx);
        // 本地 IP 下拉：候选 = 自动 + 本机地址（网卡变化或切换会话时重建），
        // 当前值可能不在候选里（旧配置），补进候选避免显示成空
        let local_ips_changed = self.local_ips_sig.as_ref() != Some(&f.local_ips);
        if local_ips_changed || switched {
            let options = local_ip_options(&f.local_host, &f.local_ips);
            self.inputs.local_host.update(cx, |state, cx| {
                state.set_items(options, cx);
            });
            self.local_ips_sig = Some(f.local_ips.clone());
        }
        set_select(&self.inputs.local_host, &f.local_host, cx);
        if switched {
            // 换了会话 / 切换了接口类型：收起还开着的下拉菜单
            self.close_selects(cx);
        }
        if !switched && !ports_changed {
            return;
        }

        set_input(&self.inputs.net_host, &f.net_host, window, cx);
        set_input(&self.inputs.net_port, &f.net_port, window, cx);
        set_input(&self.inputs.local_port, &f.local_port, window, cx);
        set_input(&self.inputs.idle_ms, &f.idle_ms, window, cx);
        set_input(&self.inputs.interval_ms, &f.interval_ms, window, cx);
        set_input(&self.inputs.loop_ms, &f.loop_ms, window, cx);
        set_input(&self.inputs.reconnect_ms, &f.reconnect_ms, window, cx);
        set_input(&self.inputs.custom_start, &f.custom_start, window, cx);
        set_input(&self.inputs.custom_end, &f.custom_end, window, cx);

        set_select(&self.inputs.data_bits, &f.data_bits, cx);
        set_select(&self.inputs.parity, &f.parity, cx);
        set_select(&self.inputs.stop_bits, &f.stop_bits, cx);
        set_select(&self.inputs.flow, &f.flow, cx);
        set_select(
            &self.inputs.net_mode,
            match f.mode {
                NetMode::TcpClient => "tcp-client",
                NetMode::TcpServer => "tcp-server",
                NetMode::Udp => "udp",
            },
            cx,
        );
        set_select(&self.inputs.encoding, &f.encoding, cx);
        set_select(&self.inputs.send_encoding, &f.send_encoding, cx);
        set_select(&self.inputs.eol, &f.eol, cx);
        set_select(&self.inputs.newline, &f.newline, cx);

        // 端口候选只列系统实际枚举到的串口；配置里保存但不存在的端口由
        // Select 触发器继续显示并追加灰色「(无效)」，不混进候选列表。
        let options = port_options(&f.ports);
        self.inputs.port.update(cx, |state, cx| {
            state.set_items(options, cx);
        });
        set_select(&self.inputs.port, &f.serial_port, cx);

        if let Some(rename_id) = f.renaming {
            let name = self
                .model
                .read(cx)
                .session(&rename_id)
                .map(AppModel::display_name)
                .unwrap_or_default();
            set_input(&self.inputs.rename, name, window, cx);
            self.inputs.rename.update(cx, |state, cx| {
                state.focus(window, cx);
            });
        }

        self.sync_key = Some(key);
        self.ports_sig = Some(ports_sig);
    }

    // ── 键盘 ────────────────────────────────────────────────────────────

    fn any_input_focused(&self, window: &Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return false;
        };
        let handles: Vec<FocusHandle> = vec![
            self.inputs.draft.read(cx).focus_handle(cx),
            self.inputs.rename.read(cx).focus_handle(cx),
            self.inputs.net_host.read(cx).focus_handle(cx),
            self.inputs.net_port.read(cx).focus_handle(cx),
            self.inputs.local_port.read(cx).focus_handle(cx),
            self.inputs.idle_ms.read(cx).focus_handle(cx),
            self.inputs.interval_ms.read(cx).focus_handle(cx),
            self.inputs.loop_ms.read(cx).focus_handle(cx),
            self.inputs.custom_start.read(cx).focus_handle(cx),
            self.inputs.custom_end.read(cx).focus_handle(cx),
            self.inputs.preset_name.read(cx).focus_handle(cx),
            self.inputs.preset_text.read(cx).focus_handle(cx),
            self.inputs.accent.read(cx).focus_handle(cx),
        ];
        handles.iter().any(|h| *h == focused)
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.read(cx).export_dialog.is_some()
            && ev.keystroke.key.eq_ignore_ascii_case("escape")
        {
            self.model.update(cx, |m, cx| m.close_export_dialog(cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.model.read(cx).update_open
            && ev.keystroke.key.eq_ignore_ascii_case("escape")
        {
            self.model.update(cx, |m, cx| m.close_update_dialog(cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.model.read(cx).renaming.is_some() && ev.keystroke.key.eq_ignore_ascii_case("escape")
        {
            self.model.update(cx, |m, cx| m.cancel_renaming(cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.shortcuts_open && ev.keystroke.key.eq_ignore_ascii_case("escape") {
            self.shortcuts_open = false;
            cx.notify();
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.model.read(cx).custom_framing_open
            && ev.keystroke.key.eq_ignore_ascii_case("escape")
        {
            self.model.update(cx, |m, cx| m.close_custom_framing(cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.model.read(cx).preset_form.open && ev.keystroke.key.eq_ignore_ascii_case("escape") {
            self.model.update(cx, |m, cx| m.close_preset_form(cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if self.model.read(cx).capturing.is_some() {
            if let Some(combo) = util::combo_from_keystroke(&ev.keystroke) {
                self.model.update(cx, |m, cx| m.capture_shortcut(combo, cx));
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }

        let settings = self.model.read(cx).settings().clone();
        let hit = |key: serialtools_core::types::ShortcutId| {
            settings
                .shortcuts
                .get(&key)
                .map(|combo| !combo.is_empty() && util::combo_matches(&ev.keystroke, combo))
                .unwrap_or(false)
        };
        use serialtools_core::types::ShortcutId as K;

        if hit(K::Send) {
            let draft_focused = window
                .focused(cx)
                .is_some_and(|focused| focused == self.inputs.draft.read(cx).focus_handle(cx));
            if !draft_focused {
                return;
            }
            self.model.update(cx, |m, cx| m.send_draft(cx));
        } else if hit(K::FocusSearch) {
            if self.page != Page::Session {
                return;
            }
            let id = self.model.read(cx).active_id().to_string();
            let panel = self.model.update(cx, |m, cx| m.panel_for(&id, cx));
            panel.update(cx, |panel, cx| panel.focus_search(window, cx));
        } else if hit(K::NewSession) {
            self.model.update(cx, |m, cx| m.add_session(cx));
        } else if hit(K::TogglePause) {
            self.model.update(cx, |m, cx| m.toggle_pause(cx));
        } else if hit(K::ClearLog) {
            self.model.update(cx, |m, cx| m.clear_log(cx));
        } else if hit(K::ToggleRecord) {
            let direct = settings.record_direct_shortcut;
            self.model
                .update(cx, |m, cx| m.toggle_record(direct, window, cx));
        } else if hit(K::ToggleConfig) {
            self.model.update(cx, |m, cx| m.toggle_config_page(cx));
        } else if hit(K::ToggleRight) {
            self.layout.toggle_right();
            self.commit_layout(cx);
        } else if hit(K::StopLoops) {
            let search_focused = {
                let app = self.model.read(cx);
                let id = app.active_id();
                app.panel_entities()
                    .get(id)
                    .is_some_and(|panel| panel.read(cx).search_has_focus(window, cx))
            };
            if search_focused || self.any_input_focused(window, cx) {
                // 输入框内的 Esc 必须继续交给重命名取消、失焦等控件行为。
                return;
            }
            self.model.update(cx, |m, cx| m.stop_loops(cx));
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    /// 导出选项对话框：格式（文本/HEX）、编码与三项开关。
    fn render_export_dialog(
        &self,
        state: &ExportDialogState,
        cx: &mut Context<AppShell>,
    ) -> AnyElement {
        let theme = cx.design();
        let m_format = self.model.clone();
        let m_enc = self.model.clone();
        let m_ts = self.model.clone();
        let m_kind = self.model.clone();
        let m_sys = self.model.clone();
        let m_cancel = self.model.clone();
        let m_ok = self.model.clone();

        let format = widgets::segmented(
            "export-format",
            &[("text", "文本"), ("hex", "HEX")],
            if state.format_hex { "hex" } else { "text" },
            cx,
            move |v, _, cx| {
                let hex = v == "hex";
                m_format.update(cx, |m, cx| m.set_export_hex(hex, cx));
            },
        );
        let encoding = widgets::segmented(
            "export-encoding",
            &[("utf-8", "UTF8"), ("gbk", "GBK"), ("ascii", "ASCII")],
            state.encoding.as_str(),
            cx,
            move |v, _, cx| {
                let enc = v.to_string();
                m_enc.update(cx, |m, cx| m.set_export_encoding(&enc, cx));
            },
        );

        let row = |label: &str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(72.))
                        .text_size(px(12.))
                        .text_color(theme.colors.dim)
                        .child(label.to_string()),
                )
                .child(div().flex_1().min_w(px(0.)).child(control))
        };

        let mut body = div().flex().flex_col().gap(px(8.));
        body = body.child(row("格式", format.into_any_element()));
        if !state.format_hex {
            body = body.child(row("编码", encoding.into_any_element()));
        }
        // 三个开关共用一个标签宽度，开关彼此对齐
        let sw_lbl = crate::views::widgets::switch_label_width(&[
            "包含时间戳",
            "包含方向标签",
            "包含系统提示（SYS）",
        ]);
        body = body
            .child(switch_row_cfg(
                SwitchRow {
                    id: "export-with-ts".into(),
                    label: "包含时间戳".into(),
                    checked: state.with_ts,
                    disabled: false,
                    label_width: Some(sw_lbl),
                    tip: None,
                },
                cx,
                move |v, _, cx| {
                    let _ = v;
                    m_ts.update(cx, |m, cx| m.toggle_export_flag(ExportFlag::Ts, cx));
                },
            ))
            .child(switch_row_cfg(
                SwitchRow {
                    id: "export-with-kind".into(),
                    label: "包含方向标签".into(),
                    checked: state.with_kind,
                    disabled: false,
                    label_width: Some(sw_lbl),
                    tip: None,
                },
                cx,
                move |v, _, cx| {
                    let _ = v;
                    m_kind.update(cx, |m, cx| m.toggle_export_flag(ExportFlag::Kind, cx));
                },
            ))
            .child(switch_row_cfg(
                SwitchRow {
                    id: "export-include-sys".into(),
                    label: "包含系统提示（SYS）".into(),
                    checked: state.include_sys,
                    disabled: false,
                    label_width: Some(sw_lbl),
                    tip: None,
                },
                cx,
                move |v, _, cx| {
                    let _ = v;
                    m_sys.update(cx, |m, cx| m.toggle_export_flag(ExportFlag::Sys, cx));
                },
            ));

        div()
            .id("export-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.colors.overlay)
            .occlude()
            .child(
                div()
                    .id("export-card")
                    .occlude()
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(16.))
                    .rounded(theme.metrics.radius)
                    .bg(theme.colors.panel)
                    .border_1()
                    .border_color(theme.colors.hairline)
                    .shadow(theme.pop_shadows())
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.colors.text)
                            .child("导出选项"),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(2.))
                            .child(
                                StButton::new("export-cancel")
                                    .ghost()
                                    .label("取消")
                                    .on_click(move |_, _, cx| {
                                        m_cancel.update(cx, |m, cx| m.close_export_dialog(cx));
                                    }),
                            )
                            .child(
                                StButton::new("export-ok")
                                    .primary()
                                    .label("选择保存位置并导出")
                                    .on_click(move |_, _, cx| {
                                        m_ok.update(cx, |m, cx| m.confirm_export_dialog(cx));
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 更新中心弹窗：更新源选择 + 检查中 / 有新版本 / 已是最新 / 下载进度 / 已下载 / 失败。
    fn render_update_dialog(&self, phase: &UpdatePhase, cx: &mut Context<AppShell>) -> AnyElement {
        let theme = cx.design();
        let source = self.model.read(cx).settings().update_source;
        let source_label = source.label();
        let source_locked = matches!(
            phase,
            UpdatePhase::Downloading { .. } | UpdatePhase::Ready { .. }
        );
        self.inputs.update_source_locked.set(source_locked);

        let mut description = String::new();
        let copy_url = source.repo_url().to_string();
        let on_copy = cx.listener(move |this, _: &ClickEvent, _window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
            this.update_copied = true;
            cx.notify();
            this.model.update(cx, |m, cx| m.toast("已复制更新源地址", cx));
        });
        let open_release = move || {
            let url = source.releases_url();
            StButton::new("update-open-release")
                .label("打开下载页")
                .on_click(move |_, _, cx| cx.open_url(url))
        };
        let source_field = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(36.))
            .rounded(theme.metrics.radius_ctl)
            .bg(theme.colors.panel_2)
            .border_1()
            .border_color(theme.colors.hairline)
            .child(
                div()
                    .w(px(112.))
                    .h_full()
                    .flex_none()
                    .child(self.inputs.update_source.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .border_l_1()
                    .border_color(theme.colors.hairline)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px(px(10.))
                            .text_size(px(11.5))
                            .text_color(theme.colors.dim)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .child(source.repo_url().to_string()),
                    )
                    .child(
                        div()
                            .id("update-source-copy")
                            .group("update-source-copy")
                            .w(px(36.))
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_l_1()
                            .border_color(theme.colors.hairline)
                            .cursor(CursorStyle::PointingHand)
                            .text_color(theme.colors.dim)
                            .hover(|style| {
                                style.bg(theme.colors.hover).text_color(theme.colors.text)
                            })
                            .on_click(on_copy)
                            .child(if self.update_copied {
                                crate::icons::checkmark(16.)
                                    .text_color(rgb(0x16a34a))
                            } else {
                                crate::icons::copy(16.)
                                    .text_color(theme.colors.dim)
                                    .group_hover("update-source-copy", |style| {
                                        style.text_color(theme.colors.text)
                                    })
                            })
                            .hint(if self.update_copied {
                                "已复制"
                            } else {
                                "复制更新源地址"
                            }),
                    ),
            );
        let source_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .text_color(theme.colors.text)
                    .child("更新源"),
            )
            .child(source_field.flex_1().min_w(px(0.)));
        let mut body = div().flex().flex_col().gap(px(10.));
        let mut actions = div().flex().justify_end().gap(px(8.)).p(px(2.)).min_h(px(28.));

        match phase {
            UpdatePhase::Idle => {
                let m_check = self.model.clone();
                actions = actions
                    .child(
                        StButton::new("update-check")
                            .primary()
                            .label("检查更新")
                            .on_click(move |_, _, cx| {
                                m_check.update(cx, |m, cx| m.check_update_now(cx));
                            }),
                    )
                    .child(open_release());
            }
            UpdatePhase::Checking => {
                description = format!("正在从 {source_label} 检查最新版本…");
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.colors.dim)
                        .child(format!("正在连接 {source_label}…")),
                );
                actions = actions
                    .child(
                        StButton::new("update-check")
                            .primary()
                            .disabled(true)
                            .label("检查中…"),
                    )
                    .child(open_release());
            }
            UpdatePhase::Available(info) => {
                description = format!("当前版本 v{}，发现新版本 v{}。", info.current, info.latest);
                let notes = if info.notes.trim().is_empty() {
                    "暂无更新说明".to_string()
                } else {
                    info.notes.trim().to_string()
                };
                let mut notes_box = div()
                    .id("update-notes")
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .p(px(8.))
                    .rounded(theme.metrics.radius_ctl)
                    .bg(theme.colors.ctl)
                    .text_size(px(12.))
                    .text_color(theme.colors.dim);
                for line in notes.lines() {
                    notes_box = notes_box.child(div().child(line.to_string()));
                }
                body = body.child(notes_box);
                let m_check = self.model.clone();
                let m_download = self.model.clone();
                actions = actions
                    .child(
                        StButton::new("update-check")
                            .ghost()
                            .label("检查更新")
                            .on_click(move |_, _, cx| {
                                m_check.update(cx, |m, cx| m.check_update_now(cx));
                            }),
                    )
                    .child(open_release())
                    .child(
                        StButton::new("update-download")
                            .primary()
                            .label("下载并更新")
                            .on_click(move |_, _, cx| {
                                m_download.update(cx, |m, cx| m.start_update_download(cx));
                            }),
                    );
            }
            UpdatePhase::Latest(info) => {
                description = format!("当前版本 v{}，已是最新版本。", info.current);
                let m_check = self.model.clone();
                actions = actions
                    .child(
                        StButton::new("update-check")
                            .primary()
                            .label("检查更新")
                            .on_click(move |_, _, cx| {
                                m_check.update(cx, |m, cx| m.check_update_now(cx));
                            }),
                    )
                    .child(open_release());
            }
            UpdatePhase::Downloading {
                info,
                downloaded,
                total,
            } => {
                description = format!(
                    "正在下载 v{}，下载完成后可选择立即重启应用更新。",
                    info.latest
                );
                let total = if *total > 0 { *total } else { info.size };
                let pct = if total > 0 {
                    (*downloaded * 100 / total).min(100) as f32
                } else {
                    0.0
                };
                let bar_w = (446.0 * pct / 100.0).max(0.0);
                let progress_text = if total > 0 {
                    format!(
                        "{:.0}%（{:.1} / {:.1} MB）",
                        pct,
                        *downloaded as f64 / 1048576.0,
                        total as f64 / 1048576.0
                    )
                } else {
                    format!("已下载 {:.1} MB", *downloaded as f64 / 1048576.0)
                };
                body = body
                    .child(
                        div()
                            .h(px(6.))
                            .w_full()
                            .rounded(px(999.))
                            .bg(theme.colors.ctl)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(px(bar_w))
                                    .rounded(px(999.))
                                    .bg(theme.accent),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.colors.dim)
                            .child(progress_text),
                    );
            }
            UpdatePhase::Ready { info, .. } => {
                description = format!("新版本 v{} 已下载完成，重启应用后生效。", info.latest);
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.colors.dim)
                        .child(format!("当前版本 v{} → v{}", info.current, info.latest)),
                );
                let on_restart = cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.restart_for_update(window, cx)
                });
                actions = actions
                    .child(open_release())
                    .child(
                        StButton::new("update-restart")
                            .primary()
                            .label("立即重启")
                            .on_click(on_restart),
                    );
            }
            UpdatePhase::Error(_message) => {
                // 失败时不显示错误文字，保留说明区的空白间隙
                let m_check = self.model.clone();
                actions = actions
                    .child(
                        StButton::new("update-check")
                            .primary()
                            .label("检查更新")
                            .on_click(move |_, _, cx| {
                                m_check.update(cx, |m, cx| m.check_update_now(cx));
                            }),
                    )
                    .child(open_release());
            }
        }

        let close_enabled = !matches!(phase, UpdatePhase::Downloading { .. });
        let m_close_x = self.model.clone();
        let on_close_x = cx.listener(move |_this, _: &ClickEvent, _window, cx| {
            m_close_x.update(cx, |m, cx| m.close_update_dialog(cx));
        });
        let card = div()
            .id("update-card")
            .occlude()
            .w(px(580.))
            .h(px(420.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(theme.metrics.radius)
            .bg(theme.colors.panel)
            .border_1()
            .border_color(theme.colors.hairline)
            .shadow(theme.pop_shadows())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.colors.text)
                            .child("更新中心"),
                    )
                    .child(
                        div()
                            .id("update-close-x")
                            .group("update-close-x")
                            .w(px(24.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(theme.metrics.radius_sm)
                            .text_color(theme.colors.dim)
                            .when(close_enabled, |this| {
                                this.cursor(CursorStyle::PointingHand)
                                    .hover(|style| {
                                        style.bg(theme.colors.hover).text_color(theme.colors.text)
                                    })
                                    .on_click(on_close_x)
                            })
                            .when(!close_enabled, |this| this.opacity(0.4))
                            .child(
                                crate::icons::close(14.)
                                    .text_color(theme.colors.dim)
                                    .when(close_enabled, |this| {
                                        this.group_hover("update-close-x", |style| {
                                            style.text_color(theme.colors.text)
                                        })
                                    }),
                            )
                            .hint("关闭"),
                    ),
            )
            .child(
                div()
                    .min_h(px(21.))
                    .text_size(px(12.))
                    .text_color(theme.colors.dim)
                    .child(description),
            )
            .child(source_row)
            .child(
                div()
                    .id("update-body-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(actions);

        div()
            .id("update-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.colors.overlay)
            .occlude()
            .child(card)
            .into_any_element()
    }

    /// 保存配置后启动替换助手，并退出当前进程。
    fn restart_for_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.model.read(cx).update_ready_path() else {
            return;
        };
        self.model.update(cx, |m, _| m.save_config_now());
        match serialtools_core::update::apply_update_and_restart(std::path::Path::new(&path)) {
            Ok(()) => {
                window.remove_window();
                cx.quit();
            }
            Err(e) => self.model.update(cx, |m, cx| {
                m.update_restart_failed(format!("重启更新失败：{e}"), cx)
            }),
        }
    }

    /// 「自定义断帧」配置弹窗：起始 / 结束标记与边界字节。
    ///
    /// 接收卡里只留一个铅笔按钮，这三项配置收在这里（对应 Tauri2 的
    /// `CustomFramingDialog`）。
    fn render_custom_framing_dialog(&self, cx: &mut Context<AppShell>) -> AnyElement {
        let theme = cx.design();
        let include = self
            .model
            .read(cx)
            .active()
            .map(|s| s.recv.frame_rules.custom.include)
            .unwrap_or(FrameInclude::None);

        let m_include = self.model.clone();
        let mut chips = div().id("framing-include").flex().gap(px(4.)).flex_wrap();
        for (value, label, kind) in [
            ("both", "都保留", FrameInclude::Both),
            ("none", "都去掉", FrameInclude::None),
            ("start", "留头", FrameInclude::Start),
            ("end", "留尾", FrameInclude::End),
        ] {
            let m = m_include.clone();
            chips = chips.child(widgets::chip(
                ElementId::Name(format!("framing-include-{value}").into()),
                label,
                include == kind,
                cx,
                move |_, _, cx| {
                    m.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.custom.include = kind)
                    });
                },
            ));
        }

        // 三行共用一个标签宽度，控件左边才能对齐。
        let lbl = widgets::label_width(&["起始标记", "结束标记", "边界字节"]);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(widgets::field_row(
                "起始标记",
                lbl,
                cx,
                crate::components::text_input(&self.inputs.custom_start, cx),
            ))
            .child(widgets::field_row(
                "结束标记",
                lbl,
                cx,
                crate::components::text_input(&self.inputs.custom_end, cx),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(widgets::field_label("边界字节", lbl, cx))
                    .child(chips),
            );

        let m_close = self.model.clone();
        div()
            .id("framing-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.colors.overlay)
            .occlude()
            .child(
                div()
                    .id("framing-card")
                    .occlude()
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(16.))
                    .rounded(theme.metrics.radius)
                    .bg(theme.colors.panel)
                    .border_1()
                    .border_color(theme.colors.hairline)
                    .shadow(theme.pop_shadows())
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.colors.text)
                            .child("自定义断帧"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.colors.dim)
                            .child(
                                "按起始 / 结束标记切帧；再次遇到帧头即切帧。三条规则同时启用时先命中者生效。",
                            ),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(2.))
                            .child(
                                StButton::new("framing-close").label("关闭").on_click(
                                    move |_, _, cx| {
                                        m_close.update(cx, |m, cx| m.close_custom_framing(cx));
                                    },
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_confirm(&self, request: &ConfirmRequest, cx: &mut Context<AppShell>) -> AnyElement {
        let on_cancel = cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.model.update(cx, |m, cx| m.cancel_confirm(cx));
        });
        let title = request.title();
        let description = request.description();
        let confirm_text = request.confirm_text();

        match request.clone() {
            ConfirmRequest::ExitApp { .. } => {
                let on_confirm = cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.confirm_close(window, cx);
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
            ConfirmRequest::CloseSession { id, .. } => {
                let on_confirm = cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.model.update(cx, |m, cx| {
                        m.cancel_confirm(cx);
                        m.close_session(&id, cx);
                    });
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
            ConfirmRequest::DeletePreset { id, .. } => {
                let on_confirm = cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.model.update(cx, |m, cx| {
                        m.cancel_confirm(cx);
                        m.remove_preset(&id, cx);
                    });
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
            ConfirmRequest::DeleteHistoryItem { key, .. } => {
                let on_confirm = cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.model.update(cx, |m, cx| {
                        m.cancel_confirm(cx);
                        m.remove_history_item(&key, cx);
                    });
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
            ConfirmRequest::DeleteHistoryFile { path, .. } => {
                let on_confirm = cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.model.update(cx, |m, cx| {
                        m.cancel_confirm(cx);
                        m.delete_history_file(&path, cx);
                    });
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
            ConfirmRequest::ClearHistoryFiles { .. } => {
                let on_confirm = cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.model.update(cx, |m, cx| {
                        m.cancel_confirm(cx);
                        m.clear_history_files(cx);
                    });
                });
                modal::confirm_overlay(
                    &title,
                    &description,
                    confirm_text,
                    cx,
                    on_confirm,
                    on_cancel,
                )
            }
        }
    }
}

impl LayoutHost for AppShell {
    fn layout(&self) -> &LayoutState {
        &self.layout
    }

    fn resizing_kind(&self) -> Option<ResizeKind> {
        self.drag
            .as_ref()
            .filter(|drag| drag.active)
            .map(|drag| drag.kind)
    }

    fn content_page(&self) -> Option<ContentPage> {
        match self.page {
            Page::Config => Some(ContentPage::Config),
            Page::History => Some(ContentPage::History),
            Page::Session => None,
        }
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
        let avail_width = f32::from(viewport.width) - gap * 5.0;
        let avail_height = f32::from(viewport.height) - f32::from(TITLE_BAR_HEIGHT) - gap * 3.0;

        // 拖动优先于收起动画：立即停掉动画，从当前可见宽度开始拖。
        self.side_anim = None;
        self.right_anim = None;
        self.layout.side_visual = None;
        self.layout.right_visual = None;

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
    ) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if !drag.active {
            if !drag.exceeds_threshold(position) {
                return false;
            }
            drag.active = true;
        }
        self.layout = drag.apply(position);
        cx.notify();
        true
    }

    fn end_resize(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        // 阈值内的松开只是点击（包括第二次按下后的复位流程），不制造一次无意义的配置写入。
        if drag.active {
            self.commit_layout(cx);
        }
        cx.notify();
    }

    fn reset_resize(&mut self, kind: ResizeKind, cx: &mut Context<Self>) {
        match kind {
            ResizeKind::Send => self.layout.reset_send_height(),
            ResizeKind::Preset => self.layout.reset_preset_ratio(),
            _ => return,
        }
        self.drag = None;
        self.commit_layout(cx);
        cx.notify();
    }

    fn toggle_side(&mut self, cx: &mut Context<Self>) {
        let animate = !cx.reduce_motion();
        let from = self.layout.side_width();
        self.layout.side_visual = None;
        self.layout.toggle_side();
        let to = self.layout.side_width();
        if !animate || (to - from).abs() < 0.5 {
            self.side_anim = None;
        } else {
            self.layout.side_visual = Some(from);
            self.side_anim = Some(PaneAnim::new(from, to));
        }
        self.commit_layout(cx);
        cx.notify();
    }

    fn toggle_right(&mut self, cx: &mut Context<Self>) {
        let animate = !cx.reduce_motion();
        let from = self.layout.right_width();
        self.layout.right_visual = None;
        self.layout.toggle_right();
        let to = self.layout.right_width();
        if !animate || (to - from).abs() < 0.5 {
            self.right_anim = None;
        } else {
            self.layout.right_visual = Some(from);
            self.right_anim = Some(PaneAnim::new(from, to));
        }
        self.commit_layout(cx);
        cx.notify();
    }

    fn sidebar_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        sidebar::render_sidebar(&self.model, &self.inputs, self.layout.side_collapsed, cx)
    }

    fn left_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        left_column::render_left_column(&self.model, &self.inputs, cx)
    }

    fn log_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.model.read(cx).active_id().to_string();
        self.model
            .update(cx, |m, cx| m.panel_for(&id, cx))
            .into_any_element()
    }

    fn send_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        send_bar::render_send_bar(&self.model, &self.inputs, cx)
    }

    fn preset_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        right_panel::render_presets(&self.model, &self.inputs, cx)
    }

    fn history_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        right_panel::render_history(&self.model, &self.inputs, cx)
    }

    fn page_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            Page::Config => {
                settings_page::render_settings_page(&self.model, &self.inputs, &self.controls, cx)
            }
            Page::History => history_page::render_history_page(&self.model, cx),
            Page::Session => crate::layout::placeholder("内容页", cx),
        }
    }
}

impl TitleBarHost for AppShell {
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

    fn show_theme_toggle(&self) -> bool {
        true
    }

    fn toggle_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
    }

    fn theme_mode(&self) -> ThemeMode {
        self.mode
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.update_settings(cx, |s| {
                s.theme = match s.theme {
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Auto,
                    ThemeMode::Auto => ThemeMode::Light,
                }
            })
        });
    }

    fn open_about(&mut self, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.set_settings_tab(SettingsTab::About, cx);
            m.set_page(Page::Config, cx);
        });
        cx.notify();
    }

    fn request_update(&mut self, cx: &mut Context<Self>) {
        self.update_copied = false;
        self.model.update(cx, |m, cx| m.request_update(cx));
    }

    fn update_available(&self) -> bool {
        self.update_available
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step_pane_anims(window);
        self.refresh_cache(cx);
        self.ensure_close_guard(window, cx);
        self.ensure_subscriptions(window, cx);
        self.ensure_settings_controls(window, cx);
        self.sync_inputs(window, cx);

        let resizing = self.resizing_kind();
        let cursor = resizing.map(ResizeKind::cursor).unwrap_or_default();
        let on_key =
            cx.listener(|this, ev: &KeyDownEvent, window, cx| this.handle_key(ev, window, cx));

        let background = cx.theme().background;

        let confirm = self.model.read(cx).confirm().cloned();
        let export_dialog = self.model.read(cx).export_dialog.clone();
        let toast = self.model.read(cx).toast_text().cloned();
        let framing_open = self.model.read(cx).custom_framing_open;
        let (update_open, update_dialog) = {
            let m = self.model.read(cx);
            (
                m.update_open,
                m.update_dialog.clone().unwrap_or(UpdatePhase::Idle),
            )
        };
        let preset_open = self.model.read(cx).preset_form.open;
        let confirm_el = confirm
            .as_ref()
            .map(|request| self.render_confirm(request, cx));
        let export_el = export_dialog
            .as_ref()
            .map(|state| self.render_export_dialog(state, cx));
        let framing_el = framing_open.then(|| self.render_custom_framing_dialog(cx));
        let update_el = update_open
            .then(|| self.render_update_dialog(&update_dialog, cx));
        let preset_el =
            preset_open.then(|| right_panel::preset_dialog(&self.model, &self.inputs, cx));

        let shortcuts = self
            .shortcuts_open
            .then(|| settings_page::shortcut_rows(self.model.read(cx).settings()));
        let ctrl_scroll = self.ctrl_scroll_canvas();
        let resize_events = self.resize_events_canvas(cx);
        let session_drag_events = self.session_drag_events_canvas(cx);
        let item_drag_events = self.item_drag_events_canvas(cx);
        let drag_card = self.render_session_drag_card(cx);
        let item_drag_card = self.render_item_drag_card(cx);
        let close_shortcuts = cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.shortcuts_open = false;
            cx.notify();
        });

        div()
            .id("app-shell")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .capture_key_down(on_key)
            .child(render_title_bar(self, window, cx))
            .child(render_layout(self, cx))
            .child(ctrl_scroll)
            .children(resize_events)
            .when_some(session_drag_events, |this, el| this.child(el))
            .when_some(item_drag_events, |this, el| this.child(el))
            .when_some(drag_card, |this, el| this.child(el))
            .when_some(item_drag_card, |this, el| this.child(el))
            .when(resizing.is_some(), |this| {
                this.child(
                    div()
                        .id("resize-overlay")
                        .absolute()
                        .inset_0()
                        .cursor(cursor),
                )
            })
            .when_some(confirm_el, |this, el| this.child(el))
            .when_some(export_el, |this, el| this.child(el))
            .when_some(framing_el, |this, el| this.child(el))
            .when_some(preset_el, |this, el| this.child(el))
            .when_some(update_el, |this, el| this.child(el))
            .when_some(shortcuts, |this, rows| {
                this.child(modal::shortcuts_overlay(&rows, cx, close_shortcuts))
            })
            .when_some(toast, |this, text| {
                this.child(modal::toast_overlay(&text, cx))
            })
    }
}

fn set_input(
    state: &Entity<gpui_kit::component::input::InputState>,
    value: impl AsRef<str>,
    window: &mut Window,
    cx: &mut App,
) {
    let value = SharedString::from(value.as_ref().to_string());
    state.update(cx, |state, cx| {
        if state.value() != value {
            state.set_value(value, window, cx);
        }
    });
}

fn set_textarea(
    state: &Entity<gpui_kit::component::input::TextareaState>,
    value: impl AsRef<str>,
    window: &mut Window,
    cx: &mut App,
) {
    let value = SharedString::from(value.as_ref().to_string());
    state.update(cx, |state, cx| {
        if state.value() != value {
            state.set_value(value, window, cx);
        }
    });
}

fn set_select(state: &Entity<StSelectState>, value: &str, cx: &mut App) {
    let value: SharedString = value.to_string().into();
    state.update(cx, |state, cx| {
        state.set_selected_value(&value, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{ease_in_out, PaneAnim, PANE_ANIM_DURATION};
    use std::time::{Duration, Instant};

    #[test]
    fn pane_anim_runs_from_start_width_to_end_width() {
        let started = Instant::now();
        let anim = PaneAnim {
            started,
            from: 60.0,
            to: 196.0,
        };
        assert!((anim.value(started).unwrap() - 60.0).abs() < 0.01);
        let mid = anim
            .value(started + PANE_ANIM_DURATION / 2)
            .expect("动画中点仍有宽度");
        assert!(mid > 60.0 && mid < 196.0);
        // 到点即结束，调用方据此去掉 `*_visual` 并停止请求下一帧
        assert!(anim.value(started + PANE_ANIM_DURATION).is_none());
        assert!(anim.value(started + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn ease_in_out_is_clamped_between_endpoints() {
        assert!((ease_in_out(0.0) - 0.0).abs() < 1e-6);
        assert!((ease_in_out(1.0) - 1.0).abs() < 1e-6);
        let mut previous = 0.0;
        for step in 1..=20 {
            let value = ease_in_out(step as f32 / 20.0);
            assert!(value >= previous, "缓动必须单调递增");
            previous = value;
        }
    }
}
