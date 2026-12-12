//! 三栏可拖拽布局骨架：侧栏 | 左栏 | 中间（日志区 + 发送区）| 右栏（预设 + 历史）。
//!
//! 这里只负责**结构、拖拽、折叠与尺寸持久化接口**；各区域的内容由后续代理通过
//! [`LayoutHost`] 的 slot 方法填充，默认渲染占位元素。
//!
//! 行为参照 `Tauri2/ui-react/src/App.tsx`：
//! - 分界线按下后只改本地状态（逐帧重排），松手才回写配置；
//! - 侧栏与左栏此消彼长，其余分界线只改被拖的那一栏，差额由中间栏吸收；
//! - 所有宽度按 [`pane`] 的上下限夹紧，避免某一块被挤没。

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{Settings, pane};

// ── 拖拽现场 ────────────────────────────────────────────────────────────

/// 可拖动的分界线。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeKind {
    /// 侧栏与左栏之间
    Side,
    /// 左栏与中间栏之间
    Left,
    /// 中间栏与右栏之间
    Right,
    /// 日志区与发送区之间（纵向）
    Send,
    /// 预设区与历史区之间（纵向）
    Preset,
}

impl ResizeKind {
    /// 拖动这条分界线时显示的指针。
    pub fn cursor(self) -> CursorStyle {
        match self {
            Self::Send | Self::Preset => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeLeftRight,
        }
    }

    /// 纵向分界线（日志/发送、预设/历史）。
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Send | Self::Preset)
    }
}

/// 布局尺寸状态：与 `core::types::Settings` 的分栏字段一一对应。
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutState {
    /// 侧栏展开时的宽度
    pub side_w: f32,
    /// 左栏宽度
    pub left_w: f32,
    /// 右栏展开时的宽度
    pub right_w: f32,
    pub side_collapsed: bool,
    pub right_collapsed: bool,
    /// 右栏「发送预设」占比（0~1），余下给「历史发送」
    pub preset_ratio: f32,
    /// 发送区高度
    pub send_height: f32,
    /// 分栏间距（外观密度里的 `pane_gap`）
    pub pane_gap: f32,
}

impl LayoutState {
    /// 从配置读出初始尺寸；越界的值按 [`pane`] 的下限修正。
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            side_w: settings.side_w.max(pane::SIDE_MIN),
            left_w: settings.left_w.max(pane::LEFT_MIN),
            right_w: settings.right_w.max(pane::RIGHT_MIN),
            side_collapsed: settings.side_collapsed,
            right_collapsed: settings.right_collapsed,
            preset_ratio: settings.preset_ratio.clamp(0.05, 0.95),
            send_height: settings.send_height.max(pane::SEND_MIN_H),
            pane_gap: settings.density.pane_gap.max(0.0),
        }
    }

    /// 把当前尺寸写回配置（拖动松手、折叠切换后调用）。
    pub fn write_into(&self, settings: &mut Settings) {
        settings.side_w = self.side_w;
        settings.left_w = self.left_w;
        settings.right_w = self.right_w;
        settings.side_collapsed = self.side_collapsed;
        settings.right_collapsed = self.right_collapsed;
        settings.preset_ratio = self.preset_ratio;
        settings.send_height = self.send_height;
    }

    /// 实际渲染的侧栏宽度：收起时是可见窄条。
    pub fn side_width(&self) -> f32 {
        if self.side_collapsed {
            pane::SIDE_COLLAPSED
        } else {
            self.side_w
        }
    }

    /// 实际渲染的右栏宽度：收起时为 0（不渲染）。
    pub fn right_width(&self) -> f32 {
        if self.right_collapsed {
            pane::RIGHT_COLLAPSED
        } else {
            self.right_w
        }
    }

    pub fn toggle_side(&mut self) {
        self.side_collapsed = !self.side_collapsed;
    }

    pub fn toggle_right(&mut self) {
        self.right_collapsed = !self.right_collapsed;
    }
}

/// 一次拖动的现场：按下时记下起点与各栏宽度，之后每帧只按位移量重算。
#[derive(Clone, Debug)]
pub struct ResizeDrag {
    pub kind: ResizeKind,
    /// 按下时的指针位置（窗口坐标）
    pub origin: Point<Pixels>,
    /// 按下时的尺寸状态
    pub start: LayoutState,
    /// 可分配总宽：已扣掉左右外边距与三条分界线
    pub avail_width: f32,
    /// 可分配总高：已扣掉标题栏与上下外边距
    pub avail_height: f32,
}

impl ResizeDrag {
    pub fn new(
        kind: ResizeKind,
        origin: Point<Pixels>,
        state: &LayoutState,
        avail_width: f32,
        avail_height: f32,
    ) -> Self {
        Self {
            kind,
            origin,
            start: state.clone(),
            avail_width,
            avail_height,
        }
    }

    /// 按当前指针位置算出新的尺寸状态，结果已夹紧到 [`pane`] 的上下限。
    pub fn apply(&self, position: Point<Pixels>) -> LayoutState {
        let dx = f32::from(position.x - self.origin.x);
        let dy = f32::from(position.y - self.origin.y);
        let mut next = self.start.clone();

        match self.kind {
            ResizeKind::Side => {
                // 侧栏与左栏此消彼长，中间栏和其它栏完全不动
                let d = dx
                    .min(self.start.left_w - pane::LEFT_MIN)
                    .max(pane::SIDE_MIN - self.start.side_w);
                next.side_w = self.start.side_w + d;
                next.left_w = self.start.left_w - d;
            }
            ResizeKind::Left | ResizeKind::Right => {
                // 只改被拖动的这一栏，差额由中间栏吸收
                let (start, min, sign) = match self.kind {
                    ResizeKind::Left => (self.start.left_w, pane::LEFT_MIN, 1.0),
                    _ => (self.start.right_w, pane::RIGHT_MIN, -1.0),
                };
                let total =
                    self.start.side_width() + self.start.left_w + self.start.right_width();
                let others = total - start;
                let max = (self.avail_width - others - pane::MID_MIN).max(min);
                let raw = start + sign * dx;
                let value = raw.clamp(min, max);
                match self.kind {
                    ResizeKind::Left => next.left_w = value,
                    _ => next.right_w = value,
                }
            }
            ResizeKind::Send => {
                let max = (self.avail_height - pane::LOG_MIN_H).max(pane::SEND_MIN_H);
                next.send_height = (self.start.send_height - dy).clamp(pane::SEND_MIN_H, max);
            }
            ResizeKind::Preset => {
                let height = self.avail_height.max(1.0);
                let lo = (pane::PRESET_MIN_H / height).min(0.95);
                let hi = (1.0 - lo).max(lo);
                next.preset_ratio = (self.start.preset_ratio + dy / height).clamp(lo, hi);
            }
        }

        next
    }
}

// ── 集成入口 ────────────────────────────────────────────────────────────

/// 非会话页：占据中栏位置的内容页（目前只有设置页）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContentPage {
    Config,
}

/// 布局宿主：外壳实现它，布局骨架通过它读写尺寸、驱动拖拽与取各区域内容。
pub trait LayoutHost: Sized + 'static {
    /// 当前尺寸状态。
    fn layout(&self) -> &LayoutState;

    /// 正在拖动的分界线；没有拖动时返回 `None`。
    fn resizing_kind(&self) -> Option<ResizeKind>;

    /// 当前是否显示整页内容（设置页）；`Some` 时只渲染侧栏 + 内容区。
    fn content_page(&self) -> Option<ContentPage> {
        None
    }

    /// 整页内容。
    fn page_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("内容页", cx)
    }

    /// 分界线按下：记下拖动现场。
    fn begin_resize(
        &mut self,
        kind: ResizeKind,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    /// 指针移动：按位移量重算尺寸（只改本地状态，不写配置）。
    fn update_resize(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>);

    /// 松手：结束拖动并回写配置。
    fn end_resize(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// 折叠 / 展开侧栏。
    fn toggle_side(&mut self, cx: &mut Context<Self>);

    /// 折叠 / 展开右栏。
    fn toggle_right(&mut self, cx: &mut Context<Self>);

    // ── 各区域内容：后续代理覆盖这些方法即可填充真实视图 ──────────────

    /// 侧栏：会话列表。
    fn sidebar_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("会话列表", cx)
    }

    /// 左栏：连接参数。
    fn left_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("连接参数", cx)
    }

    /// 中间栏上部：日志区。
    fn log_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("日志区", cx)
    }

    /// 中间栏下部：发送区。
    fn send_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("发送区", cx)
    }

    /// 右栏上部：发送预设。
    fn preset_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("发送预设", cx)
    }

    /// 右栏下部：历史发送。
    fn history_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        placeholder("历史发送", cx)
    }
}

/// 占位区域：后续代理用真实视图替换前，各栏先渲染这个。
pub fn placeholder(title: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(theme.border)
        .rounded(px(6.))
        .bg(theme.muted.opacity(0.35))
        .text_size(px(12.))
        .text_color(theme.muted_foreground)
        .child(title.to_string())
        .into_any_element()
}

// ── 渲染 ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct GutterColors {
    idle: Hsla,
    hover: Hsla,
    active: Hsla,
    handle: Hsla,
}

/// 渲染三栏骨架。标题栏之下的全部空间都归它。
pub fn render_layout<H: LayoutHost>(host: &H, cx: &mut Context<H>) -> AnyElement {
    let state = host.layout().clone();
    let resizing = host.resizing_kind();
    let gap = px(state.pane_gap.max(0.0));

    let on_side = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        this.begin_resize(ResizeKind::Side, ev.position, window, cx)
    });
    let on_left = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        this.begin_resize(ResizeKind::Left, ev.position, window, cx)
    });
    let on_right = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        this.begin_resize(ResizeKind::Right, ev.position, window, cx)
    });
    let on_send = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        this.begin_resize(ResizeKind::Send, ev.position, window, cx)
    });
    let on_preset = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        this.begin_resize(ResizeKind::Preset, ev.position, window, cx)
    });

    let theme = cx.theme();
    let colors = GutterColors {
        idle: transparent_black(),
        hover: theme.accent.opacity(0.18),
        active: theme.accent.opacity(0.32),
        handle: theme.muted_foreground.opacity(0.55),
    };

    let sidebar = host.sidebar_slot(cx);
    let side_w = px(state.side_width());

    // 整页内容（设置页）：侧栏 + 一条分界线 + 内容
    if host.content_page().is_some() {
        let page = host.page_slot(cx);
        return div()
            .id("layout")
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .p(gap)
            .overflow_hidden()
            .child(pane_column(
                "pane-side",
                side_w,
                px(pane::SIDE_MIN.min(state.side_width())),
                sidebar,
            ))
            .child(gutter(
                "gutter-side",
                ResizeKind::Side,
                !state.side_collapsed,
                resizing == Some(ResizeKind::Side),
                gap,
                colors,
                on_side,
            ))
            .child(
                div()
                    .id("pane-page")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(pane::MID_MIN))
                    .min_h_0()
                    .overflow_hidden()
                    .child(page),
            )
            .into_any_element();
    }

    let left = host.left_slot(cx);
    let log = host.log_slot(cx);
    let send = host.send_slot(cx);
    let preset = host.preset_slot(cx);
    let history = host.history_slot(cx);

    let left_w = px(state.left_w);
    let right_w = px(state.right_width());
    let send_h = px(state.send_height);


    div()
        .id("layout")
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .p(gap)
        .overflow_hidden()
        // 侧栏：收起时保留一条可见窄条
        .child(pane_column(
            "pane-side",
            side_w,
            px(pane::SIDE_MIN.min(state.side_width())),
            sidebar,
        ))
        .child(gutter(
            "gutter-side",
            ResizeKind::Side,
            !state.side_collapsed,
            resizing == Some(ResizeKind::Side),
            gap,
            colors,
            on_side,
        ))
        // 左栏
        .child(pane_column(
            "pane-left",
            left_w,
            px(pane::LEFT_MIN),
            left,
        ))
        .child(gutter(
            "gutter-left",
            ResizeKind::Left,
            true,
            resizing == Some(ResizeKind::Left),
            gap,
            colors,
            on_left,
        ))
        // 中间栏：日志区 + 发送区
        .child(
            div()
                .id("pane-mid")
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(pane::MID_MIN))
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .id("pane-log")
                        .flex_1()
                        .min_h(px(pane::LOG_MIN_H))
                        .overflow_hidden()
                        .child(log),
                )
                .child(gutter(
                    "gutter-send",
                    ResizeKind::Send,
                    true,
                    resizing == Some(ResizeKind::Send),
                    gap,
                    colors,
                    on_send,
                ))
                .child(
                    div()
                        .id("pane-send")
                        .h(send_h)
                        .flex_shrink_0()
                        .min_h(px(pane::SEND_MIN_H))
                        .overflow_hidden()
                        .child(send),
                ),
        )
        // 右栏：预设 + 历史；收起时整块不渲染
        .child(gutter(
            "gutter-right",
            ResizeKind::Right,
            !state.right_collapsed,
            resizing == Some(ResizeKind::Right),
            if state.right_collapsed { px(0.) } else { gap },
            colors,
            on_right,
        ))
        .when(!state.right_collapsed, |this| {
            this.child(
                div()
                    .id("pane-right")
                    .flex()
                    .flex_col()
                    .w(right_w)
                    .flex_basis(right_w)
                    .flex_grow_0()
                    .flex_shrink_1()
                    .min_w(px(pane::RIGHT_MIN))
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("pane-preset")
                            .flex_grow(state.preset_ratio.clamp(0.05, 0.95))
                            .flex_shrink_1()
                            .flex_basis(px(0.))
                            .min_h(px(pane::PRESET_MIN_H))
                            .overflow_hidden()
                            .child(preset),
                    )
                    .child(gutter(
                        "gutter-preset",
                        ResizeKind::Preset,
                        true,
                        resizing == Some(ResizeKind::Preset),
                        gap,
                        colors,
                        on_preset,
                    ))
                    .child(
                        div()
                            .id("pane-history")
                            .flex_grow((1.0 - state.preset_ratio).clamp(0.05, 0.95))
                            .flex_shrink_1()
                            .flex_basis(px(0.))
                            .min_h(px(pane::PRESET_MIN_H))
                            .overflow_hidden()
                            .child(history),
                    ),
            )
        })
        .into_any_element()
}

/// 固定宽度的一栏：宽度可被 flex 压缩，但不低于下限。
fn pane_column(
    id: &'static str,
    width: Pixels,
    min_width: Pixels,
    content: AnyElement,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_col()
        .w(width)
        .flex_basis(width)
        .flex_grow_0()
        .flex_shrink_1()
        .min_w(min_width)
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(content)
}

/// 一条分界线：中间一个短握把，悬停 / 拖动时整条变成强调色。
fn gutter<F>(
    id: &'static str,
    kind: ResizeKind,
    enabled: bool,
    active: bool,
    size: Pixels,
    colors: GutterColors,
    on_down: F,
) -> impl IntoElement
where
    F: Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
{
    let base = div()
        .id(id)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();

    let sized = if kind.is_vertical() {
        base.h(size).w_full()
    } else {
        base.w(size).h_full()
    };

    let handle = if kind.is_vertical() {
        div().w(px(40.)).h(px(3.)).rounded(px(2.)).bg(colors.handle)
    } else {
        div().w(px(3.)).h(px(40.)).rounded(px(2.)).bg(colors.handle)
    };

    sized
        .bg(if active { colors.active } else { colors.idle })
        .when(enabled, |this| {
            this.cursor(kind.cursor())
                .hover(|style| style.bg(colors.hover))
                .on_mouse_down(MouseButton::Left, on_down)
                .child(handle)
        })
}
