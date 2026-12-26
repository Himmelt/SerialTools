//! ????????????????????

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    /// 跟随系统：由外壳按当前系统外观决定亮色 / 暗色。
    Auto,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum StyleId {
    V1,
    V2,
    V3,
    V4,
}

/// 密度与细节：这些才是真正驱动外观的参数，风格预设只是把它们一次写好。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Density {
    /// 控件高度
    pub ctl_h: f32,
    /// 卡片/行间距
    pub gap: f32,
    /// 分栏间距
    pub pane_gap: f32,
    /// 表单行距
    pub row_gap: f32,
    /// 日志行圆角
    pub log_radius: f32,
    /// 日志行纵向内边距
    pub log_pad_y: f32,
    /// 卡片描边
    pub card_border: bool,
    /// 卡片阴影
    pub card_shadow: bool,
    /// 日志整行淡色底
    pub log_tint: bool,
    /// 方向标签实底
    pub tag_solid: bool,
    /// 胶囊按钮
    pub pill_buttons: bool,
}

impl Default for Density {
    fn default() -> Self {
        density_v3()
    }
}

/// 风格预设写入的全部外观参数：密度细节 + 主题色 + 圆角 + 明暗主题。
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleValues {
    pub theme: ThemeMode,
    /// 主题强调色，`#rrggbb`
    pub accent: String,
    pub radius: f32,
    #[serde(flatten)]
    pub density: Density,
}

impl Default for StyleValues {
    fn default() -> Self {
        values_v3()
    }
}

impl StyleValues {
    /// 取出密度部分。
    pub fn density(&self) -> Density {
        self.density.clone()
    }
}

#[derive(Clone, Debug)]
pub struct StylePreset {
    pub id: StyleId,
    pub name: &'static str,
    pub desc: &'static str,
    pub values: StyleValues,
}

/// 四套风格预设，数值与 `Tauri2/ui-react/src/types.ts` 的 `STYLE_PRESETS` 保持一致。
///
/// 用函数而非 `const`：元素里含 `String`，const 上下文无法构造。
pub fn style_presets() -> Vec<StylePreset> {
    vec![
        StylePreset {
            id: StyleId::V1,
            name: "极简白",
            desc: "无描边、直角、蓝色强调，靠阴影分层",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#2563eb".into(),
                radius: 0.0,
                density: Density {
                    ctl_h: 32.0,
                    gap: 12.0,
                    pane_gap: 8.0,
                    row_gap: 9.0,
                    log_radius: 0.0,
                    log_pad_y: 2.0,
                    card_border: false,
                    card_shadow: true,
                    log_tint: false,
                    tag_solid: false,
                    pill_buttons: false,
                },
            },
        },
        StylePreset {
            id: StyleId::V2,
            name: "柔和靛紫",
            desc: "大圆角、靛紫强调，日志整行淡色底，胶囊按钮",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#5b4be0".into(),
                radius: 20.0,
                density: Density {
                    ctl_h: 34.0,
                    gap: 14.0,
                    pane_gap: 8.0,
                    row_gap: 11.0,
                    log_radius: 8.0,
                    log_pad_y: 3.0,
                    card_border: false,
                    card_shadow: true,
                    log_tint: true,
                    tag_solid: false,
                    pill_buttons: true,
                },
            },
        },
        StylePreset {
            id: StyleId::V3,
            name: "石墨高对比",
            desc: "细描边、中等圆角、靛紫强调，方向标签为实底方块",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#5b4be0".into(),
                radius: 14.0,
                density: Density {
                    ctl_h: 28.0,
                    gap: 8.0,
                    pane_gap: 6.0,
                    row_gap: 7.0,
                    log_radius: 4.0,
                    log_pad_y: 1.0,
                    card_border: true,
                    card_shadow: false,
                    log_tint: false,
                    tag_solid: true,
                    pill_buttons: false,
                },
            },
        },
        StylePreset {
            id: StyleId::V4,
            name: "暗夜石墨",
            desc: "暗色底、细描边、亮紫强调，适合长时间暗光使用",
            values: StyleValues {
                theme: ThemeMode::Dark,
                accent: "#8879F7".into(),
                radius: 12.0,
                density: Density {
                    ctl_h: 30.0,
                    gap: 10.0,
                    pane_gap: 8.0,
                    row_gap: 8.0,
                    log_radius: 6.0,
                    log_pad_y: 2.0,
                    card_border: true,
                    card_shadow: false,
                    log_tint: true,
                    tag_solid: true,
                    pill_buttons: false,
                },
            },
        },
    ]
}

/// 「石墨高对比」（v3）的密度参数，也是全局默认值。
fn density_v3() -> Density {
    Density {
        ctl_h: 28.0,
        gap: 8.0,
        pane_gap: 6.0,
        row_gap: 7.0,
        log_radius: 4.0,
        log_pad_y: 1.0,
        card_border: true,
        card_shadow: false,
        log_tint: false,
        tag_solid: true,
        pill_buttons: false,
    }
}

/// 「石墨高对比」（v3）的完整外观参数，也是全局默认值。
pub(super) fn values_v3() -> StyleValues {
    StyleValues {
        theme: ThemeMode::Light,
        accent: "#5b4be0".into(),
        radius: 14.0,
        density: density_v3(),
    }
}
