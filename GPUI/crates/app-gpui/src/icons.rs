//! 界面图标：内嵌 Tauri2 用的同一批 Fluent / Office SVG。
//!
//! GPUI 的 `svg()` 按 **alpha 遮罩**渲染单色图标，实际颜色由外层的 `text_color`
//! 决定（见 `Window::paint_svg`），所以这里只存路径、不写死颜色；
//! 需要独立配色时在调用处 `.text_color(...)`。
//!
//! 图标来源与 `Tauri2/ui-react/src/components/{icons,TitleBar}.tsx` 完全一致
//! （Fluent UI System Icons / Office 365，MIT），改图标时两边一起改。

use gpui_kit::*;

fn glyph(data: &'static [u8], size: f32) -> Svg {
    svg().data(data).size(px(size))
}

// ── 侧栏（24×24）────────────────────────────────────────────────────────

const PLUG: &[u8] = include_bytes!("../assets/fluent/plug.svg");
const GLOBE: &[u8] = include_bytes!("../assets/fluent/globe.svg");
const SETTINGS: &[u8] = include_bytes!("../assets/fluent/settings.svg");
const ADD: &[u8] = include_bytes!("../assets/fluent/add.svg");

/// 串口会话图标。
pub fn plug(size: f32) -> Svg {
    glyph(PLUG, size)
}

/// 网络会话图标。
pub fn globe(size: f32) -> Svg {
    glyph(GLOBE, size)
}

/// 设置入口图标。
pub fn settings(size: f32) -> Svg {
    glyph(SETTINGS, size)
}

/// 新建会话图标。
pub fn add(size: f32) -> Svg {
    glyph(ADD, size)
}

// ── 标题栏（20×20）──────────────────────────────────────────────────────

const PANEL_LEFT: &[u8] = include_bytes!("../assets/fluent/panel-left.svg");
const PANEL_RIGHT: &[u8] = include_bytes!("../assets/fluent/panel-right.svg");
const SUN: &[u8] = include_bytes!("../assets/fluent/sun.svg");
const MOON: &[u8] = include_bytes!("../assets/fluent/moon.svg");

/// 展开 / 收起左栏。
pub fn panel_left(size: f32) -> Svg {
    glyph(PANEL_LEFT, size)
}

/// 展开 / 收起右栏。
pub fn panel_right(size: f32) -> Svg {
    glyph(PANEL_RIGHT, size)
}

/// 亮色主题。
pub fn sun(size: f32) -> Svg {
    glyph(SUN, size)
}

/// 暗色主题。
pub fn moon(size: f32) -> Svg {
    glyph(MOON, size)
}
