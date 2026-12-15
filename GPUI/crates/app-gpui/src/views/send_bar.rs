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
    // 快捷键可在设置页改，提示文案跟着当前绑定走（为空则只留动作名）
    let shortcuts = &app.settings().shortcuts;
    let send_combo = shortcuts
        .get(&serialtools_core::types::ShortcutId::Send)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let pause_combo = shortcuts
        .get(&serialtools_core::types::ShortcutId::TogglePause)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let m_send = model.clone();
    let m_pause = model.clone();

    div()
        .id("send-bar")
        .flex()
        .flex_col()
        .h_full()
        .gap(px(6.))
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
                .gap(px(10.))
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
                .when(!send_combo.is_empty(), |this| {
                    this.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.colors.dim_2)
                            .child(format!("{send_combo} 发送")),
                    )
                })
                .child(
                    StButton::new("send-pause")
                        .ghost()
                        .label(if paused { "继续" } else { "暂停" })
                        .hint(if pause_combo.is_empty() {
                            "暂停 / 继续显示（数据仍会接收）".to_string()
                        } else {
                            format!("暂停 / 继续显示（{pause_combo}）；数据仍会接收")
                        })
                        .on_click(move |_, _, cx| {
                            m_pause.update(cx, |m, cx| m.toggle_pause(cx));
                        }),
                )
                .child(
                    StButton::new("send-go")
                        .primary()
                        .label("发送")
                        .hint(if send_combo.is_empty() {
                            "发送".to_string()
                        } else {
                            format!("发送（{send_combo}）")
                        })
                        .on_click(move |_, _, cx| {
                            m_send.update(cx, |m, cx| m.send_draft(cx));
                        }),
                ),
        )
        .into_any_element()
}
