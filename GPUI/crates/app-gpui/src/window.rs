//! 窗口外壳：无边框窗口选项、启动时的尺寸收敛、关闭拦截，以及把标题栏、
//! 三栏骨架、各面板与模型组装起来的集成入口 [`AppShell`]。
//!
//! 行为参照 `Tauri2/src-tauri/src/window.rs` 与 `App.tsx`：
//! - `decorations: false` → 自绘标题栏，窗口按钮交给系统 hit-test；
//! - 还有接口在连接 / 监听时拦截关闭，改为弹确认框；
//! - 关闭前先把各会话的最新状态落盘。

use std::rc::Rc;

use gpui_kit::component::input::InputEvent;
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::{ActiveTheme as _, TitleBar, TITLE_BAR_HEIGHT};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{NetMode, Tab, ThemeMode};

use crate::layout::{render_layout, ContentPage, LayoutHost, LayoutState, ResizeDrag, ResizeKind};
use crate::model::{AppModel, ConfirmRequest, Page};
use crate::title_bar::{render_title_bar, TitleBarHost};
use crate::views::inputs::{port_options, Inputs, SelectOption, StSelectState};
use crate::views::settings_controls::SettingsControls;
use crate::views::util;
use crate::views::{
    history_page, left_column, modal, right_panel, send_bar, settings_page, sidebar,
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
    delim_enabled: bool,
    renaming: Option<String>,
    draft: String,
    net_host: String,
    local_host: String,
    net_port: String,
    local_port: String,
    gap_ms: String,
    loop_ms: String,
    delim_start: String,
    delim_end: String,
    accent: String,
    serial_port: String,
    baud: String,
    data_bits: String,
    parity: String,
    stop_bits: String,
    flow: String,
    encoding: String,
    eol: String,
    ports: Vec<serialtools_core::PortItem>,
}

/// 应用外壳。
pub struct AppShell {
    model: Entity<AppModel>,
    inputs: Rc<Inputs>,
    layout: LayoutState,
    drag: Option<ResizeDrag>,
    close_guard_installed: bool,
    subscriptions_installed: bool,
    /// 上一次把模型值写回控件时的状态签名
    sync_key: Option<SyncKey>,
    /// 上一次重建端口下拉时的候选签名
    ports_sig: Option<Vec<(String, String)>>,
    /// 缓存的页面 / 标题栏信息：`LayoutHost` / `TitleBarHost` 的只读方法不带上下文，
    /// 每帧渲染前刷新这几个字段
    page: Page,
    session_label: Option<SharedString>,
    dark: bool,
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
            close_guard_installed: false,
            subscriptions_installed: false,
            sync_key: None,
            ports_sig: None,
            page: Page::Session,
            session_label: None,
            dark: false,
            controls: SettingsControls::new(),
            shortcuts_open: false,
        }
    }

    /// 刷新给无上下文 trait 方法使用的缓存字段。
    fn refresh_cache(&mut self, cx: &App) {
        let app = self.model.read(cx);
        self.page = app.page();
        self.session_label = app
            .active()
            .map(|s| SharedString::from(AppModel::display_name(s)));
        self.dark = app.settings().theme == ThemeMode::Dark;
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

    fn ensure_subscriptions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.subscriptions_installed {
            return;
        }
        self.subscriptions_installed = true;

        // 模型变化 → 外壳重绘
        let model = self.model.clone();
        cx.observe(&model, |_this, _model, cx| cx.notify()).detach();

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
        cx.subscribe_in(&rename, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let Some(id) = this.model.read(cx).renaming.clone() else {
                    return;
                };
                let value = state.read(cx).value().to_string();
                this.model
                    .update(cx, |m, cx| m.rename_session(&id, &value, cx));
            }
        })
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

        let local_host = self.inputs.local_host.clone();
        cx.subscribe_in(
            &local_host,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model
                        .update(cx, |m, cx| m.patch_net(cx, |p| p.local_host = v));
                }
            },
        )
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

        let gap_ms = self.inputs.gap_ms.clone();
        cx.subscribe_in(&gap_ms, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = state.read(cx).value().to_string();
                if let Some(ms) = left_column::parse_u32(&v, 1, 5000) {
                    this.model.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.gap.gap_ms = ms)
                    });
                }
            }
        })
        .detach();

        let loop_ms = self.inputs.loop_ms.clone();
        cx.subscribe_in(&loop_ms, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let v = state.read(cx).value().to_string();
                if let Some(ms) = left_column::parse_u32(&v, 10, 60_000) {
                    this.model.update(cx, |m, cx| {
                        m.patch_send(cx, |s| s.loop_ms = ms);
                        m.sync_timers(cx);
                    });
                }
            }
        })
        .detach();

        let delim_start = self.inputs.delim_start.clone();
        cx.subscribe_in(
            &delim_start,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.delimiter.start_hex = v)
                    });
                }
            },
        )
        .detach();

        let delim_end = self.inputs.delim_end.clone();
        cx.subscribe_in(
            &delim_end,
            window,
            |this, state, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    let v = state.read(cx).value().to_string();
                    this.model.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.delimiter.end_hex = v)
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
        self.bind_select(window, cx, &self.inputs.eol.clone(), |this, v, _w, cx| {
            this.model
                .update(cx, |m, cx| m.patch_send(cx, |s| s.eol = v.to_string()));
        });

        // 首帧同步一次控件值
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
            move |this, _state, ev: &SelectEvent<SearchableVec<SelectOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = ev {
                    let value = value.to_string();
                    handler(this, &value, window, cx);
                }
            },
        )
        .detach();
    }

    // ── 模型 → 控件 ────────────────────────────────────────────────────

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = {
            let m = self.model.read(cx);
            let s = m.active();
            let ports = m.ports().to_vec();
            s.map(|s| FieldSnapshot {
                id: m.active_id().to_string(),
                tab: s.tab,
                mode: s.params.net.mode,
                delim_enabled: s.recv.frame_rules.delimiter.enabled,
                renaming: m.renaming.clone(),
                draft: s.draft.clone(),
                net_host: s.params.net.host.clone(),
                local_host: s.params.net.local_host.clone(),
                net_port: s.params.net.port.to_string(),
                local_port: s.params.net.local_port.to_string(),
                gap_ms: s.recv.frame_rules.gap.gap_ms.to_string(),
                loop_ms: s.send.loop_ms.to_string(),
                delim_start: s.recv.frame_rules.delimiter.start_hex.clone(),
                delim_end: s.recv.frame_rules.delimiter.end_hex.clone(),
                accent: m.settings().accent.clone(),
                serial_port: s.params.serial.port.clone(),
                baud: s.params.serial.baud.clone(),
                data_bits: s.params.serial.data_bits.clone(),
                parity: s.params.serial.parity.clone(),
                stop_bits: s.params.serial.stop_bits.clone(),
                flow: s.params.serial.flow.clone(),
                encoding: s.recv.encoding.clone(),
                eol: s.send.eol.clone(),
                ports,
            })
        };
        let Some(f) = fields else {
            return;
        };

        // 发送框内容可能被「填充」改动：与模型不一致时同步（set_value 不触发 Change）
        {
            let current = self.inputs.draft.read(cx).value().to_string();
            if current != f.draft {
                set_textarea(&self.inputs.draft, &f.draft, window, cx);
            }
        }

        let key: SyncKey = (
            f.id.clone(),
            f.tab,
            f.mode,
            f.delim_enabled,
            f.renaming.clone(),
        );
        let ports_sig: Vec<(String, String)> = f
            .ports
            .iter()
            .map(|p| (p.name.clone(), p.desc.clone()))
            .collect();
        let ports_changed = self.ports_sig.as_ref() != Some(&ports_sig);
        if self.sync_key.as_ref() == Some(&key) && !ports_changed {
            return;
        }

        set_input(&self.inputs.net_host, &f.net_host, window, cx);
        set_input(&self.inputs.local_host, &f.local_host, window, cx);
        set_input(&self.inputs.net_port, &f.net_port, window, cx);
        set_input(&self.inputs.local_port, &f.local_port, window, cx);
        set_input(&self.inputs.gap_ms, &f.gap_ms, window, cx);
        set_input(&self.inputs.loop_ms, &f.loop_ms, window, cx);
        set_input(&self.inputs.delim_start, &f.delim_start, window, cx);
        set_input(&self.inputs.delim_end, &f.delim_end, window, cx);
        set_input(&self.inputs.accent, &f.accent, window, cx);

        set_select(&self.inputs.baud, &f.baud, window, cx);
        set_select(&self.inputs.data_bits, &f.data_bits, window, cx);
        set_select(&self.inputs.parity, &f.parity, window, cx);
        set_select(&self.inputs.stop_bits, &f.stop_bits, window, cx);
        set_select(&self.inputs.flow, &f.flow, window, cx);
        set_select(
            &self.inputs.net_mode,
            match f.mode {
                NetMode::TcpClient => "tcp-client",
                NetMode::TcpServer => "tcp-server",
                NetMode::Udp => "udp",
            },
            window,
            cx,
        );
        set_select(&self.inputs.encoding, &f.encoding, window, cx);
        set_select(&self.inputs.eol, &f.eol, window, cx);

        if ports_changed {
            let options = port_options(&f.ports, &f.serial_port);
            self.inputs.port.update(cx, |state, cx| {
                state.set_items(SearchableVec::new(options), window, cx)
            });
        }
        set_select(&self.inputs.port, &f.serial_port, window, cx);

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
            self.inputs.local_host.read(cx).focus_handle(cx),
            self.inputs.net_port.read(cx).focus_handle(cx),
            self.inputs.local_port.read(cx).focus_handle(cx),
            self.inputs.gap_ms.read(cx).focus_handle(cx),
            self.inputs.loop_ms.read(cx).focus_handle(cx),
            self.inputs.delim_start.read(cx).focus_handle(cx),
            self.inputs.delim_end.read(cx).focus_handle(cx),
            self.inputs.preset_name.read(cx).focus_handle(cx),
            self.inputs.preset_text.read(cx).focus_handle(cx),
            self.inputs.accent.read(cx).focus_handle(cx),
        ];
        handles.iter().any(|h| *h == focused)
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts_open && ev.keystroke.key.eq_ignore_ascii_case("escape") {
            self.shortcuts_open = false;
            cx.notify();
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
            self.model.update(cx, |m, cx| m.send_draft(cx));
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
        } else if hit(K::StopLoops) && !self.any_input_focused(window, cx) {
            self.model.update(cx, |m, cx| m.stop_loops(cx));
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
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
        self.drag.as_ref().map(|drag| drag.kind)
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
        right_panel::render_history(&self.model, cx)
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

    fn show_theme_toggle(&self) -> bool {
        true
    }

    fn shortcuts_open(&self) -> bool {
        self.shortcuts_open
    }

    fn toggle_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
    }

    fn is_dark(&self) -> bool {
        self.dark
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.update_settings(cx, |s| {
                s.theme = match s.theme {
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                }
            })
        });
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_cache(cx);
        self.ensure_close_guard(window, cx);
        self.ensure_subscriptions(window, cx);
        self.ensure_settings_controls(window, cx);
        self.sync_inputs(window, cx);

        let resizing = self.resizing_kind();
        let cursor = resizing.map(ResizeKind::cursor).unwrap_or_default();
        let on_move = cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                this.update_resize(ev.position, window, cx);
            } else {
                this.end_resize(window, cx);
            }
        });
        let on_up = cx.listener(|this, _: &MouseUpEvent, window, cx| this.end_resize(window, cx));
        let on_up_out =
            cx.listener(|this, _: &MouseUpEvent, window, cx| this.end_resize(window, cx));
        let on_key =
            cx.listener(|this, ev: &KeyDownEvent, window, cx| this.handle_key(ev, window, cx));

        let background = cx.theme().background;

        let confirm = self.model.read(cx).confirm().cloned();
        let toast = self.model.read(cx).toast_text().cloned();
        let confirm_el = confirm
            .as_ref()
            .map(|request| self.render_confirm(request, cx));

        let shortcuts = self
            .shortcuts_open
            .then(|| settings_page::shortcut_rows(self.model.read(cx).settings()));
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
            .when_some(confirm_el, |this, el| this.child(el))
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

fn set_select(state: &Entity<StSelectState>, value: &str, window: &mut Window, cx: &mut App) {
    let value: SharedString = value.to_string().into();
    state.update(cx, |state, cx| {
        state.set_selected_value(&value, window, cx);
    });
}
