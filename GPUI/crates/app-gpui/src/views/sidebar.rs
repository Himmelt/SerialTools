//! 侧栏：会话列表 + 新建会话 + 设置入口。
//!
//! 行为参照 `Tauri2/ui-react/src/components/Sidebar.tsx`：
//! - 单击切换当前会话；双击标题进入重命名（回车 / 失焦 / 点击输入框外面都提交，Esc 取消）；
//! - 仍在连接 / 监听的会话关闭前弹确认框；只剩一个会话时不允许关闭；
//! - 收起态只显示图标与状态色。

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{ConnStatus, Tab};

use crate::components::{text_input, Card, HintExt};
use crate::icons;
use crate::model::{AppModel, Page};
use crate::theme::font;
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;

/// 会话类型图标（与 Tauri2 的 `PlugIcon` / `GlobeIcon` 同一份 SVG）。
///
/// `svg()` 只在自身 `text_color` 有值时才绘制，所以颜色必须显式传进来，
/// 不能指望从父元素继承。
pub(crate) fn tab_icon(tab: Tab, size: f32, color: Hsla) -> impl IntoElement {
    match tab {
        Tab::Serial => icons::plug(size).text_color(color),
        Tab::Net => icons::globe(size).text_color(color),
    }
}

/// 渲染侧栏。`collapsed` 时只保留图标。
pub fn render_sidebar(
    model: &Entity<AppModel>,
    inputs: &Rc<Inputs>,
    collapsed: bool,
    cx: &App,
) -> AnyElement {
    let app = model.read(cx);
    let theme = cx.design();
    let sessions: Vec<(String, String, Tab, ConnStatus, bool)> = app
        .sessions()
        .iter()
        .map(|s| {
            (
                s.id.clone(),
                AppModel::display_name(s),
                s.tab,
                s.status,
                s.id == app.active_id(),
            )
        })
        .collect();
    let renaming = app.renaming.clone();
    let dragging_id = app.dragging_session().map(str::to_string);
    let on_settings = app.page() == Page::Config;
    let on_history = app.page() == Page::History;

    let mut list = div()
        .id("sess-list")
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(8.))
        .py(px(4.));

    for (id, name, tab, status, active) in sessions {
        if collapsed {
            list = list.child(collapsed_row(model, &id, tab, status, active, cx));
            continue;
        }
        if renaming.as_deref() == Some(id.as_str()) {
            list = list.child(rename_row(model, inputs, &id, tab, cx));
            continue;
        }
        let dragging = dragging_id.as_deref() == Some(id.as_str());
        list = list.child(session_row(
            model, &id, &name, tab, status, active, dragging, cx,
        ));
    }

    if !collapsed {
        let m = model.clone();
        list = list.child(
            div()
                .id("sess-add")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .h(px(30.))
                .px(px(8.))
                .rounded(theme.metrics.radius_sm)
                .border_1()
                .border_dashed()
                .border_color(theme.colors.hairline)
                .text_size(px(12.5))
                .text_color(theme.colors.dim)
                .cursor(CursorStyle::PointingHand)
                .hover(|s| {
                    s.bg(theme.colors.hover)
                        .text_color(theme.colors.text)
                        .border_color(theme.accent)
                })
                .on_click(move |_, _, cx| {
                    m.update(cx, |m, cx| m.add_session(cx));
                })
                .child(icons::add(17.).text_color(theme.colors.dim))
                .child("新建接口会话")
                .hint("新建接口会话"),
        );
    }

    // 底部导航（历史 / 设置）：与 Tauri2 的 `.side-bottom` 一致，
    // 顶部一条细分隔线，条目与上方会话行同一起点左对齐。
    let bottom = div()
        .id("sess-bottom")
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(2.))
        .p(px(8.))
        .border_t_1()
        .border_color(theme.colors.hairline)
        .child({
            let m = model.clone();
            let label = if collapsed { "" } else { "历史" };
            div()
                .id("sess-history")
                .flex()
                .items_center()
                .when(collapsed, |this| this.justify_center())
                .gap(px(8.))
                .h(px(30.))
                .px(px(8.))
                .rounded(theme.metrics.radius_sm)
                .text_size(px(12.5))
                .cursor(CursorStyle::PointingHand)
                .when(on_history, |this| {
                    this.bg(theme.colors.ctl).text_color(theme.colors.text)
                })
                .when(!on_history, |this| {
                    this.text_color(theme.colors.dim)
                        .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
                })
                .on_click(move |_, _, cx| m.update(cx, |m, cx| m.toggle_history_page(cx)))
                .child(
                    div()
                        .flex_none()
                        .w(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::history(17.).text_color(if on_history {
                            theme.colors.text
                        } else {
                            theme.colors.dim
                        })),
                )
                .when(!collapsed, |this| this.child(label))
                .hint("历史日志与录制")
        })
        .child({
            let m = model.clone();
            let label = if collapsed { "" } else { "设置" };
            div()
                .id("sess-settings")
                .flex()
                .items_center()
                .when(collapsed, |this| this.justify_center())
                .gap(px(8.))
                .h(px(30.))
                .px(px(8.))
                .rounded(theme.metrics.radius_sm)
                .text_size(px(12.5))
                .cursor(CursorStyle::PointingHand)
                .when(on_settings, |this| {
                    this.bg(theme.colors.ctl).text_color(theme.colors.text)
                })
                .when(!on_settings, |this| {
                    this.text_color(theme.colors.dim)
                        .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
                })
                .on_click(move |_, _, cx| m.update(cx, |m, cx| m.toggle_config_page(cx)))
                .child(
                    div()
                        .flex_none()
                        .w(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::settings(17.).text_color(if on_settings {
                            theme.colors.text
                        } else {
                            theme.colors.dim
                        })),
                )
                .when(!collapsed, |this| this.child(label))
                .hint("设置")
        });

    Card::new()
        .flush()
        .grow()
        .child(if collapsed {
            div()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(8.))
                .text_size(px(10.5))
                .text_color(theme.colors.dim)
                .child("接口")
        } else {
            div()
                .flex()
                .items_center()
                .h(px(30.))
                .px(px(12.))
                .text_size(px(font::CAPTION_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.dim)
                .child("接口")
        })
        .child(div().flex_1().min_h(px(0.)).overflow_hidden().child(list))
        .child(bottom)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn session_row(
    model: &Entity<AppModel>,
    id: &str,
    name: &str,
    tab: Tab,
    status: ConnStatus,
    active: bool,
    dragging: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let m = model.clone();
    let m_down = model.clone();
    let down_id = id.to_string();
    let mid = id.to_string();
    let close_id = id.to_string();
    let status_color = match status {
        ConnStatus::Connected => theme.colors.ok,
        ConnStatus::Waiting => theme.colors.warn,
        ConnStatus::Idle => Hsla::transparent_black(),
    };
    let hint = format!("{name}（双击改名）");

    div()
        .id(ElementId::Name(format!("sess-{id}").into()))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(30.))
        .px(px(8.))
        .rounded(theme.metrics.radius_sm)
        .cursor(CursorStyle::PointingHand)
        .when(active, |this| {
            this.bg(theme.colors.ctl).text_color(theme.colors.text)
        })
        .when(!active, |this| {
            this.text_color(theme.colors.dim)
                .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
        })
        .when(dragging, |this| this.opacity(0.25))
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
            let x = ev.position.x.as_f32();
            let y = ev.position.y.as_f32();
            m_down.update(cx, |m, cx| m.begin_session_drag(&down_id, x, y, cx));
        })
        .on_click(move |event: &ClickEvent, _, cx| {
            if m.update(cx, |m, _| m.consume_session_click_suppress()) {
                return;
            }
            // 与 Tauri2 一致：单击切换会话，双击标题进入重命名
            if event.click_count() >= 2 {
                m.update(cx, |m, cx| m.enable_renaming(&mid, cx));
            } else {
                m.update(cx, |m, cx| m.set_active(&mid, cx));
            }
        })
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(tab_icon(
                    tab,
                    17.,
                    if active {
                        theme.accent
                    } else {
                        theme.colors.dim
                    },
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.5))
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_none()
                .w(px(6.))
                .h(px(6.))
                .rounded(px(3.))
                .when(status != ConnStatus::Idle, |this| this.bg(status_color)),
        )
        .child({
            let m = model.clone();
            div()
                .id(ElementId::Name(format!("sess-close-{close_id}").into()))
                .flex_none()
                .w(px(18.))
                .h(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .text_size(px(13.))
                .text_color(theme.colors.dim_2)
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme.colors.ctl_hover).text_color(theme.colors.text))
                // 点关闭按钮不启动选项卡拖动
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    m.update(cx, |m, cx| m.request_close_session(&close_id, cx));
                })
                .child("×")
                .hint("关闭选项卡")
        })
        .hint(hint)
        .into_any_element()
}

fn collapsed_row(
    model: &Entity<AppModel>,
    id: &str,
    tab: Tab,
    status: ConnStatus,
    active: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let m = model.clone();
    let mid = id.to_string();
    div()
        .id(ElementId::Name(format!("sess-mini-{id}").into()))
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .rounded(theme.metrics.radius_sm)
        .cursor(CursorStyle::PointingHand)
        .when(active, |this| this.bg(theme.colors.ctl))
        .when(!active, |this| this.hover(|s| s.bg(theme.colors.hover)))
        .on_click(move |_, _, cx| {
            m.update(cx, |m, cx| m.set_active(&mid, cx));
        })
        .child(tab_icon(
            tab,
            17.,
            match status {
                ConnStatus::Idle => theme.colors.dim,
                ConnStatus::Waiting => theme.colors.warn,
                ConnStatus::Connected => theme.colors.ok,
            },
        ))
        .into_any_element()
}

/// 重命名行：图标保持原位，输入框只占图标之后的剩余宽度
/// （与 Tauri2 的 `.sess.editing` + `.sess-input { flex: 1 }` 一致）。
///
/// 提交时机与 Tauri2 的 `onBlur={commitRename}` 对齐：**输入框失去焦点或
/// 点击输入框外面都提交**。GPUI 里点击非可聚焦区域不会转移焦点、
/// `InputEvent::Blur` 也就不会发，所以这里额外用 `on_mouse_up_out` 兜住
/// 「点到外面」这一路。
///
/// 绑在 mouse **up** 而不是 mouse down：GPUI 的 click 只在「按下与抬起
/// 落在同一个元素」时才触发，先提交改名会让行在抬起前被换掉，
/// 这次点击就丢了（点别的选项卡会切不过去）。
fn rename_row(
    model: &Entity<AppModel>,
    inputs: &Rc<Inputs>,
    id: &str,
    tab: Tab,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let m = model.clone();
    let mid = id.to_string();
    let rename = inputs.rename.clone();
    div()
        .id("sess-renaming")
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(30.))
        .px(px(8.))
        .rounded(theme.metrics.radius_sm)
        .bg(theme.colors.panel_2)
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(tab_icon(tab, 17., theme.colors.dim)),
        )
        .child(
            div()
                .id("sess-rename-input")
                .flex_1()
                .min_w(px(0.))
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                    let value = rename.read(cx).value().to_string();
                    m.update(cx, |m, cx| m.rename_session(&mid, &value, cx));
                    // 改名结束：输入框不在树上了，把焦点交回窗口
                    // （点别的输入框时焦点已经在那儿，就不要抢）
                    if rename.read(cx).focus_handle(cx).is_focused(window) {
                        window.blur(cx);
                    }
                })
                .child(text_input(&inputs.rename, cx)),
        )
        .into_any_element()
}
