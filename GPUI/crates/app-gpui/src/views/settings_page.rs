//! 设置页：外观 / 数据与存储 / 日志外观 / 快捷键 / 关于五个页签。
//!
//! 行为参照 `Tauri2/ui-react/src/components/LeftColumn.tsx` 的 `ConfigPage`：
//! 改动即时生效并写入配置文件；外观页的四套风格预设只是把同一批密度参数
//! 一次写好，任何一项手改之后就不再匹配预设。
//!
//! 颜色用 `gpui-component` 的取色器（色板 + HSL 滑块 + 十六进制输入），
//! 数值项用滑块，与 Tauri2 的 `<input type="color">` / `<input type="range">` 对应；
//! 控件状态由 [`SettingsControls`] 持有，这里只负责摆放。

use std::rc::Rc;

use gpui_kit::component::color_picker::ColorPicker;
use gpui_kit::component::slider::Slider;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::types::{
    shortcut_label, style_presets, Settings, ShortcutId, StyleId, ThemeMode,
};

use crate::components::{switch_row_cfg, text_input, Card, StButton, SwitchRow};
use crate::model::{AppModel, SettingsTab};
use crate::theme::DesignTheme as _;
use crate::views::inputs::Inputs;
use crate::views::settings_controls::{ColorKey, SettingsControls, SliderKey};
use crate::views::widgets::{self, chip, hint, swatch};

/// 主题色候选（与 Tauri2 的 `ACCENTS` 一致）。
const ACCENTS: [&str; 6] = [
    "#2563eb", "#5b4be0", "#0f766e", "#e11d74", "#ea580c", "#334155",
];
/// 圆角快捷值。
const RADII: [f32; 5] = [0., 6., 10., 14., 20.];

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

/// 快捷键说明用的行：设置里的组合键 + 两条固定说明
/// （与 Tauri2 `TitleBar.tsx` 的 `shortcutRows` 一致）。
pub fn shortcut_rows(settings: &Settings) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = SHORTCUTS
        .iter()
        .map(|id| {
            (
                shortcut_label(*id).to_string(),
                settings.shortcuts.get(id).cloned().unwrap_or_default(),
            )
        })
        .collect();
    rows.push(("日志字号".into(), "Ctrl+滚轮".into()));
    rows.push(("重命名选项卡".into(), "双击".into()));
    rows
}

/// 渲染设置页主体（不含侧栏）。
pub fn render_settings_page(
    model: &Entity<AppModel>,
    inputs: &Rc<Inputs>,
    controls: &SettingsControls,
    cx: &App,
) -> AnyElement {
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
        SettingsTab::Appearance => appearance(model, inputs, controls, cx),
        SettingsTab::Storage => storage(model, controls, cx),
        SettingsTab::Log => log_style(model, controls, cx),
        SettingsTab::Shortcuts => shortcuts(model, cx),
        SettingsTab::About => about(cx),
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

/// 取色器按钮（色板 + HSL 滑块 + 十六进制输入，见 `gpui-component`）。
///
/// 状态由 [`SettingsControls`] 持有；还没创建好时渲染空占位，首帧之后就会补齐。
fn color_field(controls: &SettingsControls, key: ColorKey) -> AnyElement {
    match controls.color(key) {
        Some(state) => ColorPicker::new(state).into_any_element(),
        None => div().into_any_element(),
    }
}

/// 滑块一行：标签 + 滑块 + 数值（对应 Tauri2 的 `SliderRow`）。
fn slider_row(
    label: &str,
    key: SliderKey,
    settings: &serialtools_core::Settings,
    controls: &SettingsControls,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    let value = key.read(settings);
    let slider = controls
        .slider(key)
        .map(|state| Slider::new(state).into_any_element());

    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(24.))
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .text_size(px(12.))
                .text_color(theme.colors.dim)
                .whitespace_nowrap()
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(60.))
                .when_some(slider, |this, el| this.child(el)),
        )
        .child(
            div()
                .flex_none()
                .min_w(px(46.))
                .text_right()
                .text_size(px(11.5))
                .text_color(theme.colors.dim_2)
                .child(key.display(value)),
        )
        .into_any_element()
}

fn appearance(
    model: &Entity<AppModel>,
    inputs: &Rc<Inputs>,
    controls: &SettingsControls,
    cx: &App,
) -> AnyElement {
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
                &[("light", "浅色"), ("dark", "暗色"), ("auto", "自动")],
                match settings.theme {
                    ThemeMode::Light => "light",
                    ThemeMode::Dark => "dark",
                    ThemeMode::Auto => "auto",
                },
                cx,
                move |value, _, cx| {
                    let mode = match value {
                        "dark" => ThemeMode::Dark,
                        "auto" => ThemeMode::Auto,
                        _ => ThemeMode::Light,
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
    accents = accents.child(color_field(controls, ColorKey::Accent));
    accents = accents.child(
        div()
            .flex_1()
            .min_w(px(80.))
            .child(text_input(&inputs.accent, cx)),
    );
    content = content.child(section(
        "主题色",
        vec![
            accents.into_any_element(),
            hint("取色器可选任意颜色；色板与十六进制输入只是快捷方式。", cx).into_any_element(),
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
            slider_row("圆角半径", SliderKey::Radius, &settings, controls, cx),
            radii.into_any_element(),
        ],
        cx,
    ));

    // 密度
    let density = settings.density.clone();
    let mut density_box = div().id("cfg-density").flex().flex_col().gap(px(4.));
    for (label, key) in [
        ("控件高度", SliderKey::CtlH),
        ("卡片间距", SliderKey::Gap),
        ("分栏间距", SliderKey::PaneGap),
        ("表单行距", SliderKey::RowGap),
        ("日志行圆角", SliderKey::LogRadius),
        ("日志行内距", SliderKey::LogPadY),
    ] {
        density_box = density_box.child(slider_row(label, key, &settings, controls, cx));
    }
    content = content.child(section(
        "间距与密度",
        vec![density_box.into_any_element()],
        cx,
    ));

    // 细节开关（共用一个标签宽度，四个开关对齐）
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
    let sw_lbl =
        widgets::switch_label_width(&["卡片描边", "卡片阴影", "日志整行淡色底", "胶囊按钮"]);
    for (label, value, key) in toggles {
        let m = model.clone();
        details = details.child(
            div()
                .id(ElementId::Name(format!("cfg-toggle-{key}").into()))
                .w(px(158.))
                .child(switch_row_cfg(
                    SwitchRow {
                        id: ElementId::Name(format!("cfg-sw-{key}").into()),
                        label: label.into(),
                        checked: value,
                        disabled: false,
                        label_width: Some(sw_lbl),
                        tip: None,
                    },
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

fn storage(model: &Entity<AppModel>, controls: &SettingsControls, cx: &App) -> AnyElement {
    let theme = cx.design();
    let app = model.read(cx);
    let settings = app.settings().clone();
    let defaults = app.default_dirs.clone();

    let dir_row =
        |label: &str, value: &str, default_path: &str, record: bool, cx: &App| -> AnyElement {
            let m_pick = model.clone();
            let m_open = model.clone();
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
                        .child(widgets::text_button(
                            ElementId::Name(format!("cfg-open-{record}").into()),
                            "打开",
                            cx,
                            move |_, _, cx| {
                                m_open.update(cx, |m, cx| m.open_dir(record, cx));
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
    // 两个开关共用一个标签宽度，开关彼此对齐
    let record_sw_lbl = widgets::switch_label_width(&["手动录制直接保存", "快捷键录制直接保存"]);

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
                switch_row_cfg(
                    SwitchRow {
                        id: "cfg-record-manual".into(),
                        label: "手动录制直接保存".into(),
                        checked: settings.record_direct_manual,
                        disabled: false,
                        label_width: Some(record_sw_lbl),
                        tip: None,
                    },
                    cx,
                    move |v, _, cx| {
                        m_manual.update(cx, |m, cx| {
                            m.update_settings(cx, |s| s.record_direct_manual = v)
                        });
                    },
                )
                .into_any_element(),
                switch_row_cfg(
                    SwitchRow {
                        id: "cfg-record-shortcut".into(),
                        label: "快捷键录制直接保存".into(),
                        checked: settings.record_direct_shortcut,
                        disabled: false,
                        label_width: Some(record_sw_lbl),
                        tip: None,
                    },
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
                slider_row(
                    "缓冲行数",
                    SliderKey::LogMaxLines,
                    &settings,
                    controls,
                    cx,
                ),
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

fn log_style(model: &Entity<AppModel>, controls: &SettingsControls, cx: &App) -> AnyElement {
    let settings = model.read(cx).settings().clone();

    let mut content = div().id("cfg-log").flex().flex_col().child(section(
        "显示",
        vec![slider_row(
            "日志字号",
            SliderKey::LogFontSize,
            &settings,
            controls,
            cx,
        )],
        cx,
    ));

    // 标签配色：预览 + 前景 / 背景取色器
    let mut rows = div().id("cfg-tags").flex().flex_col().gap(px(6.));
    for (label, fg, bg, fg_key, bg_key) in [
        (
            "TX",
            settings.tag_tx_fg.clone(),
            settings.tag_tx_bg.clone(),
            ColorKey::TagTxFg,
            ColorKey::TagTxBg,
        ),
        (
            "RX",
            settings.tag_rx_fg.clone(),
            settings.tag_rx_bg.clone(),
            ColorKey::TagRxFg,
            ColorKey::TagRxBg,
        ),
        (
            "SYS",
            settings.tag_sys_fg.clone(),
            settings.tag_sys_bg.clone(),
            ColorKey::TagSysFg,
            ColorKey::TagSysBg,
        ),
        (
            "LF",
            settings.lf_fg.clone(),
            settings.lf_bg.clone(),
            ColorKey::LfFg,
            ColorKey::LfBg,
        ),
        (
            "CR",
            settings.cr_fg.clone(),
            settings.cr_bg.clone(),
            ColorKey::CrFg,
            ColorKey::CrBg,
        ),
    ] {
        rows = rows.child(tag_color_row(label, &fg, &bg, fg_key, bg_key, controls, cx));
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
    label: &str,
    fg: &str,
    bg: &str,
    fg_key: ColorKey,
    bg_key: ColorKey,
    controls: &SettingsControls,
    cx: &App,
) -> AnyElement {
    let theme = cx.design();
    // 前景 / 背景各一个取色器（与 Tauri2 的两个 `<input type="color">` 对应）
    let field = |title: &'static str, key: ColorKey| {
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme.colors.dim_2)
                    .child(title),
            )
            .child(color_field(controls, key))
    };

    div()
        .id(ElementId::Name(format!("tag-row-{label}").into()))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(widgets::color_preview(label, fg, bg, cx))
        .child(field("前景", fg_key))
        .child(field("背景", bg_key))
        .child(
            div()
                .text_size(px(11.))
                .text_color(theme.colors.dim_2)
                .child(format!("{fg} / {bg}")),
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

fn about(cx: &App) -> AnyElement {
    let theme = cx.design();
    div()
        .id("cfg-about-page")
        .flex()
        .flex_col()
        .child(section(
            "关于",
            vec![div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.colors.text)
                        .child("SerialTools"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.colors.dim)
                        .child(format!("版本 {}", env!("CARGO_PKG_VERSION"))),
                )
                .child(hint("串口 / TCP / UDP 调试与日志记录工具。", cx))
                .into_any_element()],
            cx,
        ))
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
