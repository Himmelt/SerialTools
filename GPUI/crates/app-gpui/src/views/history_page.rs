//! 历史日志页：日志目录与录制目录里的文件列表。
//!
//! 参照 `Tauri2/ui-react/src/components/HistoryPage.tsx`：
//! 汇总数量、刷新、一键清空，逐条「打开 / 删除」；删除前走确认框。
//! 文件扫描在 `Registry::history_list`，本模块只负责呈现与交互。

use gpui_kit::*;

use serialtools_core::HistoryFile;

use crate::components::{Card, StButton};
use crate::model::AppModel;
use crate::theme::DesignTheme as _;
use crate::views::{util, widgets};

/// 文件大小：`512 B` / `12.3 KB` / `4.5 MB`（与 Tauri2 的 `fmtSize` 一致）。
pub fn fmt_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let value = bytes as f64;
    if value < KB {
        format!("{bytes} B")
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / MB)
    }
}

pub fn render_history_page(model: &Entity<AppModel>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let files: Vec<HistoryFile> = model.read(cx).history_files().to_vec();
    let logs = files.iter().filter(|f| f.kind == "log").count();
    let records = files.len() - logs;

    let mut toolbar = div().flex().items_center().gap(px(8.)).child(
        div()
            .flex_1()
            .min_w(px(0.))
            .text_size(px(12.))
            .text_color(theme.colors.dim)
            .child(format!(
                "共 {} 个文件 · {} 个日志 · {} 个录制",
                files.len(),
                logs,
                records
            )),
    );

    let m_refresh = model.clone();
    toolbar = toolbar.child(
        StButton::new("history-refresh")
            .ghost()
            .small()
            .label("刷新")
            .on_click(move |_, _, cx| {
                m_refresh.update(cx, |m, cx| m.reload_history(cx));
            }),
    );
    let m_clear = model.clone();
    toolbar = toolbar.child(
        StButton::new("history-clear")
            .ghost()
            .small()
            .label("一键清空")
            .on_click(move |_, _, cx| {
                m_clear.update(cx, |m, cx| m.request_clear_history(cx));
            }),
    );

    let mut list = div()
        .id("history-list")
        .flex()
        .flex_col()
        .gap(px(2.))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll();

    if files.is_empty() {
        list = list.child(
            div()
                .py(px(24.))
                .text_center()
                .text_size(px(12.))
                .text_color(theme.colors.dim_2)
                .child("还没有历史文件"),
        );
    }

    for file in files {
        list = list.child(history_row(model, &file, cx));
    }

    Card::new()
        .grow()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(widgets::card_title("历史日志", cx))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.colors.dim_2)
                        .child("自动记录与录制文件"),
                ),
        )
        .child(toolbar)
        .child(div().flex_1().min_h(px(0.)).child(list))
        .into_any_element()
}

fn history_row(model: &Entity<AppModel>, file: &HistoryFile, cx: &App) -> AnyElement {
    let theme = cx.design();
    let is_log = file.kind == "log";
    let kind_label = if is_log { "日志" } else { "录制" };

    let m_open = model.clone();
    let path_open = file.path.clone();
    let m_request = model.clone();
    let file_request = file.clone();
    let m_export = model.clone();
    let path_export = file.path.clone();
    let name_export = file.name.clone();

    div()
        .id(ElementId::Name(format!("history-{}", file.path).into()))
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(theme.metrics.radius_sm)
        .hover(|style| style.bg(theme.colors.hover))
        .child(
            div()
                .flex_none()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(4.))
                .bg(theme.colors.ctl)
                .text_size(px(10.5))
                .text_color(if is_log {
                    theme.colors.rx
                } else {
                    theme.colors.warn
                })
                .child(kind_label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme.colors.text)
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(file.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.colors.dim_2)
                        .child(format!(
                            "{} · {}",
                            fmt_size(file.size),
                            util::fmt_datetime(file.modified)
                        )),
                ),
        )
        .child(widgets::text_button(
            ElementId::Name(format!("history-open-{}", file.path).into()),
            "打开",
            cx,
            move |_, _, cx| {
                let path = path_open.clone();
                m_open.update(cx, |m, cx| m.open_history_file(&path, cx));
            },
        ))
        .child(widgets::text_button(
            ElementId::Name(format!("history-export-{}", file.path).into()),
            "导出",
            cx,
            move |_, _, cx| {
                let path = path_export.clone();
                let name = name_export.clone();
                m_export.update(cx, |m, cx| m.request_export_file(&path, &name, cx));
            },
        ))
        .child(widgets::text_button(
            ElementId::Name(format!("history-del-{}", file.path).into()),
            "删除",
            cx,
            move |_, _, cx| {
                // 删文件可能正被占用：先弹确认，再真正删除
                m_request.update(cx, |m, cx| m.request_delete_history(&file_request, cx));
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`：父模块的 `use gpui_kit::*` 会带入 GPUI 的 `test` 属性宏。
    use super::fmt_size;

    #[test]
    fn fmt_size_switches_units() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(1024), "1.0 KB");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024), "5.0 MB");
    }
}
