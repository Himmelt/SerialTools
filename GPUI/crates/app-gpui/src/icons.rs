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

const EMPTY_DRAWER: &[u8] = include_bytes!("../assets/fluent/empty-drawer.svg");

/// 空抽屉（没有接口会话时的空状态图标）。
pub fn empty_drawer(size: f32) -> Svg {
    glyph(EMPTY_DRAWER, size)
}

const INFO: &[u8] = include_bytes!("../assets/fluent/info.svg");

/// 关于 / 信息图标。
pub fn info(size: f32) -> Svg {
    glyph(INFO, size)
}

const CLOUD_DOWNLOAD: &[u8] = include_bytes!("../assets/fluent/cloud-download.svg");

/// 检查更新图标（云朵 + 下载箭头）。
pub fn cloud_download(size: f32) -> Svg {
    glyph(CLOUD_DOWNLOAD, size)
}

const GITHUB: &[u8] = include_bytes!("../assets/fluent/github.svg");

/// GitHub 图标。
pub fn github(size: f32) -> Svg {
    glyph(GITHUB, size)
}

const ATOMGIT: &[u8] = include_bytes!("../assets/fluent/atomgit.svg");

/// AtomGit 图标（Simple Icons 官方字形）。
pub fn atomgit(size: f32) -> Svg {
    glyph(ATOMGIT, size)
}

const COPY: &[u8] = include_bytes!("../assets/fluent/copy.svg");

/// 复制图标（两张重叠的纸）。
pub fn copy(size: f32) -> Svg {
    glyph(COPY, size)
}

// ── 标题栏（20×20）──────────────────────────────────────────────────────

const LOGO: &[u8] = include_bytes!("../assets/fluent/logo.svg");
const MINIMIZE: &[u8] = include_bytes!("../assets/fluent/minimize.svg");
const MAXIMIZE: &[u8] = include_bytes!("../assets/fluent/maximize.svg");
const CLOSE: &[u8] = include_bytes!("../assets/fluent/close.svg");
const PANEL_LEFT: &[u8] = include_bytes!("../assets/fluent/panel-left.svg");
const PANEL_RIGHT: &[u8] = include_bytes!("../assets/fluent/panel-right.svg");
const RESTORE_BACK: &[u8] = include_bytes!("../assets/fluent/restore_back.svg");
const RESTORE_FRONT: &[u8] = include_bytes!("../assets/fluent/restore_front.svg");
const RESTORE_FRONT_EDGE: &[u8] = include_bytes!("../assets/fluent/restore_front_edge.svg");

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

/// 关闭窗口（Tauri2 的 `CloseIcon`）。
pub fn close(size: f32) -> Svg {
    glyph(CLOSE, size)
}

/// 收起 / 展开左侧栏（Tauri2 的 `PanelLeftIcon`）。
pub fn panel_left(size: f32) -> Svg {
    glyph(PANEL_LEFT, size)
}

/// 收起 / 展开右侧栏（Tauri2 的 `PanelRightIcon`）。
pub fn panel_right(size: f32) -> Svg {
    glyph(PANEL_RIGHT, size)
}

/// 还原窗口：后面那个大方框的描边。
///
/// Tauri2 的 `RestoreIcon` 是「后框描边 + 前框用面板色填充遮住交叉线」，
/// GPUI 的 `svg()` 只渲染单色 alpha 遮罩，一个 SVG 里做不了双色遮挡，
/// 所以拆成三层叠放（后框描边 → 前框实心 → 前框描边），见
/// `crate::title_bar::restore_icon`。
pub fn restore_back(size: f32) -> Svg {
    glyph(RESTORE_BACK, size)
}

/// 还原窗口：前面那个小方框的实心填充（用面板色画，遮住后框的交叉线）。
pub fn restore_front_fill(size: f32) -> Svg {
    glyph(RESTORE_FRONT, size)
}

/// 还原窗口：前面那个小方框的描边。
pub fn restore_front_edge(size: f32) -> Svg {
    glyph(RESTORE_FRONT_EDGE, size)
}

const KEYBOARD: &[u8] = include_bytes!("../assets/fluent/keyboard.svg");

/// 快捷键说明入口。
pub fn keyboard(size: f32) -> Svg {
    glyph(KEYBOARD, size)
}

// ── 连接参数区（20×20 / 12×12）─────────────────────────────────────────

const ARROW_CLOCKWISE: &[u8] = include_bytes!("../assets/fluent/arrow-clockwise.svg");
const EDIT: &[u8] = include_bytes!("../assets/fluent/edit.svg");
const CHEVRON_DOWN: &[u8] = include_bytes!("../assets/fluent/chevron-down.svg");
const CHECKMARK: &[u8] = include_bytes!("../assets/fluent/checkmark.svg");

/// 刷新（重新枚举串口）。
pub fn refresh(size: f32) -> Svg {
    glyph(ARROW_CLOCKWISE, size)
}

// ── 预设条目（24×24）────────────────────────────────────────────────────

const ARROW_LEFT: &[u8] = include_bytes!("../assets/fluent/arrow-left.svg");
const SEND: &[u8] = include_bytes!("../assets/fluent/send.svg");
const ARROW_REPEAT_ALL: &[u8] = include_bytes!("../assets/fluent/arrow-repeat-all.svg");
const DELETE: &[u8] = include_bytes!("../assets/fluent/delete.svg");

/// 填充到发送框。
pub fn fill(size: f32) -> Svg {
    glyph(ARROW_LEFT, size)
}

/// 发送一次。
pub fn send(size: f32) -> Svg {
    glyph(SEND, size)
}

/// 循环发送。
pub fn repeat(size: f32) -> Svg {
    glyph(ARROW_REPEAT_ALL, size)
}

/// 删除。
pub fn delete(size: f32) -> Svg {
    glyph(DELETE, size)
}

/// 铅笔（切换到自定义输入）。
pub fn pencil(size: f32) -> Svg {
    glyph(EDIT, size)
}

/// 下拉箭头（与 Tauri2 的 `chev` 同一路径）。
pub fn chevron_down(size: f32) -> Svg {
    glyph(CHEVRON_DOWN, size)
}

/// 选中标记（与 Tauri2 的 `tick` 同一路径）。
pub fn checkmark(size: f32) -> Svg {
    glyph(CHECKMARK, size)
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
const SUN: &[u8] = include_bytes!("../assets/fluent/sun.svg");
const MOON: &[u8] = include_bytes!("../assets/fluent/moon.svg");
const AUTO_THEME: &[u8] = include_bytes!("../assets/fluent/auto-theme.svg");

/// 亮色主题（太阳）。
pub fn sun(size: f32) -> Svg {
    glyph(SUN, size)
}

/// 暗色主题（月牙 + 左上两颗星）。
pub fn moon(size: f32) -> Svg {
    glyph(MOON, size)
}

/// 自动主题（左上小太阳 + 右下圆弧弯月）。
pub fn auto_theme(size: f32) -> Svg {
    glyph(AUTO_THEME, size)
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

const ALERT: &[u8] = include_bytes!("../assets/fluent/alert.svg");
const SHIELD_CHECK: &[u8] = include_bytes!("../assets/fluent/shield-check.svg");
const ARROW_DOWNLOAD: &[u8] = include_bytes!("../assets/fluent/arrow-download.svg");

/// 警告 / 错误提示三角。
pub fn alert(size: f32) -> Svg {
    glyph(ALERT, size)
}

/// 完整性校验盾牌。
pub fn shield_check(size: f32) -> Svg {
    glyph(SHIELD_CHECK, size)
}

/// 下载箭头。
pub fn arrow_download(size: f32) -> Svg {
    glyph(ARROW_DOWNLOAD, size)
}
