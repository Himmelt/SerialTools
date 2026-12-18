//! 卡片容器：对应 `app.css` 的 `.card`。
//!
//! 底色 `--panel`、圆角 `--radius`、内边距 8px、行距 `--row-gap`；
//! 描边与阴影分别由密度的 `card_border` / `card_shadow` 决定
//! （CSS 里是 `--card-border` 与 `html[data-shadow="off"]`）。
//!
//! 卡片只有一种：左上角放一个标题（`widgets::card_title`），标题下的内容
//! 由卡片自己不管；侧栏与右栏也是同一种卡片，只是内部结构不同。

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::DesignTheme as _;

/// 卡片默认内边距（`.card { padding: var(--card-pad) }`，Tauri2 同名令牌）。
///
/// 两端必须一致：卡片只有一种，内边距统一 8px。
pub const CARD_PADDING: f32 = 8.0;

/// 统一样式的卡片容器。
///
/// 卡片只有一种：内边距固定 8px，外框、圆角、阴影统一；
/// 标题用 `widgets::card_title` 放在左上角，标题下的内容由卡片不管。
#[derive(IntoElement)]
pub struct Card {
    grow: bool,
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
            children: Vec::new(),
        }
    }

    /// 占满剩余空间（`.card.grow`）。
    pub fn grow(mut self) -> Self {
        self.grow = true;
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

        div()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .bg(theme.colors.panel)
            .rounded(theme.metrics.radius)
            .p(px(CARD_PADDING))
            .gap(theme.metrics.row_gap)
            // 描边始终占 1px：关闭时画透明边框，与 Tauri2 的
            // `--card-border: 1px solid transparent` 一致（内容不会差 1px）
            .border_1()
            .border_color(if theme.metrics.card_border {
                theme.colors.hairline
            } else {
                Hsla::transparent_black()
            })
            .when(theme.metrics.card_shadow, |this| {
                this.shadow(theme.card_shadows())
            })
            .when(self.grow, |this| this.flex_1())
            // 非 grow 卡片按内容撑高，不参与纵向压缩：左栏的连接 / 接收卡在窗口变矮时
            // 应整列滚动，而不是把卡片压扁、内容（如「打开连接」）溢出到下一张卡上
            // （左栏只有最后一张「发送」卡是 grow 的，它负责吃掉剩余空间）
            .when(!self.grow, |this| this.flex_none())
            .children(self.children)
    }
}
