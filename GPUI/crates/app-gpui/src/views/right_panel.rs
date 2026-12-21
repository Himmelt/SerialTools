//! 右栏：发送预设与历史发送。
//!
//! 行为参照 `Tauri2/ui-react/src/components/RightPanel.tsx`：
//! - 预设与历史都挂在**当前会话**上，随会话一起持久化；
//! - 预设可勾选后一键批量发送；每条都能「发送一次」或「循环」；
//! - 双击任意条目把内容填充到发送框；
//! - 历史自动去重，最多保留 20 条。

use std::rc::Rc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{HistoryItem, Preset, SendItem};

use crate::components::{switch_row, text_input, ButtonKind, Card, HintExt, StButton};
use crate::model::AppModel;
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;
use crate::views::util;
use crate::views::widgets;

/// 渲染「发送预设」卡片。
pub fn render_presets(model: &Entity<AppModel>, _inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let sid = session.id.clone();
    let presets = session.presets.clone();
    let checked_count = presets.iter().filter(|p| p.checked).count();
    let total = presets.len();

    let m_toggle_form = model.clone();
    let m_send_all = model.clone();

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .child(widgets::card_title("发送预设", cx))
        // 卡片右上角只留一个「新增」图标按钮，说明走悬浮气泡
        .child(
            widgets::icon_button(
                "preset-add",
                crate::icons::add(16.),
                false,
                false,
                cx,
                move |_, _, cx| {
                    m_toggle_form.update(cx, |m, cx| m.open_preset_form(cx));
                },
            )
            .hint("新增预设"),
        );

    let mut list = div().id("preset-list").flex().flex_col().gap(px(4.));

    if presets.is_empty() {
        list = list.child(
            div()
                .py(px(12.))
                .text_center()
                .text_size(px(11.5))
                .text_color(theme.colors.dim_2)
                .child("暂无预设，点右上角的「＋」添加"),
        );
    }

    for p in &presets {
        list = list.child(preset_row(model, &sid, p, cx));
    }

    Card::new()
        .grow()
        // 标准卡片头：标题在左上角，操作在右上角
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .flex_none()
                .child(header),
        )
        .child(
            // 内容区：内边距由卡片统一给，这里不再自己加
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(8.))
                .child(
                    div()
                        .id("preset-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .child(list),
                )
                .child(
                    StButton::new("preset-send-all")
                        .primary()
                        .wide()
                        .label("一键发送勾选项")
                        .hint("发送所有已勾选的预设")
                        .on_click(move |_, _, cx| {
                            m_send_all.update(cx, |m, cx| m.send_checked_presets(cx));
                        }),
                )
                .child(widgets::hint(
                    &format!("已勾选 {checked_count} / {total} 条 · 双击填充到发送窗口"),
                    cx,
                )),
        )
        .into_any_element()
}

/// 「新增 / 编辑预设」弹窗：名称 / 内容 / 按十六进制发送（对应 Tauri2 的预设弹窗）。
///
/// 预设卡右上角只留一个「＋」图标按钮，条目里的铅笔按钮打开同一个界面（编辑态）。
pub fn preset_dialog(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let form = model.read(cx).preset_form.clone();
    let hex = form.hex;
    let editing = form.editing.is_some();
    let m_cancel = model.clone();
    let m_hex = model.clone();

    let name_state = inputs.preset_name.clone();
    let text_state = inputs.preset_text.clone();
    let m_add = model.clone();
    // 预设表单的标签最长 2 字
    let lbl = widgets::label_width(&["名称", "内容"]);

    div()
        .id("preset-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.colors.overlay)
        .occlude()
        .child(
            div()
                .id("preset-dialog")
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
                        .child(if editing {
                            "编辑预设"
                        } else {
                            "新增预设"
                        }),
                )
                .child(
                    div().text_size(px(12.)).text_color(theme.colors.dim).child(
                        "内容为要发送的文本或十六进制字节串；名称留空时取内容前 16 个字符。",
                    ),
                )
                .child(widgets::field_row(
                    "名称",
                    lbl,
                    cx,
                    text_input(&inputs.preset_name, cx),
                ))
                .child(widgets::field_row(
                    "内容",
                    lbl,
                    cx,
                    text_input(&inputs.preset_text, cx),
                ))
                .child(switch_row(
                    "preset-form-hex",
                    "按十六进制发送",
                    hex,
                    cx,
                    move |v, _, cx| {
                        m_hex.update(cx, |m, cx| m.set_preset_form_hex(v, cx));
                    },
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(2.))
                        .child(
                            StButton::new("preset-form-cancel")
                                .ghost()
                                .label("取消")
                                .on_click(move |_, _, cx| {
                                    m_cancel.update(cx, |m, cx| m.close_preset_form(cx));
                                }),
                        )
                        .child(
                            StButton::new("preset-form-add")
                                .primary()
                                .label(if editing { "保存" } else { "添加" })
                                .on_click(move |_, window, cx| {
                                    submit_preset_form(
                                        &m_add,
                                        &name_state,
                                        &text_state,
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                ),
        )
        .into_any_element()
}

/// 预设弹窗「添加 / 保存」与内容框 Enter 的共同提交路径。
pub fn submit_preset_form(
    model: &Entity<AppModel>,
    name_state: &Entity<gpui_kit::component::input::InputState>,
    text_state: &Entity<gpui_kit::component::input::InputState>,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) {
    let name = name_state.read(cx).value().to_string();
    let text = text_state.read(cx).value().to_string();
    let hex = model.read(cx).preset_form.hex;
    if text.trim().is_empty() {
        model.update(cx, |m, cx| m.toast("预设内容不能为空", cx));
        return;
    }
    model.update(cx, |m, cx| m.save_preset(name, text, hex, cx));
    name_state.update(cx, |state, cx| state.set_value("", window, cx));
    text_state.update(cx, |state, cx| state.set_value("", window, cx));
}

fn preset_row(model: &Entity<AppModel>, sid: &str, p: &Preset, cx: &App) -> AnyElement {
    let theme = cx.design();
    let item = SendItem {
        name: p.name.clone(),
        text: p.text.clone(),
        hex: p.hex,
        eol: p.eol.clone(),
    };
    let looping = model.read(cx).is_looping(sid, &item);

    let m_check = model.clone();
    let m_fill = model.clone();
    let m_send = model.clone();
    let m_loop = model.clone();
    let m_edit = model.clone();
    let m_delete = model.clone();
    let pid = p.id.clone();
    let sid_owned = sid.to_string();
    let name = p.name.clone().unwrap_or_else(|| p.text.clone());
    let preview = if p.hex {
        p.text.clone()
    } else {
        format!("{}{}", p.text, p.eol)
    };
    let fill_item = item.clone();
    let send_item = item.clone();
    let loop_item = item.clone();
    let sid_send = sid_owned.clone();
    let sid_loop = sid_owned.clone();

    div()
        .id(ElementId::Name(format!("preset-{pid}").into()))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(7.))
        .rounded(theme.metrics.radius_sm)
        .bg(theme.colors.ctl)
        .when(looping, |this| this.bg(theme.tint_tx))
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(theme.colors.ctl_hover))
        .on_click({
            let m_fill = m_fill.clone();
            let fill_item = fill_item.clone();
            move |event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    m_fill.update(cx, |m, cx| m.fill_draft(&fill_item, cx));
                }
            }
        })
        .child(
            div()
                .id(ElementId::Name(format!("preset-check-wrap-{pid}").into()))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child({
                    let pid = pid.clone();
                    let checked = p.checked;
                    Checkbox::new(ElementId::Name(format!("preset-check-{pid}").into()))
                        .checked(checked)
                        .on_change(move |value, _, cx| {
                            let pid = pid.clone();
                            m_check.update(cx, |m, cx| m.toggle_preset_checked(&pid, *value, cx));
                        })
                }),
        )
        .child(
            // 右侧分两行：上面「HEX/TEXT 标签 + 一行内容」，下面一排图标按钮
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(badge(if p.hex { "HEX" } else { "TEXT" }, p.hex, cx))
                        .when(looping, |this| this.child(badge("循环中", true, cx)))
                        .child(
                            div()
                                .id(ElementId::Name(format!("preset-text-{pid}").into()))
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(theme.colors.text)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(preview)
                                // 名称不在这一行显示，悬浮看
                                .hint(name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            widgets::icon_button_with(
                                ElementId::Name(format!("preset-fill-{pid}").into()),
                                SharedString::from(format!("preset-fill-{pid}")),
                                crate::icons::fill(16.),
                                false,
                                false,
                                cx,
                                {
                                    let m_fill = m_fill.clone();
                                    let fill_item = fill_item.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_fill.update(cx, |m, cx| m.fill_draft(&fill_item, cx));
                                    }
                                },
                            )
                            .hint("填充到发送框"),
                        )
                        .child(
                            widgets::icon_button_with(
                                ElementId::Name(format!("preset-send-{pid}").into()),
                                SharedString::from(format!("preset-send-{pid}")),
                                crate::icons::send(16.),
                                false,
                                false,
                                cx,
                                {
                                    let m_send = m_send.clone();
                                    let send_item = send_item.clone();
                                    let sid_send = sid_send.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_send.update(cx, |m, cx| {
                                            m.send_item(&sid_send, &send_item, cx)
                                        });
                                    }
                                },
                            )
                            .hint("发送此预设"),
                        )
                        .child(
                            widgets::icon_button_with(
                                ElementId::Name(format!("preset-loop-{pid}").into()),
                                SharedString::from(format!("preset-loop-{pid}")),
                                if looping {
                                    crate::icons::stop(16.)
                                } else {
                                    crate::icons::repeat(16.)
                                },
                                looping,
                                false,
                                cx,
                                {
                                    let m_loop = m_loop.clone();
                                    let loop_item = loop_item.clone();
                                    let sid_loop = sid_loop.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_loop.update(cx, |m, cx| {
                                            m.toggle_loop(&sid_loop, &loop_item, cx)
                                        });
                                    }
                                },
                            )
                            .hint(if looping {
                                "停止循环发送"
                            } else {
                                "循环发送此预设"
                            }),
                        )
                        .child(
                            widgets::icon_button_with(
                                ElementId::Name(format!("preset-edit-{pid}").into()),
                                SharedString::from(format!("preset-edit-{pid}")),
                                crate::icons::pencil(16.),
                                false,
                                false,
                                cx,
                                {
                                    let m_edit = m_edit.clone();
                                    let pid = pid.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_edit.update(cx, |m, cx| m.open_preset_edit(&pid, cx));
                                    }
                                },
                            )
                            .hint("编辑此预设"),
                        )
                        .child(
                            widgets::icon_button_with(
                                ElementId::Name(format!("preset-del-{pid}").into()),
                                SharedString::from(format!("preset-del-{pid}")),
                                crate::icons::delete(16.),
                                false,
                                false,
                                cx,
                                {
                                    let m_delete = m_delete.clone();
                                    let pid = pid.clone();
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_delete
                                            .update(cx, |m, cx| m.request_remove_preset(&pid, cx));
                                    }
                                },
                            )
                            .hint("删除此预设"),
                        ),
                ),
        )
        .into_any_element()
}

/// 渲染「历史发送」卡片。
pub fn render_history(model: &Entity<AppModel>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let sid = session.id.clone();
    let history = session.history.clone();
    let count = history.len();

    let m_clear = model.clone();

    let mut list = div().id("history-list").flex().flex_col().gap(px(4.));

    if history.is_empty() {
        list = list.child(
            div()
                .py(px(12.))
                .text_center()
                .text_size(px(11.5))
                .text_color(theme.colors.dim_2)
                .child("发送过的内容会自动出现在这里（自动去重）"),
        );
    }
    for h in &history {
        list = list.child(history_row(model, &sid, h, cx));
    }

    Card::new()
        .grow()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .flex_none()
                .child(widgets::card_title("历史发送", cx))
                .child(widgets::text_button(
                    "history-clear",
                    "清空历史",
                    cx,
                    move |_, _, cx| {
                        m_clear.update(cx, |m, cx| m.clear_history(cx));
                    },
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(8.))
                .child(
                    div()
                        .id("history-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .child(list),
                )
                .child(widgets::hint(
                    &format!("最近 {count} / 20 条 · 双击填充到发送窗口"),
                    cx,
                )),
        )
        .into_any_element()
}

fn history_row(model: &Entity<AppModel>, sid: &str, h: &HistoryItem, cx: &App) -> AnyElement {
    let theme = cx.design();
    let item = SendItem {
        name: h.name.clone(),
        text: h.text.clone(),
        hex: h.hex,
        eol: h.eol.clone(),
    };
    let looping = model.read(cx).is_looping(sid, &item);
    let m_fill = model.clone();
    let m_send = model.clone();
    let m_loop = model.clone();
    let key = h.key.clone();
    let sid_owned = sid.to_string();
    let name = h
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| h.text.clone());
    let time = util::fmt_clock(h.ts, 0);
    let fill_item = item.clone();
    let send_item = item.clone();
    let loop_item = item.clone();
    let sid_send = sid_owned.clone();
    let sid_loop = sid_owned.clone();

    div()
        .id(ElementId::Name(format!("history-{key}").into()))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(7.))
        .rounded(theme.metrics.radius_sm)
        .bg(theme.colors.ctl)
        .when(looping, |this| this.bg(theme.tint_tx))
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(theme.colors.ctl_hover))
        .on_click({
            let m_fill = m_fill.clone();
            let fill_item = fill_item.clone();
            move |event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    m_fill.update(cx, |m, cx| m.fill_draft(&fill_item, cx));
                }
            }
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.colors.text)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(name.clone()),
                        )
                        .child(badge(if h.hex { "HEX" } else { "TEXT" }, h.hex, cx))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.colors.dim_2)
                                .child(time),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.colors.dim_2)
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(if h.hex {
                            h.text.clone()
                        } else {
                            format!("{}{}", h.text, h.eol)
                        }),
                ),
        )
        .child(
            StButton::new(ElementId::Name(format!("history-fill-{key}").into()))
                .small()
                .kind(ButtonKind::Ghost)
                .label("填")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    m_fill.update(cx, |m, cx| m.fill_draft(&fill_item, cx));
                }),
        )
        .child(
            StButton::new(ElementId::Name(format!("history-send-{key}").into()))
                .small()
                .label("发送")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    m_send.update(cx, |m, cx| m.send_item(&sid_send, &send_item, cx));
                }),
        )
        .child(
            StButton::new(ElementId::Name(format!("history-loop-{key}").into()))
                .small()
                .kind(if looping {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                })
                .label(if looping { "停止" } else { "循环" })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    m_loop.update(cx, |m, cx| m.toggle_loop(&sid_loop, &loop_item, cx));
                }),
        )
        .into_any_element()
}

fn badge(text: &str, hex: bool, cx: &App) -> Div {
    let theme = cx.design();
    div()
        .flex_none()
        .px(px(4.))
        .h(px(14.))
        .flex()
        .items_center()
        .rounded(px(3.))
        .text_size(px(9.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if hex { theme.accent } else { theme.colors.dim })
        .bg(theme.colors.ctl)
        .child(text.to_string())
}
