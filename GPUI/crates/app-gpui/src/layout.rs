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

use serialtools_core::types::{pane, Settings};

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
    /// 收起 / 展开动画中的实际渲染宽度（`None` = 与配置一致）。
    /// 只影响渲染，不写回配置。
    pub side_visual: Option<f32>,
    pub right_visual: Option<f32>,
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
            side_visual: None,
            right_visual: None,
        }
    }

    /// 实际渲染的侧栏宽度：收起时是可见窄条。
    pub fn side_width(&self) -> f32 {
        if let Some(width) = self.side_visual {
            return width;
        }
        if self.side_collapsed {
            pane::SIDE_COLLAPSED
        } else {
            self.side_w
        }
    }

    /// 实际渲染的右栏宽度：收起时为 0（不渲染）。
    pub fn right_width(&self) -> f32 {
        if let Some(width) = self.right_visual {
            return width;
        }
        if self.right_collapsed {
            pane::RIGHT_COLLAPSED
        } else {
            self.right_w
        }
    }

    /// 右栏此刻是否还需要渲染：收起动画尚未结束时继续画，避免硬切。
    pub fn right_visible(&self) -> bool {
        !self.right_collapsed || self.right_visual.is_some()
    }

    pub fn toggle_side(&mut self) {
        self.side_collapsed = !self.side_collapsed;
    }

    pub fn toggle_right(&mut self) {
        self.right_collapsed = !self.right_collapsed;
    }

    /// 发送区分隔条双击：恢复 Tauri2 的默认高度。
    pub fn reset_send_height(&mut self) {
        self.send_height = 170.0;
    }

    /// 预设 / 历史分隔条双击：恢复默认占比。
    pub fn reset_preset_ratio(&mut self) {
        self.preset_ratio = 0.55;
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
    /// 是否已越过拖动阈值。未越过时仍按普通点击处理，不显示拖动遮罩，
    /// 否则第一次点击后的遮罩会抢走第二次按下，双击复位永远无法触发。
    pub active: bool,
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
            active: false,
            avail_width,
            avail_height,
        }
    }

    /// 3px 内的移动仍视为点击，避免双击复位前的轻微抖动进入拖动。
    pub fn exceeds_threshold(&self, position: Point<Pixels>) -> bool {
        let dx = f32::from(position.x - self.origin.x);
        let dy = f32::from(position.y - self.origin.y);
        dx * dx + dy * dy > 9.0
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
                let total = self.start.side_width() + self.start.left_w + self.start.right_width();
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

/// 非会话页：占据中栏位置的内容页（设置页 / 历史日志页）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContentPage {
    Config,
    History,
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

    /// 指针移动：超过点击阈值后按位移量重算尺寸（只改本地状态，不写配置）。
    /// 返回本次是否已进入实际拖动，供窗口级事件决定是否阻止默认行为。
    fn update_resize(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;

    /// 松手：结束拖动并回写配置。
    fn end_resize(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// 双击分隔条：恢复默认尺寸并立即持久化。
    fn reset_resize(&mut self, kind: ResizeKind, cx: &mut Context<Self>);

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
    handle: Hsla,
}

/// 分隔条按下：双击在 `mouse-down` 阶段直接复位，不能等 `click`。
///
/// 第一次按下后会建立待判定拖动；若等 `click` 才处理双击，第二次按下前出现的
/// 拖动遮罩会改变事件命中目标，导致双击无法成立。
fn on_gutter_down<H: LayoutHost>(
    host: &mut H,
    kind: ResizeKind,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<H>,
) {
    if gutter_double_click_resets(kind, event.click_count) {
        host.reset_resize(kind, cx);
        return;
    }
    host.begin_resize(kind, event.position, window, cx);
}

/// 只有参照实现支持双击复位的两条纵向分隔条响应双击。
pub(crate) fn gutter_double_click_resets(kind: ResizeKind, click_count: usize) -> bool {
    click_count >= 2 && matches!(kind, ResizeKind::Send | ResizeKind::Preset)
}

/// 渲染三栏骨架。标题栏之下的全部空间都归它。
pub fn render_layout<H: LayoutHost>(host: &H, cx: &mut Context<H>) -> AnyElement {
    let state = host.layout().clone();
    let resizing = host.resizing_kind();
    let gap = px(state.pane_gap.max(0.0));

    let on_side = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        on_gutter_down(this, ResizeKind::Side, ev, window, cx)
    });
    let on_left = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        on_gutter_down(this, ResizeKind::Left, ev, window, cx)
    });
    let on_right = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        on_gutter_down(this, ResizeKind::Right, ev, window, cx)
    });
    let on_send = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        on_gutter_down(this, ResizeKind::Send, ev, window, cx)
    });
    let on_preset = cx.listener(|this, ev: &MouseDownEvent, window, cx| {
        on_gutter_down(this, ResizeKind::Preset, ev, window, cx)
    });

    let theme = cx.theme();
    let colors = GutterColors {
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
    // 右栏收起 / 展开进度：0 = 完全收起，1 = 完全展开。
    // 动画期间用它同时插值分界线宽度与整块不透明度（对齐 Tauri2 的 CSS transition）。
    let right_ratio = state
        .right_visual
        .map(|width| (width / state.right_w.max(1.0)).clamp(0.0, 1.0))
        .unwrap_or(if state.right_collapsed { 0.0 } else { 1.0 });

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
        .child(pane_column("pane-left", left_w, px(pane::LEFT_MIN), left))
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
        // 右栏：预设 + 历史；收起时整块不渲染（收起动画期间继续按动画宽度渲染）
        .child(gutter(
            "gutter-right",
            ResizeKind::Right,
            !state.right_collapsed,
            resizing == Some(ResizeKind::Right),
            px(state.pane_gap.max(0.0) * right_ratio),
            colors,
            on_right,
        ))
        .when(state.right_visible(), |this| {
            this.child(
                div()
                    .id("pane-right")
                    .flex()
                    .flex_col()
                    .w(right_w)
                    .flex_basis(right_w)
                    .flex_grow_0()
                    .flex_shrink_1()
                    .min_w(if state.right_visual.is_some() {
                        px(0.)
                    } else {
                        px(pane::RIGHT_MIN)
                    })
                    // 与 Tauri2 的 `opacity 0.18s` 相同：收起 / 展开时整块淡出淡入
                    .opacity(right_ratio)
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("pane-preset")
                            // 必须是 flex 列：GPUI 的 div 默认是 block 布局，
                            // 块布局下卡片的 flex_1 不生效，卡片只会按内容撑高、填不满这一格
                            .flex()
                            .flex_col()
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
                            // 同上：flex 列才能让历史卡填满这一格
                            .flex()
                            .flex_col()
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

/// 一条分界线：居中三个小圆点（竖向分隔条竖排、横向分隔条横排）。
///
/// 纯静态握把：不做悬停变色、拖动高亮或展开动画，只保留拖拽改尺寸的功能。
fn gutter<F>(
    id: &'static str,
    kind: ResizeKind,
    enabled: bool,
    _active: bool,
    size: Pixels,
    colors: GutterColors,
    on_down: F,
) -> AnyElement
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

    // 三个 3px 圆点、点距 2px：竖向分隔条竖排，横向分隔条横排
    let dot = || {
        div()
            .w(px(3.))
            .h(px(3.))
            .rounded(px(1.5))
            .bg(colors.handle)
    };
    let handle = if kind.is_vertical() {
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(dot())
            .child(dot())
            .child(dot())
    } else {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .child(dot())
            .child(dot())
            .child(dot())
    };

    sized
        .when(enabled, |this| {
            this.cursor(kind.cursor())
                .on_mouse_down(MouseButton::Left, on_down)
                .child(handle)
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{gutter_double_click_resets, LayoutState, ResizeDrag, ResizeKind};
    use gpui_kit::{point, px};
    use serialtools_core::types::{pane, Settings};

    #[test]
    fn splitter_double_click_restores_reference_defaults() {
        let mut layout = LayoutState::from_settings(&Settings::default());
        layout.send_height = 321.0;
        layout.preset_ratio = 0.8;
        layout.reset_send_height();
        layout.reset_preset_ratio();
        assert_eq!(layout.send_height, 170.0);
        assert_eq!(layout.preset_ratio, 0.55);
        assert!(layout.send_height >= pane::SEND_MIN_H);
        assert!(layout.preset_ratio > 0.0 && layout.preset_ratio < 1.0);
    }

    #[test]
    fn only_vertical_splitters_reset_on_double_click() {
        assert!(!gutter_double_click_resets(ResizeKind::Send, 1));
        assert!(gutter_double_click_resets(ResizeKind::Send, 2));
        assert!(gutter_double_click_resets(ResizeKind::Preset, 3));
        assert!(!gutter_double_click_resets(ResizeKind::Side, 2));
        assert!(!gutter_double_click_resets(ResizeKind::Left, 2));
        assert!(!gutter_double_click_resets(ResizeKind::Right, 2));
    }

    #[test]
    fn small_pointer_jitter_stays_a_click_and_large_move_starts_resize() {
        let state = LayoutState::from_settings(&Settings::default());
        let origin = point(px(300.0), px(400.0));
        let drag = ResizeDrag::new(ResizeKind::Send, origin, &state, 1000.0, 700.0);

        assert!(!drag.exceeds_threshold(point(px(302.0), px(401.0))));
        assert!(drag.exceeds_threshold(point(px(304.0), px(400.0))));
        assert!(drag.exceeds_threshold(point(px(300.0), px(404.0))));
    }

    #[test]
    fn visual_width_overrides_config_while_animating() {
        let mut layout = LayoutState::from_settings(&Settings::default());
        layout.side_collapsed = true;
        assert_eq!(layout.side_width(), pane::SIDE_COLLAPSED);
        // 动画中的宽度优先于折叠后的固定窄条
        layout.side_visual = Some(120.0);
        assert_eq!(layout.side_width(), 120.0);

        layout.right_collapsed = true;
        assert_eq!(layout.right_width(), pane::RIGHT_COLLAPSED);
        assert!(!layout.right_visible(), "收起完成后右栏不再渲染");
        // 收起动画期间继续渲染，避免硬切
        layout.right_visual = Some(80.0);
        assert_eq!(layout.right_width(), 80.0);
        assert!(layout.right_visible());
    }
}
