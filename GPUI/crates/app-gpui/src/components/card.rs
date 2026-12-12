//! 卡片容器：对应 `app.css` 的 `.card`。
//!
//! 底色 `--panel`、圆角 `--radius`、内边距 14px、行距 `--row-gap`；
//! 描边与阴影分别由密度的 `card_border` / `card_shadow` 决定
//! （CSS 里是 `--card-border` 与 `html[data-shadow="off"]`）。

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{AppTheme, DesignTheme as _, font};

/// 卡片默认内边距（`.card { padding: 14px }`）。
const PADDING: f32 = 14.0;

/// 统一样式的卡片容器。
#[derive(IntoElement)]
pub struct Card {
    title: Option<SharedString>,
    grow: bool,
    flush: bool,
    padding: Option<Pixels>,
    children: Vec<AnyElement>,
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

impl Card {
    pub fn new() -> Self {
        Self {
            title: None,
            grow: false,
            flush: false,
            padding: None,
            children: Vec::new(),
        }
    }

    /// 卡片标题：11px、大写、次要色（`.card-h h4`）。
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// 占满剩余空间（`.card.grow`）。
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    /// 去掉内边距（`.rcard { padding: 0 }`），内容自己排版。
    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }

    /// 覆盖内边距。
    pub fn padding(mut self, padding: impl Into<Pixels>) -> Self {
        self.padding = Some(padding.into());
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.design();
        let padding = self
            .padding
            .unwrap_or(if self.flush { px(0.) } else { px(PADDING) });

        div()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .bg(theme.colors.panel)
            .rounded(theme.metrics.radius)
            .p(padding)
            .gap(theme.metrics.row_gap)
            .when(theme.metrics.card_border, |this| {
                this.border_1().border_color(theme.colors.hairline)
            })
            .when(theme.metrics.card_shadow, |this| {
                this.shadow(theme.card_shadows())
            })
            .when(self.grow, |this| this.flex_1())
            .when_some(self.title, |this, title| {
                this.child(card_header(title, theme))
            })
            .children(self.children)
    }
}

/// 卡片标题行（`.card-h`）。
fn card_header(title: SharedString, theme: &AppTheme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .text_size(px(font::CAPTION_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.dim)
                .whitespace_nowrap()
                // CSS 的 `text-transform: uppercase` 在 GPUI 里没有对应物，直接转字符串
                .child(SharedString::from(title.to_uppercase())),
        )
}
