//! 右栏：发送预设与历史发送。
//!
//! 行为参照 `Tauri2/ui-react/src/components/RightPanel.tsx`：
//! - 预设与历史都挂在**当前会话**上，随会话一起持久化；
//! - 预设可勾选后一键批量发送；每条都能「发送一次」或「循环」；
//! - 双击任意条目把内容填充到发送框；
//! - 历史自动去重，最多保留 20 条。

use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::SendItem;

use crate::components::{
    mono_textarea, switch_row_cfg_end, text_input, Card, HintExt, StButton, SwitchRow,
};
use crate::model::{AppModel, DragSource};
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;
use crate::views::left_column::recv_pair_row;
use crate::views::{util, widgets};

/// 渲染「发送预设」卡片。
pub fn render_presets(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let active = app.active();
    let sid = active.map(|s| s.id.clone()).unwrap_or_default();
    let presets = active.map(|s| s.presets.clone()).unwrap_or_default();
    let no_session = sid.is_empty();
    let checked_count = presets.iter().filter(|p| p.checked).count();
    let total = presets.len();
    // 历史条目拖到这张卡上方时给个描边反馈
    let drop_over = app
        .item_drag
        .as_ref()
        .map(|d| d.moved && d.over_preset_card)
        .unwrap_or(false);

    let m_toggle_form = model.clone();
    let m_send_all = model.clone();

    let header = div()
        .flex()
        .flex_1()
        .items_center()
        .justify_between()
        .child(widgets::card_title("发送预设", cx))
        // 卡片右上角只留一个「新增」图标按钮，说明走悬浮气泡
        .child(
            widgets::icon_button(
                "preset-add",
                crate::icons::add(16.),
                false,
                no_session,
                cx,
                move |_, _, cx| {
                    m_toggle_form.update(cx, |m, cx| m.open_preset_form(cx));
                },
            )
            .hint("新增预设"),
        );

    // 每帧先清空行边界表，再由各行的 on_prepaint 填回去（父先于子）
    let rows = inputs.preset_row_bounds.clone();
    let mut list = div()
        .id("preset-list")
        .flex()
        .flex_col()
        .gap(px(4.))
        .on_prepaint(move |_, _, _| rows.borrow_mut().clear());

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
        list = list.child(item_row(
            model,
            &sid,
            RowKind::Preset {
                id: p.id.clone(),
                checked: p.checked,
            },
            p.to_send_item(),
            inputs,
            cx,
        ));
    }

    // 外层壳子记下整张卡的位置：历史条目拖到这里就算「存为预设」
    let card_bounds = inputs.preset_card_bounds.clone();
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .on_prepaint(move |bounds, _, _| card_bounds.set(bounds))
        .child(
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
                                .disabled(no_session)
                                .label("一键发送勾选项")
                                .hint("发送所有已勾选的预设")
                                .on_click(move |_, _, cx| {
                                    m_send_all.update(cx, |m, cx| m.send_checked_presets(cx));
                                }),
                        )
                        .child(widgets::hint(
                            &format!("已勾选 {checked_count} / {total} 条"),
                            cx,
                        )),
                ),
        )
        // 投放提示：盖一层描边，不改卡片本身的尺寸
        .when(drop_over, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(theme.metrics.radius)
                    .border_1()
                    .border_color(theme.accent),
            )
        })
        .into_any_element()
}

/// 「新增 / 编辑」弹窗：名称 / 内容 + 这条自己的发送设置。
///
/// 预设卡右上角只留一个「＋」图标按钮，条目里的铅笔按钮打开同一个界面（编辑态）。
/// 发送设置随条目走（HEX / 编码 / 换行符 / 结尾 / 间隔），不含「定时发送」开关。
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
    let m_use_recv = model.clone();
    // 「使用接收编码」开启时编码下拉不生效：置灰（共享标记，下拉控件自己读）
    inputs.preset_enc_locked.set(form.use_recv_encoding);
    // 两半分栏：各半按自己的标签定宽（与左栏发送卡一致）
    let name_lbl = widgets::label_width(&["名称"]);
    let content_lbl = widgets::label_width(&["内容"]);
    let enc_lbl = widgets::label_width(&["编码"]);
    let nl_lbl = widgets::label_width(&["换行符"]);
    let eol_lbl = widgets::label_width(&["结尾"]);
    let iv_lbl = widgets::label_width(&["间隔"]);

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
                        .child(if editing { "编辑" } else { "新增预设" }),
                )
                .child(
                    div().text_size(px(12.)).text_color(theme.colors.dim).child(
                        "内容为要发送的文本或十六进制字节串；名称留空时条目首行显示内容。每条自带一套发送设置，发送与循环都以它为准。",
                    ),
                )
                .child(widgets::field_row(
                    "名称",
                    name_lbl,
                    cx,
                    text_input(&inputs.preset_name, cx),
                ))
                // 三行配置：左右两半，与左栏发送卡同一套分栏
                // （开关 / 控件各自贴到本半的右端）
                .child(recv_pair_row(
                    switch_row_cfg_end(
                        SwitchRow {
                            id: "preset-form-hex".into(),
                            label: "HEX 发送".into(),
                            checked: hex,
                            disabled: false,
                            label_width: None,
                            tip: Some(
                                "发送内容按十六进制解析（如 AA 55 01 02）；HEX 发送同样在末尾追加结尾字节"
                                    .into(),
                            ),
                        },
                        cx,
                        {
                            let m_hex = m_hex.clone();
                            move |v, _, cx| {
                                m_hex.update(cx, |m, cx| m.set_preset_form_hex(v, cx));
                            }
                        },
                    ),
                    widgets::number_field("间隔", iv_lbl, &inputs.preset_loop_ms, Some("s"), cx)
                        .id("preset-form-loop-row")
                        .hint("循环发送这一条的间隔（秒，可带小数）"),
                ))
                .child(recv_pair_row(
                    switch_row_cfg_end(
                        SwitchRow {
                            id: "preset-form-use-recv".into(),
                            label: "使用接收编码".into(),
                            checked: form.use_recv_encoding,
                            disabled: false,
                            label_width: None,
                            tip: Some(
                                "开启时发送沿用接收卡的编码；关闭后改用右侧的编码".into(),
                            ),
                        },
                        cx,
                        {
                            let m_use_recv = m_use_recv.clone();
                            move |v, _, cx| {
                                m_use_recv.update(cx, |m, cx| m.set_preset_form_use_recv(v, cx));
                            }
                        },
                    ),
                    widgets::field_row("编码", enc_lbl, cx, inputs.preset_encoding.clone())
                        .id("preset-form-encoding-row")
                        .hint("这条的发送编码（关闭「使用接收编码」后生效）"),
                ))
                .child(recv_pair_row(
                    widgets::field_row("换行符", nl_lbl, cx, inputs.preset_newline.clone())
                        .id("preset-form-newline-row")
                        .hint("把内容里的换行统一成所选字节"),
                    widgets::field_row("结尾", eol_lbl, cx, inputs.preset_eol.clone())
                        .id("preset-form-eol-row")
                        .hint("发送时在内容末尾追加的字节"),
                ))
                // 内容放在配置项下方：多行、软换行、比单行输入框高
                .child(widgets::field_row(
                    "内容",
                    content_lbl,
                    cx,
                    div().h(px(120.)).child(mono_textarea(&inputs.preset_text, cx)),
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

/// 预设弹窗「添加 / 保存」按钮的提交路径。
///
/// 内容框是多行的：Enter 只换行、不提交。
pub fn submit_preset_form(
    model: &Entity<AppModel>,
    name_state: &Entity<gpui_kit::component::input::InputState>,
    text_state: &Entity<gpui_kit::component::input::TextareaState>,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) {
    let name = name_state.read(cx).value().to_string();
    let text = text_state.read(cx).value().to_string();
    if text.trim().is_empty() {
        model.update(cx, |m, cx| m.toast("预设内容不能为空", cx));
        return;
    }
    model.update(cx, |m, cx| m.save_preset(name, text, cx));
    name_state.update(cx, |state, cx| state.set_value("", window, cx));
    text_state.update(cx, |state, cx| state.set_value("", window, cx));
}

/// 条目首行文本：名称非空显示名称，否则显示内容（HEX 不带结尾，文本带上结尾）。
///
/// 预览按这条自己的「换行符」转换后再显示，和实际发送的字节一致；
/// 卡片上**只显示一行**：换行 / 制表符写成转义形式（`\r` `\n` `\t`），
/// 一行放不下由行容器省略。行内与拖动悬浮卡片共用这一条规则。
pub fn item_first_line(item: &SendItem) -> String {
    let raw = match item.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => {
            if item.hex {
                item.text.clone()
            } else {
                format!(
                    "{}{}",
                    util::apply_newline(&item.text, &item.newline),
                    item.eol
                )
            }
        }
    };
    util::inline_escape(&raw)
}

/// 一条预设 / 历史条目：左边（仅预设）勾选框，右边两行——
/// 上面「HEX/TEXT 标签 + 一行文本」，下面一排图标按钮（填充 / 发送 / 循环 / 编辑 / 删除）。
///
/// 首行文本规则：名称非空显示名称，名称为空才显示内容。发送与循环都用条目自己的设置。
fn item_row(
    model: &Entity<AppModel>,
    sid: &str,
    kind: RowKind,
    item: SendItem,
    inputs: &Rc<Inputs>,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let looping = app.is_looping(sid, &item);
    let dragging = app
        .item_drag
        .as_ref()
        .map(|d| {
            d.moved
                && match (&d.source, &kind) {
                    (DragSource::Preset { id }, RowKind::Preset { id: pid, .. }) => id == pid,
                    (DragSource::History { key }, RowKind::History { key: k }) => key == k,
                    _ => false,
                }
        })
        .unwrap_or(false);

    let (row_key, drag_source) = match &kind {
        RowKind::Preset { id, .. } => (
            format!("preset-{id}"),
            DragSource::Preset { id: id.clone() },
        ),
        RowKind::History { key } => (
            format!("history-{key}"),
            DragSource::History { key: key.clone() },
        ),
    };
    let first_line = item_first_line(&item);

    let m_drag = model.clone();
    let m_click = model.clone();
    let fill_item = item.clone();
    let send_item = item.clone();
    let loop_item = item.clone();
    let sid_send = sid.to_string();
    let sid_loop = sid.to_string();

    let mut row = div()
        .id(ElementId::Name(row_key.clone().into()))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(7.))
        .rounded(theme.metrics.radius_sm)
        .bg(theme.colors.ctl)
        .when(looping, |this| this.bg(theme.tint_tx))
        .when(dragging, |this| this.opacity(0.45))
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(theme.colors.ctl_hover))
        // 按下左键开始拖动（预设排序 / 历史拖进预设）
        .on_mouse_down(MouseButton::Left, {
            let source = drag_source.clone();
            move |ev, _, cx| {
                m_drag.update(cx, |m, cx| {
                    m.begin_item_drag(source.clone(), f32::from(ev.position.y), cx)
                });
            }
        })
        .on_click({
            let fill_item = fill_item.clone();
            move |event: &ClickEvent, _, cx| {
                // 刚拖完的那一次点击不算
                if m_click.update(cx, |m, _| m.consume_item_click_suppress()) {
                    return;
                }
                if event.click_count() >= 2 {
                    m_click.update(cx, |m, cx| m.fill_draft(&fill_item, cx));
                }
            }
        });

    // 预设行：把这一行的上下边界记下来，拖动时用来算落点
    if let RowKind::Preset { id, .. } = &kind {
        let rows = inputs.preset_row_bounds.clone();
        let id = id.clone();
        row = row.on_prepaint(move |bounds, _, _| {
            rows.borrow_mut().push((
                id.clone(),
                f32::from(bounds.top()),
                f32::from(bounds.bottom()),
            ));
        });
    }

    if let RowKind::Preset { id, checked } = &kind {
        let pid = id.clone();
        let checked = *checked;
        let m_check = model.clone();
        row = row.child(
            div()
                .id(ElementId::Name(format!("preset-check-wrap-{pid}").into()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Checkbox::new(ElementId::Name(format!("preset-check-{pid}").into()))
                        .checked(checked)
                        .on_change(move |value, _, cx| {
                            m_check.update(cx, |m, cx| m.toggle_preset_checked(&pid, *value, cx));
                        }),
                ),
        );
    }

    let m_fill = model.clone();
    let m_send = model.clone();
    let m_loop = model.clone();
    let m_edit = model.clone();
    let m_delete = model.clone();
    let kind_edit = kind.clone();
    let kind_del = kind.clone();
    // 提示文案与 Tauri2 的 `title=` 逐字一致（预设 / 历史只在编辑、删除上不同）
    let edit_hint = match &kind {
        RowKind::Preset { .. } => "编辑此预设",
        RowKind::History { .. } => "编辑",
    };
    let del_hint = match &kind {
        RowKind::Preset { .. } => "删除此预设",
        RowKind::History { .. } => "删除",
    };

    row.child(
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
                    .child(badge(if item.hex { "HEX" } else { "TEXT" }, item.hex, cx))
                    .when(looping, |this| this.child(badge("循环中", true, cx)))
                    .child(
                        div()
                            .id(ElementId::Name(format!("{row_key}-text").into()))
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(theme.colors.text)
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .child(first_line.clone())
                            // 省略号截断时悬浮看全文
                            .hint(first_line),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    // 在按钮上按下不算拖动起点
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        widgets::icon_button_with(
                            ElementId::Name(format!("{row_key}-fill").into()),
                            SharedString::from(format!("{row_key}-fill")),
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
                            ElementId::Name(format!("{row_key}-send").into()),
                            SharedString::from(format!("{row_key}-send")),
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
                                    m_send
                                        .update(cx, |m, cx| m.send_item(&sid_send, &send_item, cx));
                                }
                            },
                        )
                        .hint("发送此预设"),
                    )
                    .child(
                        widgets::icon_button_with(
                            ElementId::Name(format!("{row_key}-loop").into()),
                            SharedString::from(format!("{row_key}-loop")),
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
                            ElementId::Name(format!("{row_key}-edit").into()),
                            SharedString::from(format!("{row_key}-edit")),
                            crate::icons::pencil(16.),
                            false,
                            false,
                            cx,
                            {
                                let m_edit = m_edit.clone();
                                let kind = kind_edit.clone();
                                move |_, _, cx| {
                                    cx.stop_propagation();
                                    m_edit.update(cx, |m, cx| match &kind {
                                        RowKind::Preset { id, .. } => m.open_preset_edit(id, cx),
                                        RowKind::History { key } => m.open_history_edit(key, cx),
                                    });
                                }
                            },
                        )
                        .hint(edit_hint),
                    )
                    .child(
                        widgets::icon_button_danger(
                            ElementId::Name(format!("{row_key}-del").into()),
                            SharedString::from(format!("{row_key}-del")),
                            crate::icons::delete(16.),
                            false,
                            cx,
                            {
                                let m_delete = m_delete.clone();
                                let kind = kind_del.clone();
                                move |_, _, cx| {
                                    cx.stop_propagation();
                                    m_delete.update(cx, |m, cx| match &kind {
                                        RowKind::Preset { id, .. } => {
                                            m.request_remove_preset(id, cx)
                                        }
                                        RowKind::History { key } => {
                                            m.request_remove_history(key, cx)
                                        }
                                    });
                                }
                            },
                        )
                        .hint(del_hint),
                    ),
            ),
    )
    .into_any_element()
}

/// 条目种类：预设（带勾选框、可拖动排序）与历史（可拖进预设）。
#[derive(Clone, Debug)]
enum RowKind {
    Preset { id: String, checked: bool },
    History { key: String },
}
/// 渲染「历史发送」卡片。条目与预设同一套两行图标布局，可拖进上面的预设卡。
pub fn render_history(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let active = app.active();
    let sid = active.map(|s| s.id.clone()).unwrap_or_default();
    let no_session = sid.is_empty();
    let history = active.map(|s| s.history.clone()).unwrap_or_default();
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
        list = list.child(item_row(
            model,
            &sid,
            RowKind::History { key: h.key.clone() },
            h.to_send_item(),
            inputs,
            cx,
        ));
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
                .child(widgets::text_button_with(
                    "history-clear",
                    "清空历史",
                    no_session,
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
                .child(widgets::hint(&format!("最近 {count} / 20 条"), cx)),
        )
        .into_any_element()
}

pub fn badge(text: &str, hex: bool, cx: &App) -> Div {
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

#[cfg(test)]
mod tests {
    use super::item_first_line;
    use serialtools_core::types::SendItem;

    #[test]
    fn first_line_shows_the_effective_newline_and_escapes_it() {
        // 内容里是真实换行，这条的「换行符」是 \r：预览要显示 \r（实际发送的字节）
        let item = SendItem {
            text: "dd\nh".into(),
            newline: "\\r".into(),
            ..SendItem::default()
        };
        assert_eq!(item_first_line(&item), "dd\\rh");

        // 换行符是 \r\n 时同理
        let crlf = SendItem {
            newline: "\\r\\n".into(),
            ..item.clone()
        };
        assert_eq!(item_first_line(&crlf), "dd\\r\\nh");

        // 结尾照旧跟在后面（本身已是转义写法）
        let with_eol = SendItem {
            eol: "\\r\\n".into(),
            ..item.clone()
        };
        assert_eq!(item_first_line(&with_eol), "dd\\rh\\r\\n");

        // 名称非空时显示名称
        let named = SendItem {
            name: Some("读状态".into()),
            ..item.clone()
        };
        assert_eq!(item_first_line(&named), "读状态");

        // HEX 条目不转换换行（发送时按十六进制解析）
        let hex = SendItem {
            hex: true,
            text: "AA 55".into(),
            ..SendItem::default()
        };
        assert_eq!(item_first_line(&hex), "AA 55");
    }
}
