//! 中间栏下部：发送区（多行输入 + 收发计数 + 发送按钮）。
//!
//! 行为参照 `Tauri2/ui-react/src/components/LogPanel.tsx` 的 `.sendbar`：
//! - 多行输入直接用 gpui-component 的 `Textarea`，中文输入法由它处理；
//! - `Ctrl+Enter` 发送由外壳在捕获阶段拦下，避免多行框先插入换行；
//! - 底部显示该会话累计 RX / TX 字节数。

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::{mono_textarea, StButton};
use crate::model::AppModel;
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;

/// 渲染发送区。
pub fn render_send_bar(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let id = session.id.clone();
    let (rx, tx) = app.io_stats(&id, cx);
    let paused = session.recv.paused;
    let pending = if paused { app.pending_count(&id) } else { 0 };

    let m_send = model.clone();
    let m_pause = model.clone();

    div()
        .id("send-bar")
        .flex()
        .flex_col()
        .h_full()
        .gap(px(6.))
        .p(px(8.))
        .bg(theme.colors.panel)
        .rounded(theme.metrics.radius)
        .when(theme.metrics.card_border, |this| {
            this.border_1().border_color(theme.colors.hairline)
        })
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .child(mono_textarea(&inputs.draft, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.5))
                        .text_color(theme.colors.dim_2)
                        .child("RX")
                        .child(
                            div()
                                .text_color(theme.colors.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(rx.to_string()),
                        )
                        .child("·")
                        .child("TX")
                        .child(
                            div()
                                .text_color(theme.colors.text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tx.to_string()),
                        ),
                )
                .when(paused, |this| {
                    this.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.colors.warn)
                            .child(if pending > 0 {
                                format!("已暂停 · {pending} 条待显示")
                            } else {
                                "已暂停".to_string()
                            }),
                    )
                })
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.colors.dim_2)
                        .child("Ctrl+Enter 发送"),
                )
                .child(
                    div()
                        .id("send-pause")
                        .h(px(24.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(theme.metrics.radius_ctl)
                        .text_size(px(12.))
                        .text_color(theme.colors.dim)
                        .cursor(CursorStyle::PointingHand)
                        .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
                        .on_click(move |_, _, cx| {
                            m_pause.update(cx, |m, cx| m.toggle_pause(cx));
                        })
                        .child(if paused { "继续" } else { "暂停" }),
                )
                .child(
                    StButton::new("send-go")
                        .primary()
                        .label("发送")
                        .on_click(move |_, _, cx| {
                            m_send.update(cx, |m, cx| m.send_draft(cx));
                        }),
                ),
        )
        .into_any_element()
}
