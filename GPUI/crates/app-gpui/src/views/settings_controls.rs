//! 设置页的颜色选择器与数值滑块状态。
//!
//! `ColorPickerState` 需要 `Window` 才能创建（内部有十六进制输入框），而设置页只是
//! 一个渲染函数（`&App`），所以这些状态由 `AppShell` 在首次绘制设置页时创建、之后逐帧复用。
//! 订阅在创建时一并注册：控件变化 → 写回 `AppModel` → 设置页重绘。
//!
//! `SliderState` 本身不需要窗口，但同样放在这里统一管理与同步，避免设置页自己持有状态。

use std::collections::HashMap;

use gpui_kit::component::color_picker::{ColorPickerEvent, ColorPickerState};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::*;

use serialtools_core::types::Settings;

use crate::model::AppModel;

/// 设置页里可编辑的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorKey {
    Accent,
    TagTxFg,
    TagTxBg,
    TagRxFg,
    TagRxBg,
    TagSysFg,
    TagSysBg,
    LfFg,
    LfBg,
    CrFg,
    CrBg,
}

impl ColorKey {
    /// 全部颜色（顺序与设置页摆放一致）。
    pub const ALL: [ColorKey; 11] = [
        ColorKey::Accent,
        ColorKey::TagTxFg,
        ColorKey::TagTxBg,
        ColorKey::TagRxFg,
        ColorKey::TagRxBg,
        ColorKey::TagSysFg,
        ColorKey::TagSysBg,
        ColorKey::LfFg,
        ColorKey::LfBg,
        ColorKey::CrFg,
        ColorKey::CrBg,
    ];

    /// 当前设置里的颜色值（`#rrggbb`）。
    pub fn read(self, settings: &Settings) -> &str {
        match self {
            ColorKey::Accent => &settings.accent,
            ColorKey::TagTxFg => &settings.tag_tx_fg,
            ColorKey::TagTxBg => &settings.tag_tx_bg,
            ColorKey::TagRxFg => &settings.tag_rx_fg,
            ColorKey::TagRxBg => &settings.tag_rx_bg,
            ColorKey::TagSysFg => &settings.tag_sys_fg,
            ColorKey::TagSysBg => &settings.tag_sys_bg,
            ColorKey::LfFg => &settings.lf_fg,
            ColorKey::LfBg => &settings.lf_bg,
            ColorKey::CrFg => &settings.cr_fg,
            ColorKey::CrBg => &settings.cr_bg,
        }
    }

    fn write(self, settings: &mut Settings, hex: String) {
        match self {
            ColorKey::Accent => settings.accent = hex,
            ColorKey::TagTxFg => settings.tag_tx_fg = hex,
            ColorKey::TagTxBg => settings.tag_tx_bg = hex,
            ColorKey::TagRxFg => settings.tag_rx_fg = hex,
            ColorKey::TagRxBg => settings.tag_rx_bg = hex,
            ColorKey::TagSysFg => settings.tag_sys_fg = hex,
            ColorKey::TagSysBg => settings.tag_sys_bg = hex,
            ColorKey::LfFg => settings.lf_fg = hex,
            ColorKey::LfBg => settings.lf_bg = hex,
            ColorKey::CrFg => settings.cr_fg = hex,
            ColorKey::CrBg => settings.cr_bg = hex,
        }
    }
}

/// 设置页里的数值滑块（范围与 Tauri2 的 `SliderRow` 一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SliderKey {
    Radius,
    CtlH,
    Gap,
    PaneGap,
    RowGap,
    LogRadius,
    LogPadY,
    LogFontSize,
    LogMaxLines,
}

impl SliderKey {
    pub const ALL: [SliderKey; 9] = [
        SliderKey::Radius,
        SliderKey::CtlH,
        SliderKey::Gap,
        SliderKey::PaneGap,
        SliderKey::RowGap,
        SliderKey::LogRadius,
        SliderKey::LogPadY,
        SliderKey::LogFontSize,
        SliderKey::LogMaxLines,
    ];

    /// (min, max, step)。
    pub fn range(self) -> (f32, f32, f32) {
        match self {
            SliderKey::Radius => (0., 24., 1.),
            SliderKey::CtlH => (24., 40., 1.),
            SliderKey::Gap => (4., 20., 1.),
            SliderKey::PaneGap => (4., 14., 1.),
            SliderKey::RowGap => (4., 18., 1.),
            SliderKey::LogRadius => (0., 12., 1.),
            SliderKey::LogPadY => (0., 6., 1.),
            SliderKey::LogFontSize => (10., 20., 0.5),
            SliderKey::LogMaxLines => (100., 10_000., 100.),
        }
    }

    /// 当前值。
    pub fn read(self, settings: &Settings) -> f32 {
        match self {
            SliderKey::Radius => settings.radius,
            SliderKey::CtlH => settings.density.ctl_h,
            SliderKey::Gap => settings.density.gap,
            SliderKey::PaneGap => settings.density.pane_gap,
            SliderKey::RowGap => settings.density.row_gap,
            SliderKey::LogRadius => settings.density.log_radius,
            SliderKey::LogPadY => settings.density.log_pad_y,
            SliderKey::LogFontSize => settings.log_font_size,
            SliderKey::LogMaxLines => settings.log_max_lines as f32,
        }
    }

    /// 写回设置；整数类参数按步进取整。
    fn write(self, settings: &mut Settings, value: f32) {
        match self {
            SliderKey::Radius => settings.radius = value,
            SliderKey::CtlH => settings.density.ctl_h = value,
            SliderKey::Gap => settings.density.gap = value,
            SliderKey::PaneGap => settings.density.pane_gap = value,
            SliderKey::RowGap => settings.density.row_gap = value,
            SliderKey::LogRadius => settings.density.log_radius = value,
            SliderKey::LogPadY => settings.density.log_pad_y = value,
            SliderKey::LogFontSize => settings.log_font_size = value,
            SliderKey::LogMaxLines => settings.log_max_lines = value.round().max(0.) as usize,
        }
    }

    /// 显示文本（`px` / `行`）。
    pub fn display(self, value: f32) -> String {
        match self {
            SliderKey::LogFontSize => format!("{value:.1}px"),
            SliderKey::LogMaxLines => format!("{} 行", value.round() as i64),
            _ => format!("{}px", value.round() as i64),
        }
    }
}

/// 颜色选择器 + 数值滑块的实体注册表。
#[derive(Default)]
pub struct SettingsControls {
    colors: HashMap<ColorKey, Entity<ColorPickerState>>,
    sliders: HashMap<SliderKey, Entity<SliderState>>,
    subs: Vec<Subscription>,
}

impl SettingsControls {
    pub fn new() -> Self {
        Self::default()
    }

    /// 第一次显示设置页时创建全部控件状态并订阅变化。
    ///
    /// 泛型 `H` 是持有本结构的宿主（`AppShell`），订阅回调只需要改写 `AppModel`。
    pub fn ensure<H: 'static>(
        &mut self,
        model: &Entity<AppModel>,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        let settings = model.read(cx).settings().clone();

        for key in ColorKey::ALL {
            if self.colors.contains_key(&key) {
                continue;
            }
            let state = cx.new(|cx| ColorPickerState::new(window, cx));
            let value = hsla_of(key.read(&settings));
            state.update(cx, |state, cx| state.set_value(value, window, cx));

            let host = model.clone();
            let sub = cx.subscribe_in(
                &state,
                window,
                move |_host, _state, ev: &ColorPickerEvent, _window, cx| {
                    check_color_event(&host, key, ev, cx);
                },
            );
            self.subs.push(sub);
            self.colors.insert(key, state);
        }

        for key in SliderKey::ALL {
            if self.sliders.contains_key(&key) {
                continue;
            }
            let (min, max, step) = key.range();
            let value = key.read(&settings);
            let state = cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(step)
                    .default_value(value)
            });

            let host = model.clone();
            let sub = cx.subscribe_in(
                &state,
                window,
                move |_host, _state, ev: &SliderEvent, _window, cx| {
                    let value = match ev {
                        SliderEvent::Change(value) | SliderEvent::Release(value) => *value,
                    };
                    let SliderValue::Single(value) = value else {
                        return;
                    };
                    host.update(cx, |m, cx| m.update_settings(cx, |s| key.write(s, value)));
                },
            );
            self.subs.push(sub);
            self.sliders.insert(key, state);
        }
    }

    /// 把设置值同步回控件（外部改动：风格预设、十六进制输入、主题切换…）。
    pub fn sync(&mut self, settings: &Settings, window: &mut Window, cx: &mut App) {
        for (key, state) in &self.colors {
            let want = hsla_of(key.read(settings));
            let current = state.read(cx).value().map(hex_of);
            if current.as_deref() != Some(hex_of(want).as_str()) {
                state.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
        for (key, state) in &self.sliders {
            let want = key.read(settings);
            let current = match state.read(cx).value() {
                SliderValue::Single(value) => value,
                SliderValue::Range(start, _) => start,
            };
            if (current - want).abs() > 1e-3 {
                state.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }
    }

    pub fn color(&self, key: ColorKey) -> Option<&Entity<ColorPickerState>> {
        self.colors.get(&key)
    }

    pub fn slider(&self, key: SliderKey) -> Option<&Entity<SliderState>> {
        self.sliders.get(&key)
    }
}

/// 颜色选择器事件：提交了新颜色就转成 `#rrggbb` 写回设置。
fn check_color_event(model: &Entity<AppModel>, key: ColorKey, ev: &ColorPickerEvent, cx: &mut App) {
    let ColorPickerEvent::Change(Some(color)) = ev else {
        return;
    };
    let hex = hex_of(*color);
    model.update(cx, |m, cx| m.update_settings(cx, |s| key.write(s, hex)));
}

/// `#rrggbb` → [`Hsla`]；非法值回退到透明黑（设置里一般不会出现）。
fn hsla_of(hex: &str) -> Hsla {
    Rgba::try_from(hex)
        .map(Hsla::from)
        .unwrap_or_else(|_| hsla(0., 0., 0., 1.))
}

/// [`Hsla`] → `#rrggbb`（忽略透明度，主题配置只存不透明色）。
fn hex_of(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`：父模块的 `use gpui_kit::*` 会把 GPUI 的 `test` 属性宏
    // 带进来，遮蔽内置的 `#[test]`（宏展开时递归爆栈）。
    use super::{hex_of, hsla_of, ColorKey, SliderKey};
    use serialtools_core::types::Settings;

    #[test]
    fn hex_roundtrip_is_stable() {
        for hex in ["#5b4be0", "#000000", "#ffffff", "#0f766e"] {
            assert_eq!(hex_of(hsla_of(hex)), hex);
        }
    }

    #[test]
    fn color_keys_cover_settings_fields() {
        let mut settings = Settings::default();
        for key in ColorKey::ALL {
            key.write(&mut settings, "#123456".into());
            assert_eq!(key.read(&settings), "#123456");
        }
    }

    #[test]
    fn slider_ranges_are_sane() {
        for key in SliderKey::ALL {
            let (min, max, step) = key.range();
            assert!(min < max, "{key:?}");
            assert!(step > 0., "{key:?}");
            let value = key.read(&Settings::default());
            assert!(
                (min..=max).contains(&value),
                "{key:?} 默认值 {value} 超出 {min}..={max}"
            );
        }
    }

    #[test]
    fn slider_writes_back_and_roundtrips() {
        let mut settings = Settings::default();
        for key in SliderKey::ALL {
            let (_, max, step) = key.range();
            let value = (max / step).floor() * step;
            key.write(&mut settings, value);
            assert!((key.read(&settings) - value).abs() < 1e-3, "{key:?}");
        }
    }
}
