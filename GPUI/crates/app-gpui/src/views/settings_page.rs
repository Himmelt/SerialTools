//! 设置页：外观 / 数据与存储 / 日志外观 / 快捷键四个页签。
//!
//! 行为参照 `Tauri2/ui-react/src/components/LeftColumn.tsx` 的 `ConfigPage`：
//! 改动即时生效并写入配置文件；外观页的四套风格预设只是把同一批密度参数
//! 一次写好，任何一项手改之后就不再匹配预设。
//!
//! GPUI 里没有系统颜色选择器，标签配色用色板点选；主题色另外提供一个
//! 十六进制输入框。

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{shortcut_label, style_presets, ShortcutId, StyleId, ThemeMode};

use crate::components::{switch_row, text_input, Card, StButton};
use crate::model::{AppModel, SettingsTab};
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;
use crate::views::widgets::{self, chip, hint, number_row, swatch};

/// 主题色候选（与 Tauri2 的 `ACCENTS` 一致）。
const ACCENTS: [&str; 6] = [
    "#2563eb", "#5b4be0", "#0f766e", "#e11d74", "#ea580c", "#334155",
];
/// 圆角快捷值。
const RADII: [f32; 5] = [0., 6., 10., 14., 20.];
/// 标签前景色候选。
const TAG_FG: [&str; 6] = [
    "#0f766e", "#5b4be0", "#dc2626", "#d97706", "#16a34a", "#6b7385",
];
/// 标签背景色候选。
const TAG_BG: [&str; 6] = [
    "#e6f5f3", "#eef0ff", "#fde8e8", "#fdf3e1", "#e8f7ee", "#eef0f3",
];

/// 快捷键顺序（与 `default_shortcuts` 一致）。
const SHORTCUTS: [ShortcutId; 9] = [
    ShortcutId::NewSession,
    ShortcutId::TogglePause,
    ShortcutId::FocusSearch,
    ShortcutId::ClearLog,
    ShortcutId::StopLoops,
    ShortcutId::Send,
    ShortcutId::ToggleRecord,
    ShortcutId::ToggleConfig,
    ShortcutId::ToggleRight,
];

/// 渲染设置页主体（不含侧栏）。
pub fn render_settings_page(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let tab = app.settings_tab;

    let mut nav = div()
        .id("cfg-nav")
        .flex()
        .flex_col()
        .gap(px(2.))
        .w(px(150.))
        .flex_shrink_0()
        .py(px(4.));
    for item in SettingsTab::all() {
        let m = model.clone();
        let on = item == tab;
        nav = nav.child(
            div()
                .id(ElementId::Name(format!("cfg-tab-{item:?}").into()))
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(theme.metrics.radius_sm)
                .text_size(px(12.5))
                .cursor(CursorStyle::PointingHand)
                .when(on, |this| {
                    this.bg(theme.colors.ctl).text_color(theme.colors.text)
                })
                .when(!on, |this| {
                    this.text_color(theme.colors.dim)
                        .hover(|s| s.bg(theme.colors.hover).text_color(theme.colors.text))
                })
                .on_click(move |_, _, cx| {
                    m.update(cx, |m, cx| m.set_settings_tab(item, cx));
                })
                .child(item.label()),
        );
    }

    let content = match tab {
        SettingsTab::Appearance => appearance(model, inputs, cx),
        SettingsTab::Storage => storage(model, cx),
        SettingsTab::Log => log_style(model, cx),
        SettingsTab::Shortcuts => shortcuts(model, cx),
    };

    Card::new()
        .grow()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(widgets::card_title("设置", cx))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.colors.dim_2)
                        .child("改动即时生效，并写入配置文件"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h(px(0.))
                .gap(px(10.))
                .child(nav)
                .child(widgets::hairline_vertical(cx))
                .child(
                    div()
                        .id("cfg-content")
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_y_scroll()
                        .child(content),
                ),
        )
        .into_any_element()
}

fn section(title: &str, children: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.design();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .py(px(8.))
        .border_b_1()
        .border_color(theme.colors.hairline)
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.dim)
                .child(title.to_string()),
        )
        .children(children)
        .into_any_element()
}

fn active_preset(settings: &serialtools_core::Settings) -> Option<StyleId> {
    style_presets()
        .into_iter()
        .find(|p| {
            settings.theme == p.values.theme
                && settings.accent.eq_ignore_ascii_case(&p.values.accent)
                && settings.radius == p.values.radius
                && settings.density == p.values.density
        })
        .map(|p| p.id)
}

fn appearance(model: &Entity<AppModel>, inputs: &Rc<Inputs>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let settings = model.read(cx).settings().clone();
    let current = active_preset(&settings);

    // 风格预设：两列网格
    let mut preset_cards = div()
        .id("cfg-presets")
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.));
    for p in style_presets() {
        let m = model.clone();
        let on = current == Some(p.id);
        let id = p.id;
        preset_cards = preset_cards.child(
            div()
                .id(ElementId::Name(format!("cfg-preset-{id:?}").into()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(8.))
                .w(px(210.))
                .rounded(theme.metrics.radius_ctl)
                .bg(theme.colors.panel_2)
                .border_1()
                .border_color(if on {
                    theme.accent
                } else {
                    theme.colors.hairline
                })
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme.colors.hover))
                .on_click(move |_, _, cx| {
                    m.update(cx, |m, cx| m.apply_style_preset(id, cx));
                })
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if on { theme.accent } else { theme.colors.text })
                        .child(p.name),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.colors.dim_2)
                        .child(p.desc),
                ),
        );
    }

    let m_theme = model.clone();
    let m_reset = model.clone();
    let m_radius = model.clone();
    let mut content = div().id("cfg-appearance").flex().flex_col();

    content = content
        .child(section(
            "风格预设",
            vec![
                preset_cards.into_any_element(),
                hint(
                    &format!(
                        "当前：{}",
                        current
                            .and_then(|id| style_presets().into_iter().find(|p| p.id == id))
                            .map(|p| p.name.to_string())
                            .unwrap_or_else(|| "自定义".into())
                    ),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ))
        .child(section(
            "主题",
            vec![widgets::segmented(
                "cfg-theme",
                &[("light", "浅色"), ("dark", "暗色")],
                if settings.theme == ThemeMode::Dark {
                    "dark"
                } else {
                    "light"
                },
                cx,
                move |value, _, cx| {
                    let mode = if value == "dark" {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    };
                    m_theme.update(cx, |m, cx| m.update_settings(cx, |s| s.theme = mode));
                },
            )
            .into_any_element()],
            cx,
        ));

    // 主题色
    let mut accents = div().id("cfg-accents").flex().items_center().gap(px(6.));
    for hex in ACCENTS {
        let m = model.clone();
        accents = accents.child(swatch(
            ElementId::Name(format!("cfg-accent-{hex}").into()),
            hex,
            settings.accent.eq_ignore_ascii_case(hex),
            cx,
            move |_, _, cx| {
                let hex = hex.to_string();
                m.update(cx, |m, cx| m.update_settings(cx, |s| s.accent = hex));
            },
        ));
    }
    accents = accents.child(
        div()
            .flex_1()
            .min_w(px(0.))
            .child(text_input(&inputs.accent, cx)),
    );
    content = content.child(section(
        "主题色",
        vec![
            accents.into_any_element(),
            hint("可直接输入 #rrggbb；色板只是快捷值。", cx).into_any_element(),
        ],
        cx,
    ));

    // 圆角
    let mut radii = div().id("cfg-radii").flex().gap(px(4.)).flex_wrap();
    for r in RADII {
        let m = model.clone();
        radii = radii.child(chip(
            ElementId::Name(format!("cfg-radius-{r}").into()),
            &format!("{r}px"),
            (settings.radius - r).abs() < f32::EPSILON,
            cx,
            move |_, _, cx| {
                m.update(cx, |m, cx| m.update_settings(cx, |s| s.radius = r));
            },
        ));
    }
    content = content.child(section(
        "圆角",
        vec![
            number_row(
                "cfg-radius",
                "圆角半径",
                settings.radius,
                0.,
                24.,
                1.,
                "px",
                cx,
                move |v, _, cx| {
                    m_radius.update(cx, |m, cx| m.update_settings(cx, |s| s.radius = v));
                },
            )
            .into_any_element(),
            radii.into_any_element(),
        ],
        cx,
    ));

    // 密度
    let density = settings.density.clone();
    let rows = [
        ("控件高度", density.ctl_h, 24., 40., 1., "px"),
        ("卡片间距", density.gap, 4., 20., 1., "px"),
        ("分栏间距", density.pane_gap, 4., 14., 1., "px"),
        ("表单行距", density.row_gap, 4., 18., 1., "px"),
        ("日志行圆角", density.log_radius, 0., 12., 1., "px"),
        ("日志行内距", density.log_pad_y, 0., 6., 1., "px"),
    ];
    let mut density_box = div().id("cfg-density").flex().flex_col().gap(px(4.));
    for (label, value, min, max, step, unit) in rows {
        let m = model.clone();
        let key = label;
        density_box = density_box.child(number_row(
            match key {
                "控件高度" => "cfg-ctl-h",
                "卡片间距" => "cfg-gap",
                "分栏间距" => "cfg-pane-gap",
                "表单行距" => "cfg-row-gap",
                "日志行圆角" => "cfg-log-radius",
                _ => "cfg-log-pad",
            },
            key,
            value,
            min,
            max,
            step,
            unit,
            cx,
            move |v, _, cx| {
                m.update(cx, |m, cx| {
                    m.update_settings(cx, |s| match key {
                        "控件高度" => s.density.ctl_h = v,
                        "卡片间距" => s.density.gap = v,
                        "分栏间距" => s.density.pane_gap = v,
                        "表单行距" => s.density.row_gap = v,
                        "日志行圆角" => s.density.log_radius = v,
                        _ => s.density.log_pad_y = v,
                    })
                });
            },
        ));
    }
    content = content.child(section(
        "间距与密度",
        vec![density_box.into_any_element()],
        cx,
    ));

    // 细节开关
    let mut details = div()
        .id("cfg-details")
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(8.));
    let toggles = [
        ("卡片描边", density.card_border, "border"),
        ("卡片阴影", density.card_shadow, "shadow"),
        ("日志整行淡色底", density.log_tint, "tint"),
        ("胶囊按钮", density.pill_buttons, "pill"),
    ];
    for (label, value, key) in toggles {
        let m = model.clone();
        details = details.child(
            div()
                .id(ElementId::Name(format!("cfg-toggle-{key}").into()))
                .w(px(158.))
                .child(switch_row(
                    ElementId::Name(format!("cfg-sw-{key}").into()),
                    label,
                    value,
                    cx,
                    move |v, _, cx| {
                        m.update(cx, |m, cx| {
                            m.update_settings(cx, |s| match key {
                                "border" => s.density.card_border = v,
                                "shadow" => s.density.card_shadow = v,
                                "tint" => s.density.log_tint = v,
                                _ => s.density.pill_buttons = v,
                            })
                        });
                    },
                )),
        );
    }
    content = content.child(section("细节", vec![details.into_any_element()], cx));

    content = content.child(
        div().id("cfg-actions").flex().pt(px(8.)).child(
            StButton::new("cfg-reset-style")
                .ghost()
                .small()
                .label("恢复默认外观")
                .on_click(move |_, _, cx| {
                    m_reset.update(cx, |m, cx| m.apply_style_preset(StyleId::V3, cx));
                }),
        ),
    );

    content.into_any_element()
}

fn storage(model: &Entity<AppModel>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let settings = app.settings().clone();
    let defaults = app.default_dirs.clone();

    let dir_row =
        |label: &str, value: &str, default_path: &str, record: bool, cx: &App| -> AnyElement {
            let m_pick = model.clone();
            let m_reset = model.clone();
            let shown = if value.trim().is_empty() {
                default_path.to_string()
            } else {
                value.to_string()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(120.))
                                .text_size(px(12.))
                                .text_color(theme.colors.dim)
                                .child(label.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.5))
                                .text_color(if value.trim().is_empty() {
                                    theme.colors.dim_2
                                } else {
                                    theme.colors.text
                                })
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(shown),
                        )
                        .child(widgets::text_button(
                            ElementId::Name(format!("cfg-pick-{record}").into()),
                            "选择",
                            cx,
                            move |_, _, cx| {
                                m_pick.update(cx, |m, cx| m.pick_dir(record, cx));
                            },
                        ))
                        .when(!value.trim().is_empty(), |this| {
                            this.child(widgets::text_button(
                                ElementId::Name(format!("cfg-reset-dir-{record}").into()),
                                "重置",
                                cx,
                                move |_, _, cx| {
                                    m_reset.update(cx, |m, cx| {
                                        m.update_settings(cx, |s| {
                                            if record {
                                                s.record_dir.clear();
                                            } else {
                                                s.log_dir.clear();
                                            }
                                        })
                                    });
                                },
                            ))
                        }),
                )
                .child(hint(
                    if value.trim().is_empty() {
                        "默认目录（自动计算）"
                    } else {
                        "自定义目录"
                    },
                    cx,
                ))
                .into_any_element()
        };

    let m_manual = model.clone();
    let m_shortcut = model.clone();
    let m_lines = model.clone();

    div()
        .id("cfg-storage")
        .flex()
        .flex_col()
        .child(section(
            "文件路径",
            vec![
                dir_row(
                    "自动存盘日志目录",
                    &settings.log_dir,
                    &defaults.log_dir,
                    false,
                    cx,
                ),
                dir_row(
                    "录制文件目录",
                    &settings.record_dir,
                    &defaults.record_dir,
                    true,
                    cx,
                ),
                hint(
                    "留空时使用上面显示的默认路径；设置后只影响新写入的文件，已有日志不会自动迁移。",
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ))
        .child(section(
            "录制行为",
            vec![
                switch_row(
                    "cfg-record-manual",
                    "手动录制直接保存",
                    settings.record_direct_manual,
                    cx,
                    move |v, _, cx| {
                        m_manual.update(cx, |m, cx| {
                            m.update_settings(cx, |s| s.record_direct_manual = v)
                        });
                    },
                )
                .into_any_element(),
                switch_row(
                    "cfg-record-shortcut",
                    "快捷键录制直接保存",
                    settings.record_direct_shortcut,
                    cx,
                    move |v, _, cx| {
                        m_shortcut.update(cx, |m, cx| {
                            m.update_settings(cx, |s| s.record_direct_shortcut = v)
                        });
                    },
                )
                .into_any_element(),
                hint(
                    "开启时直接写入录制目录并使用默认文件名；关闭时弹出另存为对话框。",
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ))
        .child(section(
            "UI 日志缓冲",
            vec![
                number_row(
                    "cfg-log-max",
                    "缓冲行数",
                    settings.log_max_lines as f32,
                    100.,
                    10_000.,
                    100.,
                    " 行",
                    cx,
                    move |v, _, cx| {
                        let lines = v.round() as usize;
                        m_lines.update(cx, |m, cx| {
                            m.update_settings(cx, |s| s.log_max_lines = lines)
                        });
                    },
                )
                .into_any_element(),
                hint(
                    "仅影响界面保留的日志行数；超出后丢弃最早的行，落盘文件不受影响。",
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ))
        .into_any_element()
}

fn log_style(model: &Entity<AppModel>, cx: &App) -> AnyElement {
    let settings = model.read(cx).settings().clone();

    let m_font = model.clone();
    let m_invis = model.clone();

    let mut content = div().id("cfg-log").flex().flex_col().child(section(
        "显示",
        vec![
            number_row(
                "cfg-log-font",
                "日志字号",
                settings.log_font_size,
                10.,
                20.,
                0.5,
                "px",
                cx,
                move |v, _, cx| {
                    m_font.update(cx, |m, cx| m.update_settings(cx, |s| s.log_font_size = v));
                },
            )
            .into_any_element(),
            switch_row(
                "cfg-invis",
                "显示不可见字符",
                settings.invis,
                cx,
                move |v, _, cx| {
                    m_invis.update(cx, |m, cx| m.update_settings(cx, |s| s.invis = v));
                },
            )
            .into_any_element(),
        ],
        cx,
    ));

    // 标签配色：预览 + 前景 / 背景色板
    let mut rows = div().id("cfg-tags").flex().flex_col().gap(px(6.));
    for (label, fg, bg, fg_key, bg_key) in [
        (
            "TX",
            settings.tag_tx_fg.clone(),
            settings.tag_tx_bg.clone(),
            "tx-fg",
            "tx-bg",
        ),
        (
            "RX",
            settings.tag_rx_fg.clone(),
            settings.tag_rx_bg.clone(),
            "rx-fg",
            "rx-bg",
        ),
        (
            "SYS",
            settings.tag_sys_fg.clone(),
            settings.tag_sys_bg.clone(),
            "sys-fg",
            "sys-bg",
        ),
        (
            "LF",
            settings.lf_fg.clone(),
            settings.lf_bg.clone(),
            "lf-fg",
            "lf-bg",
        ),
        (
            "CR",
            settings.cr_fg.clone(),
            settings.cr_bg.clone(),
            "cr-fg",
            "cr-bg",
        ),
    ] {
        rows = rows.child(tag_color_row(model, label, &fg, &bg, fg_key, bg_key, cx));
    }
    content = content.child(section(
        "标签配色",
        vec![
            rows.into_any_element(),
            hint(
                "修改后日志里的标签会即时变化；LF 与 CR 已拆分为独立配色。",
                cx,
            )
            .into_any_element(),
        ],
        cx,
    ));

    content.into_any_element()
}

fn tag_color_row(
    model: &Entity<AppModel>,
    label: &str,
    fg: &str,
    bg: &str,
    fg_key: &'static str,
    bg_key: &'static str,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let mut fg_row = div().flex().gap(px(4.));
    for hex in TAG_FG {
        let m = model.clone();
        fg_row = fg_row.child(swatch(
            ElementId::Name(format!("tag-{fg_key}-{hex}").into()),
            hex,
            fg.eq_ignore_ascii_case(hex),
            cx,
            move |_, _, cx| {
                let hex = hex.to_string();
                m.update(cx, |m, cx| {
                    m.update_settings(cx, |s| match fg_key {
                        "tx-fg" => s.tag_tx_fg = hex,
                        "rx-fg" => s.tag_rx_fg = hex,
                        "sys-fg" => s.tag_sys_fg = hex,
                        "lf-fg" => s.lf_fg = hex,
                        _ => s.cr_fg = hex,
                    })
                });
            },
        ));
    }
    let mut bg_row = div().flex().gap(px(4.));
    for hex in TAG_BG {
        let m = model.clone();
        bg_row = bg_row.child(swatch(
            ElementId::Name(format!("tag-{bg_key}-{hex}").into()),
            hex,
            bg.eq_ignore_ascii_case(hex),
            cx,
            move |_, _, cx| {
                let hex = hex.to_string();
                m.update(cx, |m, cx| {
                    m.update_settings(cx, |s| match bg_key {
                        "tx-bg" => s.tag_tx_bg = hex,
                        "rx-bg" => s.tag_rx_bg = hex,
                        "sys-bg" => s.tag_sys_bg = hex,
                        "lf-bg" => s.lf_bg = hex,
                        _ => s.cr_bg = hex,
                    })
                });
            },
        ));
    }

    div()
        .id(ElementId::Name(format!("tag-row-{label}").into()))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(widgets::color_preview(label, fg, bg, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.colors.dim_2)
                        .child("前景"),
                )
                .child(fg_row),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.colors.dim_2)
                        .child("背景"),
                )
                .child(bg_row),
        )
        .into_any_element()
}

fn shortcuts(model: &Entity<AppModel>, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let shortcuts = app.settings().shortcuts.clone();
    let capturing = app.capturing;

    let mut grid = div()
        .id("cfg-shortcuts")
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.));
    for id in SHORTCUTS {
        let combo = shortcuts.get(&id).cloned().unwrap_or_default();
        let on = capturing == Some(id);
        let m = model.clone();
        let m_clear = model.clone();
        let m_reset = model.clone();
        let default = serialtools_core::types::default_shortcuts()
            .get(&id)
            .cloned()
            .unwrap_or_default();

        let keys = if on {
            widgets::hint("按下组合键…", cx).into_any_element()
        } else if combo.is_empty() {
            widgets::hint("未设置", cx).into_any_element()
        } else {
            let mut row = div().flex().items_center().gap(px(3.));
            for part in combo.split('+').filter(|p| !p.trim().is_empty()) {
                row = row.child(
                    div()
                        .px(px(5.))
                        .h(px(18.))
                        .flex()
                        .items_center()
                        .rounded(px(3.))
                        .bg(theme.colors.ctl)
                        .text_size(px(10.5))
                        .text_color(theme.colors.text)
                        .child(part.trim().to_string()),
                );
            }
            row.into_any_element()
        };

        grid = grid.child(
            div()
                .id(ElementId::Name(format!("cfg-sc-{id:?}").into()))
                .w(px(210.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(8.))
                .rounded(theme.metrics.radius_ctl)
                .bg(theme.colors.panel_2)
                .border_1()
                .border_color(if on {
                    theme.accent
                } else {
                    theme.colors.hairline
                })
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme.colors.hover))
                .on_click(move |_, _, cx| {
                    m.update(cx, |m, cx| m.begin_capture(id, cx));
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.colors.text)
                        .child(shortcut_label(id)),
                )
                .child(keys)
                .when(on, |this| {
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id(ElementId::Name(format!("cfg-sc-clear-{id:?}").into()))
                                    .px(px(6.))
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(3.))
                                    .text_size(px(11.))
                                    .text_color(theme.colors.dim)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(theme.colors.ctl_hover))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        m_clear.update(cx, |m, cx| m.clear_shortcut(id, cx));
                                    })
                                    .child("删除"),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(format!("cfg-sc-reset-{id:?}").into()))
                                    .px(px(6.))
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(3.))
                                    .text_size(px(11.))
                                    .text_color(theme.colors.dim)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(theme.colors.ctl_hover))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let default = default.clone();
                                        m_reset.update(cx, |m, cx| {
                                            m.update_settings(cx, |s| {
                                                s.shortcuts.insert(id, default);
                                            });
                                            m.capturing = None;
                                            cx.notify();
                                        });
                                    })
                                    .child("重置"),
                            ),
                    )
                }),
        );
    }

    let m_all = model.clone();
    div()
        .id("cfg-shortcuts-page")
        .flex()
        .flex_col()
        .child(section(
            "键盘快捷键",
            vec![
                grid.into_any_element(),
                hint(
                    "点击任一快捷键卡片，然后直接按下组合键；选中后可用「删除 / 重置」。",
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        ))
        .child(section(
            "鼠标操作（固定）",
            vec![div()
                .flex()
                .gap(px(6.))
                .child(mouse_hint("日志字号", "Ctrl + 滚轮", cx))
                .child(mouse_hint("重命名选项卡", "双击", cx))
                .into_any_element()],
            cx,
        ))
        .child(
            div()
                .flex()
                .pt(px(8.))
                .child(
                    StButton::new("cfg-reset-shortcuts")
                        .ghost()
                        .small()
                        .label("恢复默认快捷键")
                        .on_click(move |_, _, cx| {
                            m_all.update(cx, |m, cx| m.reset_shortcuts(cx));
                        }),
                )
                .into_any_element(),
        )
        .into_any_element()
}

fn mouse_hint(label: &str, keys: &str, cx: &App) -> AnyElement {
    let theme = cx.design();
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .w(px(180.))
        .rounded(theme.metrics.radius_ctl)
        .bg(theme.colors.panel_2)
        .border_1()
        .border_color(theme.colors.hairline)
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme.colors.text)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(theme.colors.dim_2)
                .child(keys.to_string()),
        )
        .into_any_element()
}
