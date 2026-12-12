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
const HISTORY: &[u8] = include_bytes!("../assets/fluent/history.svg");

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

/// 历史日志入口图标。
pub fn history(size: f32) -> Svg {
    glyph(HISTORY, size)
}

// ── 标题栏（20×20）──────────────────────────────────────────────────────

const LOGO: &[u8] = include_bytes!("../assets/fluent/logo.svg");
const PANEL_LEFT: &[u8] = include_bytes!("../assets/fluent/panel-left.svg");
const MINIMIZE: &[u8] = include_bytes!("../assets/fluent/minimize.svg");
const MAXIMIZE: &[u8] = include_bytes!("../assets/fluent/maximize.svg");
const RESTORE: &[u8] = include_bytes!("../assets/fluent/restore.svg");

/// 应用标记（S 形描边，与 Tauri2 的 `LogoMark` 同一路径）。
pub fn logo(size: f32) -> Svg {
    glyph(LOGO, size)
}

/// 最小化窗口。
pub fn minimize(size: f32) -> Svg {
    glyph(MINIMIZE, size)
}

/// 最大化窗口。
pub fn maximize(size: f32) -> Svg {
    glyph(MAXIMIZE, size)
}

/// 还原窗口。
pub fn restore(size: f32) -> Svg {
    glyph(RESTORE, size)
}

const KEYBOARD: &[u8] = include_bytes!("../assets/fluent/keyboard.svg");

/// 快捷键说明入口。
pub fn keyboard(size: f32) -> Svg {
    glyph(KEYBOARD, size)
}

// ── 日志工具栏的显示开关 ────────────────────────────────────────────────

const FILTER: &[u8] = include_bytes!("../assets/fluent/filter.svg");
const WRAP: &[u8] = include_bytes!("../assets/fluent/wrap.svg");
const INVIS: &[u8] = include_bytes!("../assets/fluent/invis.svg");
const CLOCK: &[u8] = include_bytes!("../assets/fluent/clock.svg");

/// 只显示命中行。
pub fn filter(size: f32) -> Svg {
    glyph(FILTER, size)
}

/// 自动换行。
pub fn wrap(size: f32) -> Svg {
    glyph(WRAP, size)
}

/// 不可见字符标签。
pub fn invis(size: f32) -> Svg {
    glyph(INVIS, size)
}

/// 显示时间戳。
pub fn clock(size: f32) -> Svg {
    glyph(CLOCK, size)
}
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

// ── 日志工具栏（20×20）──────────────────────────────────────────────────

const PAUSE: &[u8] = include_bytes!("../assets/fluent/pause.svg");
const PLAY: &[u8] = include_bytes!("../assets/fluent/play.svg");
const OPEN: &[u8] = include_bytes!("../assets/fluent/open.svg");
const EXPORT: &[u8] = include_bytes!("../assets/fluent/export.svg");
const RECORD: &[u8] = include_bytes!("../assets/fluent/record.svg");
const STOP: &[u8] = include_bytes!("../assets/fluent/stop.svg");
const CLEAR: &[u8] = include_bytes!("../assets/fluent/clear.svg");

/// 暂停显示。
pub fn pause(size: f32) -> Svg {
    glyph(PAUSE, size)
}

/// 继续显示。
pub fn play(size: f32) -> Svg {
    glyph(PLAY, size)
}

/// 用系统关联程序打开日志文件。
pub fn open(size: f32) -> Svg {
    glyph(OPEN, size)
}

/// 导出日志。
pub fn export(size: f32) -> Svg {
    glyph(EXPORT, size)
}

/// 开始录制。
pub fn record(size: f32) -> Svg {
    glyph(RECORD, size)
}

/// 停止录制。
pub fn stop(size: f32) -> Svg {
    glyph(STOP, size)
}

/// 清空日志。
pub fn clear(size: f32) -> Svg {
    glyph(CLEAR, size)
}
