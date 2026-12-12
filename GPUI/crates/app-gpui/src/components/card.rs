//! 卡片容器：对应 `app.css` 的 `.card`。
//!
//! 底色 `--panel`、圆角 `--radius`、内边距 14px、行距 `--row-gap`；
//! 描边与阴影分别由密度的 `card_border` / `card_shadow` 决定
//! （CSS 里是 `--card-border` 与 `html[data-shadow="off"]`）。

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::DesignTheme as _;

/// 卡片默认内边距（`.card { padding: 14px }`）。
const PADDING: f32 = 14.0;

/// 统一样式的卡片容器。
#[derive(IntoElement)]
pub struct Card {
    grow: bool,
    flush: bool,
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
            grow: false,
            flush: false,
            children: Vec::new(),
        }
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
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.design();
        let padding = if self.flush { px(0.) } else { px(PADDING) };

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
            // 非 grow 卡片按内容撑高，不参与纵向压缩：左栏三张卡在窗口变矮时
            // 应整列滚动，而不是把卡片压扁、内容（如「打开连接」）溢出到下一张卡上
            .when(!self.grow, |this| this.flex_none())
            .children(self.children)
    }
}
