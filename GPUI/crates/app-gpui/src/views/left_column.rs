//! 左栏：连接参数、接收参数、发送参数三张卡片。
//!
//! 行为参照 `Tauri2/ui-react/src/components/LeftColumn.tsx` 的
//! `ConnCard` / `RecvCard` / `SendCard`：改动即时写入当前会话（并落盘），
//! 接收参数的改动同时同步给 core（断帧规则变更时 core 会先收掉残余字节）。

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{ConnStatus, FrameInclude, NetMode, Tab};

use crate::components::{switch_row_cfg_end, Card, StButton, SwitchRow};
use crate::model::AppModel;
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;
use crate::views::widgets::{self, chip, field_row, hint, input_field, number_field};

/// 渲染左栏三张卡片。
pub fn render_left_column(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return crate::layout::placeholder("连接参数", cx);
    };
    let id = session.id.clone();
    let tab = session.tab;
    let status = session.status;
    let connecting = app.is_connecting(&id);

    let column = div()
        .id("left-col")
        .flex()
        .flex_col()
        .h_full()
        // 卡片之间的间距跟随「分栏间距」设置（与 Tauri2 的 .left > .page{gap} 一致）
        .gap(cx.design().metrics.pane_gap)
        .overflow_y_scroll()
        .child(conn_card(model, inputs, &id, tab, status, connecting, cx))
        .child(recv_card(model, inputs, cx))
        .child(send_card(model, inputs, cx));
    column.into_any_element()
}

fn card_header(title: &str, trailing: Option<AnyElement>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(widgets::card_title(title, cx))
        .when_some(trailing, |this, el| this.child(el))
}

fn conn_card(
    model: &Entity<AppModel>,
    inputs: &Rc<Inputs>,
    _id: &str,
    tab: Tab,
    status: ConnStatus,
    connecting: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let _serial = session.params.serial.clone();
    let net = session.params.net.clone();
    let is_udp = tab == Tab::Net && net.mode == NetMode::Udp;
    let connected = status != ConnStatus::Idle;
    // 已连接 / 监听中 / 正在连接时禁止切换接口类型和编辑连接参数
    let locked = connected || connecting;

    let status_text = if connecting {
        "连接中…"
    } else {
        match status {
            ConnStatus::Idle => "未连接",
            ConnStatus::Waiting => "监听中",
            ConnStatus::Connected => "已连接",
        }
    };
    let status_color = if connecting {
        theme.colors.warn
    } else {
        match status {
            ConnStatus::Idle => theme.colors.dim_2,
            ConnStatus::Waiting => theme.colors.warn,
            ConnStatus::Connected => theme.colors.ok,
        }
    };

    let m_tab = model.clone();
    let seg = widgets::segmented_disabled(
        "conn-tab",
        &[("serial", "串口"), ("net", "网络")],
        if tab == Tab::Serial { "serial" } else { "net" },
        locked,
        cx,
        move |value, _, cx| {
            let tab = if value == "net" {
                Tab::Net
            } else {
                Tab::Serial
            };
            m_tab.update(cx, |m, cx| m.set_tab(tab, cx));
        },
    );

    let mut body = div().flex().flex_col().gap(px(6.));

    // 下拉控件自己渲染（Entity），禁用态通过共享标记告诉它
    inputs.conn_locked.set(locked);

    if tab == Tab::Serial {
        let m_refresh = model.clone();
        let m_baud_custom = model.clone();
        let baud_custom = app.baud_custom;
        // 标签列宽按本组最长标签算：左列 3 字（波特率/数据位/停止位），右列 2 字（校验/流控）
        let lbl = widgets::label_width(&["端口", "波特率", "数据位", "停止位"]);
        let lbl2 = widgets::label_width(&["校验", "流控"]);
        body = body
            .child(field_row(
                "端口",
                lbl,
                cx,
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(inputs.port.clone()))
                    .child(widgets::icon_button(
                        "conn-refresh",
                        crate::icons::refresh(16.),
                        false,
                        locked,
                        cx,
                        move |_, _, cx| {
                            m_refresh.update(cx, |m, cx| m.refresh_ports(cx));
                        },
                    )),
            ))
            .child(field_row(
                "波特率",
                lbl,
                cx,
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(if baud_custom {
                        crate::components::text_input(&inputs.baud_custom, cx)
                            .disabled(locked)
                            .into_any_element()
                    } else {
                        inputs.baud.clone().into_any_element()
                    }))
                    .child(widgets::icon_button(
                        "conn-baud-edit",
                        crate::icons::pencil(16.),
                        baud_custom,
                        locked,
                        cx,
                        move |_, _, cx| {
                            m_baud_custom.update(cx, |m, cx| m.set_baud_custom(!baud_custom, cx));
                        },
                    )),
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(field_row(
                        "数据位",
                        lbl,
                        cx,
                        inputs.data_bits.clone(),
                    )))
                    .child(div().flex_1().min_w(px(0.)).child(field_row(
                        "校验",
                        lbl2,
                        cx,
                        inputs.parity.clone(),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(field_row(
                        "停止位",
                        lbl,
                        cx,
                        inputs.stop_bits.clone(),
                    )))
                    .child(div().flex_1().min_w(px(0.)).child(field_row(
                        "流控",
                        lbl2,
                        cx,
                        inputs.flow.clone(),
                    ))),
            );
    } else {
        let _m_mode = model.clone();
        // 网络页标签更长（监听地址/本地端口 4 字）
        let lbl =
            widgets::label_width(&["模式", "监听地址", "远端 IP", "端口", "本地 IP", "本地端口"]);
        body = body
            .child(field_row("模式", lbl, cx, inputs.net_mode.clone()))
            .child(field_row(
                if net.mode == NetMode::TcpServer {
                    "监听地址"
                } else {
                    "远端 IP"
                },
                lbl,
                cx,
                crate::components::text_input(&inputs.net_host, cx).disabled(locked),
            ))
            .child(input_field("端口", lbl, &inputs.net_port, None, locked, cx));

        if net.mode != NetMode::TcpServer {
            body = body
                .child(field_row("本地 IP", lbl, cx, inputs.local_host.clone()))
                .child(input_field(
                    "本地端口",
                    lbl,
                    &inputs.local_port,
                    None,
                    locked,
                    cx,
                ));
        }
        if is_udp {
            let m_reply = model.clone();
            body = body.child(switch_row_cfg_end(
                SwitchRow {
                    id: "conn-reply-source".into(),
                    label: "UDP发送到最近来源".into(),
                    checked: net.reply_to_source,
                    disabled: locked,
                    label_width: None,
                    tip: None,
                },
                cx,
                move |v, _, cx| {
                    m_reply.update(cx, |m, cx| m.patch_net(cx, |p| p.reply_to_source = v));
                },
            ));
        }
        if net.mode == NetMode::TcpServer && net.host.trim().is_empty() {
            body = body.child(hint("未填主机时监听所有网卡（0.0.0.0）", cx));
        }
        if net.mode == NetMode::TcpClient {
            body = body.child(hint(
                "本地 IP / 端口用于指定出口地址，留空或 0 表示由系统自动选择。",
                cx,
            ));
        }
    }

    let m_open = model.clone();
    let m_close = model.clone();
    let action = if connecting {
        StButton::new("conn-open")
            .primary()
            .wide()
            .label("连接中…")
            .disabled(true)
            .into_any_element()
    } else if connected {
        StButton::new("conn-close")
            .wide()
            .label("关闭连接")
            .on_click(move |_, _, cx| {
                m_close.update(cx, |m, cx| m.disconnect(cx));
            })
            .into_any_element()
    } else {
        StButton::new("conn-open")
            .primary()
            .wide()
            .label("打开连接")
            .on_click(move |_, _, cx| {
                m_open.update(cx, |m, cx| m.connect(cx));
            })
            .into_any_element()
    };

    Card::new()
        .child(card_header(
            "连接",
            Some(
                div()
                    .text_size(px(11.5))
                    .text_color(status_color)
                    .child(status_text)
                    .into_any_element(),
            ),
            cx,
        ))
        .child(seg)
        .child(body)
        .child(action)
        .into_any_element()
}

/// 接收卡的一行：左边开关、右边字段，各占一半（两半正好对齐同一行）。
fn recv_pair_row(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(div().flex_1().min_w(px(0.)).child(left))
        .child(div().flex_1().min_w(px(0.)).child(right))
}

/// 接收卡的一整行：内容独占一行（「自定义断帧」用），开关靠整行右端对齐。
fn recv_wide_row(content: impl IntoElement) -> Div {
    div().flex().items_center().child(content)
}

fn recv_card(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let recv = session.recv.clone();
    let idle = recv.frame_rules.idle.clone();
    let interval = recv.frame_rules.interval.clone();
    let custom = recv.frame_rules.custom.clone();

    let m_hex = model.clone();
    let m_idle = model.clone();
    let m_interval = model.clone();
    let m_include = model.clone();
    let m_custom_enabled = model.clone();
    // 接收卡的标签最长 4 字（空闲超时/间隔窗口/起始标记…）
    let lbl = widgets::label_width(&[
        "编码",
        "空闲超时",
        "间隔窗口",
        "起始标记",
        "结束标记",
        "边界字节",
    ]);

    let include_chips = {
        let current = match custom.include {
            FrameInclude::Both => "both",
            FrameInclude::None => "none",
            FrameInclude::Start => "start",
            FrameInclude::End => "end",
        };
        let mut chips = div().id("recv-include").flex().gap(px(4.)).flex_wrap();
        for (value, label) in [
            ("both", "都保留"),
            ("none", "都去掉"),
            ("start", "留头"),
            ("end", "留尾"),
        ] {
            let m = m_include.clone();
            let value_s = value.to_string();
            chips = chips.child(chip(
                ElementId::Name(format!("recv-include-{value}").into()),
                label,
                value == current,
                cx,
                move |_, _, cx| {
                    let kind = match value_s.as_str() {
                        "both" => FrameInclude::Both,
                        "start" => FrameInclude::Start,
                        "end" => FrameInclude::End,
                        _ => FrameInclude::None,
                    };
                    m.update(cx, |m, cx| {
                        m.patch_recv(cx, |r| r.frame_rules.custom.include = kind)
                    });
                },
            ));
        }
        chips
    };

    // 四行：前三行「开关 + 字段」左右成对（各占一半，行的两半正好对齐），
    // 第四行「自定义断帧」没有配对的字段，独占整行，开关靠整行右端对齐。
    let sw_hex = switch_row_cfg_end(
        SwitchRow {
            id: "recv-hex".into(),
            label: "HEX 显示".into(),
            checked: recv.hex,
            disabled: false,
            label_width: None,
            tip: Some("以十六进制显示收到的数据".into()),
        },
        cx,
        move |v, _, cx| {
            m_hex.update(cx, |m, cx| m.patch_recv(cx, |r| r.hex = v));
        },
    );
    let sw_idle = switch_row_cfg_end(
        SwitchRow {
            id: "recv-idle-enabled".into(),
            label: "空闲断帧".into(),
            checked: idle.enabled,
            disabled: false,
            label_width: None,
            tip: Some(format!(
                "静默超过 {} ms 收一帧；持续数据流不会切帧。三条规则都关闭时，数据会一直续写同一行。",
                idle.idle_ms
            )),
        },
        cx,
        move |v, _, cx| {
            m_idle.update(cx, |m, cx| {
                m.patch_recv(cx, |r| r.frame_rules.idle.enabled = v)
            });
        },
    );
    let sw_interval = switch_row_cfg_end(
        SwitchRow {
            id: "recv-interval-enabled".into(),
            label: "间隔断帧".into(),
            checked: interval.enabled,
            disabled: false,
            label_width: None,
            tip: Some(format!(
                "从帧首字节起每 {} ms 强制收一帧（持续流也会切）",
                interval.interval_ms
            )),
        },
        cx,
        move |v, _, cx| {
            m_interval.update(cx, |m, cx| {
                m.patch_recv(cx, |r| r.frame_rules.interval.enabled = v)
            });
        },
    );
    let sw_custom = switch_row_cfg_end(
        SwitchRow {
            id: "recv-custom-enabled".into(),
            label: "自定义断帧".into(),
            checked: custom.enabled,
            disabled: false,
            label_width: None,
            tip: Some(
                "按起始 / 结束标记切帧；再次遇到帧头即切帧。三条规则同时启用时先命中者生效".into(),
            ),
        },
        cx,
        move |v, _, cx| {
            m_custom_enabled.update(cx, |m, cx| {
                m.patch_recv(cx, |r| r.frame_rules.custom.enabled = v)
            });
        },
    );

    // 右列的标签只有两字：四字标签（空闲超时 / 间隔窗口）会把数值框挤到没法用。
    let rlbl = widgets::label_width(&["编码", "超时", "间隔"]);

    let rows = div()
        .id("recv-rows")
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(recv_pair_row(
            sw_hex,
            field_row("编码", rlbl, cx, inputs.encoding.clone()),
        ))
        .child(recv_pair_row(
            sw_idle,
            number_field("超时", rlbl, &inputs.idle_ms, Some("ms"), cx),
        ))
        .child(recv_pair_row(
            sw_interval,
            number_field("间隔", rlbl, &inputs.interval_ms, Some("ms"), cx),
        ))
        .child(recv_wide_row(sw_custom));

    let mut body = div()
        .id("recv-body")
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(rows);

    if custom.enabled {
        body = body
            .child(field_row(
                "起始标记",
                lbl,
                cx,
                crate::components::text_input(&inputs.custom_start, cx),
            ))
            .child(field_row(
                "结束标记",
                lbl,
                cx,
                crate::components::text_input(&inputs.custom_end, cx),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(widgets::field_label("边界字节", lbl, cx))
                    .child(include_chips),
            );
    }

    Card::new()
        .child(card_header("接收", None, cx))
        .child(body)
        .into_any_element()
}

fn send_card(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let app = model.read(cx);
    let Some(session) = app.active() else {
        return div().into_any_element();
    };
    let send = session.send.clone();

    let m_hex = model.clone();
    let m_timer = model.clone();
    // 发送卡的标签最长 4 字（循环间隔）
    let lbl = widgets::label_width(&["结尾", "循环间隔"]);

    Card::new()
        // 发送卡撑满左栏剩余高度（与 Tauri2 的 `.card.grow` 一致）
        .grow()
        .child(card_header("发送", None, cx))
        .child(
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(switch_row_cfg_end(
                            SwitchRow {
                                id: "send-hex".into(),
                                label: "HEX 发送".into(),
                                checked: send.hex,
                                disabled: false,
                                label_width: None,
                                tip: None,
                            },
                            cx,
                            move |v, _, cx| {
                                m_hex.update(cx, |m, cx| m.patch_send(cx, |s| s.hex = v));
                            },
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(switch_row_cfg_end(
                            SwitchRow {
                                id: "send-timer".into(),
                                label: "定时发送".into(),
                                checked: send.timer,
                                disabled: false,
                                label_width: None,
                                tip: None,
                            },
                            cx,
                            move |v, _, cx| {
                                m_timer.update(cx, |m, cx| {
                                    m.patch_send(cx, |s| s.timer = v);
                                    m.sync_timers(cx);
                                });
                            },
                        )),
                ),
        )
        .child(field_row("结尾", lbl, cx, inputs.eol.clone()))
        .child(number_field("循环间隔", lbl, &inputs.loop_ms, Some("ms"), cx))
        .child(hint(
            "HEX 发送同样追加结尾字节（\\r\\n → 0D 0A）；循环间隔同时用于「定时发送」与右侧的「循环发送」。",
            cx,
        ))
        .into_any_element()
}

/// 端口数字校验：只接受 1..=65535。
pub fn parse_port(text: &str, allow_zero: bool) -> Option<u16> {
    let value: u32 = text.trim().parse().ok()?;
    let min = if allow_zero { 0 } else { 1 };
    (value <= 65_535 && value >= min).then_some(value as u16)
}

/// 毫秒数字校验。
pub fn parse_u32(text: &str, min: u32, max: u32) -> Option<u32> {
    let value: u32 = text.trim().parse().ok()?;
    (value >= min && value <= max).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::{parse_port, parse_u32};

    #[test]
    fn parse_port_enforces_range() {
        assert_eq!(parse_port("6000", false), Some(6000));
        assert_eq!(parse_port("0", false), None);
        assert_eq!(parse_port("0", true), Some(0));
        assert_eq!(parse_port("70000", false), None);
        assert_eq!(parse_port("", false), None);
    }

    #[test]
    fn parse_u32_enforces_range() {
        assert_eq!(parse_u32("50", 1, 5000), Some(50));
        assert_eq!(parse_u32("0", 1, 5000), None);
    }
}
