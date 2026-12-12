//! 按钮：统一高度 / 圆角 / 配色。
//!
//! 对应 `app.css` 的 `.btn` / `.btn.sm` / `.btn.primary` / `.btn.ghost` / `.btn.danger`：
//! - 高度取 `--ctl-h`（小号固定 26px），左右内边距 12px / 9px；
//! - 圆角取 `--radius-ctl`，`pill_buttons` 打开时为胶囊；
//! - 无描边（CSS `border: 0`），底色与文字色全部来自主题。

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon, Selectable as _};
use gpui_kit::*;

use crate::theme::{AppTheme, DesignTheme as _, font};

/// 按钮语义。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonKind {
    /// `.btn`：控件底色 + 正文色
    #[default]
    Default,
    /// `.btn.primary`：强调色底
    Primary,
    /// `.btn.ghost`：透明底，悬停才出色
    Ghost,
    /// `.btn.danger`：危险色底
    Danger,
    /// 警告色底
    Warning,
    /// 成功色底
    Success,
}

/// 统一样式的按钮。
///
/// ```ignore
/// StButton::new("send")
///     .primary()
///     .label("发送")
///     .on_click(|_, window, cx| { /* … */ })
/// ```
#[derive(IntoElement)]
pub struct StButton {
    inner: Button,
    label: Option<SharedString>,
    kind: ButtonKind,
    small: bool,
    wide: bool,
}

impl StButton {
    /// 新建按钮。`id` 必须在一屏内唯一。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            inner: Button::new(id),
            label: None,
            kind: ButtonKind::Default,
            small: false,
            wide: false,
        }
    }

    /// 指定语义。
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(ButtonKind::Primary)
    }

    pub fn ghost(self) -> Self {
        self.kind(ButtonKind::Ghost)
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn warning(self) -> Self {
        self.kind(ButtonKind::Warning)
    }

    pub fn success(self) -> Self {
        self.kind(ButtonKind::Success)
    }

    /// 小号按钮（`.btn.sm`）。
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// 撑满可用宽度（`.btn.wide`）。
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// 文字标签。不设标签且设了图标时按图标按钮渲染（正方形）。
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 前置图标。
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.inner = self.inner.icon(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.inner = self.inner.disabled(disabled);
        self
    }

    /// 选中态（工具栏开关类按钮）。
    pub fn selected(mut self, selected: bool) -> Self {
        self.inner = self.inner.selected(selected);
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.inner = self.inner.loading(loading);
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.inner = self.inner.tooltip(tooltip);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.inner = self.inner.on_click(handler);
        self
    }
}

impl RenderOnce for StButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.design();
        let metrics = theme.metrics;
        let height = if self.small {
            metrics.small_ctl_h()
        } else {
            metrics.ctl_h
        };
        let text_size = if self.small {
            px(font::SMALL_SIZE)
        } else {
            px(font::SIZE)
        };
        let icon_only = self.label.is_none();

        // 实例样式在 gpui-component 的按钮里最后合并，优先级最高。
        let mut button = self
            .inner
            .rounded(ButtonRounded::Size(metrics.button_radius()))
            .border_0()
            .h(height);

        if icon_only {
            button = button.w(height).px(px(0.));
        } else {
            button = button.px(if self.small { px(9.) } else { px(12.) });
        }
        if self.wide {
            button = button.w_full();
        }

        button = match self.kind {
            ButtonKind::Default => button,
            ButtonKind::Primary => button.primary(),
            ButtonKind::Danger => button.danger(),
            ButtonKind::Warning => button.warning(),
            ButtonKind::Success => button.success(),
            ButtonKind::Ghost => button.custom(ghost_variant(theme, cx)),
        };

        if let Some(label) = self.label {
            button = button.accessibility_label(label.clone()).child(
                div()
                    .text_size(text_size)
                    .whitespace_nowrap()
                    .child(label),
            );
        }

        button
    }
}

/// `.btn.ghost`：透明底 + 次要色文字，悬停时换成悬停底色与正文色。
///
/// 不用框架的 `Ghost` 变体：它的悬停底色取 `theme.accent`（本应用里是品牌强调色），
/// 悬停会整块变紫，与 CSS 的 `--hover` 不符。
fn ghost_variant(theme: &AppTheme, cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(Hsla::transparent_black())
        .foreground(theme.colors.dim)
        .hover_foreground(theme.colors.text)
        .hover(theme.colors.hover)
        .active(theme.colors.ctl_hover)
}
