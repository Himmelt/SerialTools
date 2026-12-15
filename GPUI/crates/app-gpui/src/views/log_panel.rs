//! 日志面板：虚拟列表渲染 + 16 ms 批量刷新 + 贴底滚动。
//!
//! 行为参照 `Tauri2/ui-react/src/components/LogPanel.tsx`，并针对 GPUI 重做三点：
//!
//! - **行高取整**：`line_h = round(log_font_size * 1.55)`（与 Tauri2 的 `--ln-lh` 同源），
//!   行元素再显式 `.h(px(声明高度))`，保证「声明尺寸 == 实际尺寸」。
//!   `VirtualList` 按声明尺寸定位每一行，尺寸不一致会直接导致行重叠。
//! - **滚动位置取整**：贴底与截断补偿写入的偏移一律向零取整。
//!   小数偏移会让整块文字每帧按新的亚像素相位重栅格化，表现为行级抖动
//!   （Tauri2 的 `1a271b2` 修的就是这个）。
//! - **批量刷新**：后台线程只往 [`LogInbox`] 里塞行，UI 线程每
//!   [`FLUSH_WINDOW`] 取一次、合并成一次 `cx.notify()`。
//!
//! `item_sizes` 的维护策略见 [`LogPanel::sync_sizes`]。

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::async_util::Receiver;
use gpui_kit::base::{
    v_virtual_list, ScrollableMask, Scrollbar, ScrollbarMode, VirtualListScrollHandle,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::event::RxBatch;
use serialtools_core::search::{SearchFlag, SearchOptions, SearchQuery};
use serialtools_core::types::{LineDir, LogLine, RecvOptions, Settings, ThemeMode};

use crate::components::{search_input, HintExt};
use crate::icons;
use crate::model::AppModel;
use crate::theme::{mono_family, DesignTheme as _};

use super::filter_index::FilterIndex;
use super::log_buffer::{AppendOutcome, LogBuffer};
use super::log_inbox::LogInbox;
use super::log_selection::{LogSelection, Pos};

/// 合并窗口：约 60 fps。窗口内到达的所有批次合成一次刷新。
pub const FLUSH_WINDOW: Duration = Duration::from_millis(16);
/// 距底部多少像素以内算「贴底」（与 Tauri2 的 `< 60` 一致）。
pub const STICK_THRESHOLD_PX: f32 = 60.0;
/// 行高 = 字号 × 该系数，取整（与 Tauri2 的 `--ln-lh` 同源）。
pub const LINE_HEIGHT_RATIO: f32 = 1.55;
/// 等宽字体字符宽度占字号的估算比例（仅用于换行模式估算行高）。
pub const CHAR_WIDTH_RATIO: f32 = 0.6;
/// 行内左右内边距（与 Tauri2 的 `--ln-pad: {logPadY}px 8px` 一致）。
const ROW_PAD_X: f32 = 8.0;
/// 时间戳与方向标签、标签与正文之间的间距（`.ln { gap: 8px }`）。
const ROW_GAP: f32 = 8.0;
/// 时间戳固定 12 个字符宽（`HH:MM:SS.mmm`）。
const TS_CHARS: f32 = 12.0;
/// 拖动选区时，指针进入视口上下这么多像素内就开始自动滚动。
const EDGE_SCROLL_PX: f32 = 20.0;
/// 自动滚动每个心跳移动的像素（16 ms 一跳，约 500 px/s）。
const EDGE_SCROLL_STEP_PX: f32 = 8.0;

// ── 调色板 ──────────────────────────────────────────────────────────────

/// 日志区用到的非配置色。取值与 `Tauri2/ui-react/src/styles/tokens.css` 对齐；
/// 标签 / CR / LF / 不可见字符的配色**不在这里**，直接读 `Settings`。
#[derive(Clone, Copy, Debug)]
pub struct LogPalette {
    /// 日志区底色
    pub panel: Hsla,
    /// 正文文字色
    pub text: Hsla,
    /// 时间戳文字色（`--dim-2`）
    pub dim: Hsla,
    /// SYS 行文字色（`--sys`）
    pub sys: Hsla,
    /// 暂停提示文字色（`--warn`）
    pub hint: Hsla,
}

impl LogPalette {
    /// 按明暗主题取默认配色。
    pub fn for_theme(theme: ThemeMode) -> Self {
        match theme {
            ThemeMode::Light => Self {
                panel: color("#ffffff"),
                text: color("#1c2130"),
                dim: color("#9aa2b1"),
                sys: color("#6b7385"),
                hint: color("#d97706"),
            },
            ThemeMode::Dark => Self {
                panel: color("#1a1d25"),
                text: color("#e3e7ef"),
                dim: color("#6a7385"),
                sys: color("#8b94a6"),
                hint: color("#f59e0b"),
            },
        }
    }
}

/// 解析 `#rrggbb`；解析失败回退到 `fallback`，再失败则用透明黑。
fn parse_color(value: &str, fallback: &str) -> Hsla {
    Rgba::try_from(value)
        .or_else(|_| Rgba::try_from(fallback))
        .map(Hsla::from)
        .unwrap_or_default()
}

fn color(hex: &str) -> Hsla {
    parse_color(hex, "#000000")
}

// ── 行样式 ──────────────────────────────────────────────────────────────

/// 一行渲染要用到的全部度量与配色；只在设置变化时重算，不在每帧解析颜色字符串。
#[derive(Clone, Copy, Debug)]
struct RowStyle {
    font_size: f32,
    /// 取整后的行高（不含上下内边距）
    line_h: f32,
    pad_y: f32,
    radius: f32,
    tag_font: f32,
    tag_w: f32,
    /// 方向标签前景 / 背景，下标见 [`dir_ix`]
    tag_fg: [Hsla; 3],
    tag_bg: [Hsla; 3],
    /// 整行淡色底（`density.log_tint`），关闭时为 `None`
    tint: [Option<Hsla>; 3],
    tag_solid: bool,
    lf_fg: Hsla,
    lf_bg: Hsla,
    cr_fg: Hsla,
    cr_bg: Hsla,
    invis_fg: Hsla,
    invis_bg: Hsla,
    /// 搜索命中片段底色（主题强调色 28%，与 `--ring` 一致）
    hit: Hsla,
    /// 选区底色（主题强调色 22%，比搜索命中淡一档）
    sel: Hsla,
}

impl RowStyle {
    fn new(settings: &Settings) -> Self {
        let font_size = settings.log_font_size.clamp(8.0, 40.0);
        let line_h = (font_size * LINE_HEIGHT_RATIO).round().max(1.0);
        let tag_font = font_size * 0.88;
        let tint_alpha = match settings.theme {
            ThemeMode::Light => 0.08,
            ThemeMode::Dark => 0.12,
        };
        let tag_fg = [
            parse_color(&settings.tag_rx_fg, "#0f766e"),
            parse_color(&settings.tag_tx_fg, "#5b4be0"),
            parse_color(&settings.tag_sys_fg, "#6b7385"),
        ];
        let tag_bg = [
            parse_color(&settings.tag_rx_bg, "#e6f5f3"),
            parse_color(&settings.tag_tx_bg, "#eef0ff"),
            parse_color(&settings.tag_sys_bg, "#eef0f3"),
        ];
        let tint = if settings.density.log_tint {
            [
                Some(Hsla {
                    a: tint_alpha,
                    ..tag_fg[0]
                }),
                Some(Hsla {
                    a: tint_alpha,
                    ..tag_fg[1]
                }),
                None,
            ]
        } else {
            [None, None, None]
        };
        Self {
            font_size,
            line_h,
            pad_y: settings.density.log_pad_y.max(0.0),
            radius: settings.density.log_radius.max(0.0),
            tag_font,
            tag_w: (2.8 * tag_font).max(30.0),
            tag_fg,
            tag_bg,
            tint,
            tag_solid: settings.density.tag_solid,
            lf_fg: parse_color(&settings.lf_fg, "#f59e0b"),
            lf_bg: parse_color(&settings.lf_bg, "#3b2f14"),
            cr_fg: parse_color(&settings.cr_fg, "#f59e0b"),
            cr_bg: parse_color(&settings.cr_bg, "#3b2f14"),
            invis_fg: parse_color(&settings.invis_tag_fg, "#f59e0b"),
            invis_bg: parse_color(&settings.invis_tag_bg, "#3b2f14"),
            hit: Hsla {
                a: 0.28,
                ..parse_color(&settings.accent, "#5b4be0")
            },
            sel: Hsla {
                a: 0.22,
                ..parse_color(&settings.accent, "#5b4be0")
            },
        }
    }

    /// 单行（不折行）时的行盒高度。
    fn base_row_h(&self) -> f32 {
        self.line_h + 2.0 * self.pad_y
    }

    /// 不可见字符标签的前景 / 背景色（`LF` / `CR` 单独配色，其余共用一套）。
    fn tag_colors(&self, label: &str) -> (Hsla, Hsla) {
        match label {
            "LF" => (self.lf_fg, self.lf_bg),
            "CR" => (self.cr_fg, self.cr_bg),
            _ => (self.invis_fg, self.invis_bg),
        }
    }
}

/// 方向在配色数组里的下标。
pub(crate) fn dir_ix(dir: LineDir) -> usize {
    match dir {
        LineDir::Rx => 0,
        LineDir::Tx => 1,
        LineDir::Sys => 2,
    }
}

pub(crate) fn dir_label(dir: LineDir) -> &'static str {
    match dir {
        LineDir::Rx => "RX",
        LineDir::Tx => "TX",
        LineDir::Sys => "SYS",
    }
}

// ── 文本工具 ────────────────────────────────────────────────────────────

/// 正文：SYS 行恒用文本，其余按 hex 开关取用 core 算好的结果。
///
/// 独立成函数（而不是方法）是为了在维护过滤表时只借用 `buffer` / `search`，
/// 与 `&mut FilterIndex` 的借用互不冲突。
pub(crate) fn body_of(line: &LogLine, hex: bool) -> &str {
    match line.dir {
        LineDir::Sys => &line.text,
        _ if hex => &line.hex_text,
        _ => &line.text,
    }
}

/// 把不可见字符换成可读标签：CR / LF / TAB / NUL / ESC / BEL / `0xHH`。
///
/// 与 `LogPanel.tsx` 的 `invisParts` 逐条对齐。
pub(crate) fn invis_parts(text: &str) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        let code = ch as u32;
        let tag = match ch {
            '\r' => Some("CR".to_string()),
            '\n' => Some("LF".to_string()),
            '\t' => Some("TAB".to_string()),
            '\0' => Some("NUL".to_string()),
            '\u{1b}' => Some("ESC".to_string()),
            '\u{7}' => Some("BEL".to_string()),
            _ if code < 0x20 || code == 0x7f => Some(format!("0x{code:02X}")),
            _ => None,
        };
        match tag {
            Some(tag) => {
                if !buf.is_empty() {
                    out.push((false, std::mem::take(&mut buf)));
                }
                out.push((true, tag));
            }
            None => buf.push(ch),
        }
    }
    if !buf.is_empty() {
        out.push((false, buf));
    }
    out
}

/// 一个字符在等宽字体里的宽度，以字号为单位。
///
/// 只用于估算内容区宽度（关闭自动换行时的横向滚动范围）：宁可略宽一点，
/// 也不要窄到把行尾裁掉。
fn char_em(ch: char) -> f32 {
    if ch.is_ascii() {
        CHAR_WIDTH_RATIO
    } else if is_wide_char(ch) {
        1.0
    } else {
        CHAR_WIDTH_RATIO * 1.2
    }
}

/// 东亚宽字符（中日韩、假名、全角标点、emoji）约占两个 ASCII 字符的宽度。
fn is_wide_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x3FFFD
    )
}

/// 一个硬换行段的度量：字符数与像素宽度。
///
/// 关闭断帧时一条接收记录可能累积多行文本，行高必须按段累加，
/// 因此度量结果不是单个标量而是一组分段。
#[derive(Clone, Copy, Debug, Default)]
struct TextLineMetric {
    chars: f32,
    width: f32,
}

/// 按 `\n` 把显示文本拆成硬换行段并逐段度量。
///
/// GPUI 的文本布局把 `\n` 当真正的换行，行高估算也必须按段累加；
/// 否则「一段连续接收累积成一条记录」时声明高度小于实际内容，后几行会被裁掉。
fn hard_line_metrics(text: &str, font_size: f32) -> Vec<TextLineMetric> {
    let mut out = vec![TextLineMetric::default()];
    for ch in text.chars() {
        if ch == '\n' {
            out.push(TextLineMetric::default());
            continue;
        }
        if let Some(last) = out.last_mut() {
            last.chars += 1.0;
            last.width += char_em(ch) * font_size;
        }
    }
    // 末尾换行（接收帧常以 \r\n 结束）不额外算一行：否则每行底部都多出一条空白，
    // 视觉上就是「行与行之间多了一个空行」。真正的空行（`\n\n`）仍会保留一行。
    if out.len() > 1 && text.ends_with('\n') {
        out.pop();
    }
    out
}

/// 一行正文的渲染数据：显示文本 + 按顺序排列的高亮区间。
struct BodyRender {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

/// 按 `\n` 拆硬换行段，返回（段起始字节, 段文本）。行尾的 `\n` 不产生空段，
/// 与 [`hard_line_metrics`] 的取舍保持一致。
fn hard_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (ix, ch) in text.char_indices() {
        if ch == '\n' {
            out.push((start, &text[start..ix]));
            start = ix + 1;
        }
    }
    if start < text.len() {
        out.push((start, &text[start..]));
    }
    out
}

/// 段内命中：`x` 是相对**该视觉行起点**的像素偏移，返回段内字节偏移。
///
/// `skip` 是这条视觉行在段内的起始字符下标（换行折行时不为 0），`limit` 是
/// 这条视觉行最多容纳到第几个字符。命中点取「离字符中心最近」的边界。
fn col_in_line(seg: &str, x: f32, skip: usize, limit: usize, font_size: f32) -> usize {
    let mut acc = 0.0f32;
    let mut bytes = 0usize;
    for (ix, ch) in seg.chars().enumerate() {
        if ix >= limit {
            break;
        }
        let w = char_em(ch) * font_size;
        if ix >= skip {
            if x < acc + w * 0.5 {
                return bytes;
            }
            acc += w;
        }
        bytes += ch.len_utf8();
    }
    bytes
}

/// 内容坐标 y → （显示行号, 该行顶端的内容 y）。
///
/// 行高逐行不等，只能累加；越界时向首 / 末行吸附（拖到视口外选区仍继续延伸）。
fn row_at_content_y(sizes: &[Size<Pixels>], content_y: f32) -> Option<(usize, f32)> {
    if sizes.is_empty() {
        return None;
    }
    let mut top = 0.0f32;
    for (ix, size) in sizes.iter().enumerate() {
        if content_y < top + size.height.as_f32() {
            return Some((ix, top));
        }
        top += size.height.as_f32();
    }
    let last = sizes.len() - 1;
    Some((last, top - sizes[last].height.as_f32()))
}

/// 行内命中：显示文本 + 行内相对 y（正文顶端为 0）+ 相对正文起点的 x → 字节列。
///
/// 关闭自动换行时一条记录里的硬换行各占一条视觉行；打开换行时每段还会再按
/// `per_line` 折成多条，`line_y` 先定位到视觉行、再换算成段内字符下标。
fn pos_in_text(
    text: &str,
    line_y: f32,
    x: f32,
    line_h: f32,
    per_line: f32,
    wrap: bool,
    font_size: f32,
) -> usize {
    let line_h = line_h.max(1.0);
    let visual = if line_y <= 0.0 {
        0
    } else {
        (line_y / line_h) as usize
    };
    let mut remaining = visual;
    for (start, seg) in hard_lines(text) {
        let chars = seg.chars().count();
        let rows = if wrap {
            (chars as f32 / per_line).ceil().max(1.0) as usize
        } else {
            1
        };
        if remaining < rows {
            let (skip, limit) = if wrap {
                let skip = (remaining as f32 * per_line) as usize;
                (skip, chars.min(skip + per_line as usize))
            } else {
                (0, chars)
            };
            return start + col_in_line(seg, x, skip, limit, font_size);
        }
        remaining -= rows;
    }
    text.len()
}

/// 把选区底色叠到已有高亮上。
///
/// 输出必须**有序且互不重叠**（`StyledText::with_highlights` 的契约）：
/// 破坏它会让 GPUI 在 `compute_runs` 里算出负数长度的 run，release 下
/// `text.get()` 取不到内容直接 panic，而绘制期 panic 会 abort 整个进程。
///
/// 做法是按「已铺到哪」（`filled`）单向推进：选区里没有高亮的空隙先补齐，
/// 再放这一段高亮；选区之后的高亮进来之前，先把选区剩余部分铺完。
fn overlay_selection(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selected: Range<usize>,
    color: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if selected.is_empty() {
        return highlights;
    }
    let plain = HighlightStyle {
        background_color: Some(color),
        ..Default::default()
    };
    let mut out = Vec::with_capacity(highlights.len() + 4);
    let mut filled = selected.start;
    for (range, style) in highlights {
        if range.end <= selected.start {
            out.push((range, style));
            continue;
        }
        if range.start >= selected.end {
            // 选区还没铺完就遇到选区外的段：先把尾巴补齐，保证顺序
            if filled < selected.end {
                out.push((filled..selected.end, plain));
                filled = selected.end;
            }
            out.push((range, style));
            continue;
        }
        let lo = range.start.max(selected.start);
        let hi = range.end.min(selected.end);
        if lo > filled {
            out.push((filled..lo, plain));
        }
        if range.start < lo {
            out.push((range.start..lo, style));
        }
        out.push((
            lo..hi,
            HighlightStyle {
                background_color: Some(color),
                ..style
            },
        ));
        if range.end > hi {
            out.push((hi..range.end, style));
        }
        filled = hi.max(filled);
    }
    if filled < selected.end {
        out.push((filled..selected.end, plain));
    }
    out
}

/// 把一行正文转成「显示文本 + 高亮区间」。
///
/// 正文与结尾符共用一条路径：
/// - `invis` 打开时正文里的不可见字符展开成 `CR` / `LF` / `0x7F` 等标签；
/// - 结尾符**始终**展开成标签（直接渲染控制字符会让行高错乱）。
///
/// 搜索命中只在普通文本段里计算，标签不参与；区间落在显示文本的字节下标上，
/// 顺序递增且互不重叠，可以直接叠上选区后喂给 `StyledText::with_highlights`。
///
/// 时间戳与方向标签不在正文里，因此复制时天然被排除。
fn body_render(
    body: &str,
    eol: &str,
    invis: bool,
    search: &SearchQuery,
    style: &RowStyle,
) -> BodyRender {
    let mut out = String::with_capacity(body.len() + eol.len() + 8);
    let mut highlights = Vec::new();

    if invis {
        for (is_tag, seg) in invis_parts(body) {
            if is_tag {
                push_tag(&seg, &mut out, &mut highlights, style);
            } else {
                push_plain(&seg, &mut out, &mut highlights, search, style);
            }
        }
    } else {
        push_plain(body, &mut out, &mut highlights, search, style);
    }
    for (is_tag, seg) in invis_parts(eol) {
        if is_tag {
            push_tag(&seg, &mut out, &mut highlights, style);
        } else {
            push_plain(&seg, &mut out, &mut highlights, search, style);
        }
    }

    BodyRender {
        text: out,
        highlights,
    }
}

/// 追加一段普通文本，并把这段里的搜索命中换算成显示文本的区间。
fn push_plain(
    seg: &str,
    out: &mut String,
    highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
    search: &SearchQuery,
    style: &RowStyle,
) {
    if seg.is_empty() {
        return;
    }
    let dst = out.len();
    out.push_str(seg);
    for range in search.ranges(seg) {
        highlights.push((
            dst + range.start..dst + range.end,
            HighlightStyle {
                background_color: Some(style.hit),
                ..Default::default()
            },
        ));
    }
}

/// 追加一个不可见字符标签，并按标签类型着色。
fn push_tag(
    label: &str,
    out: &mut String,
    highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
    style: &RowStyle,
) {
    let dst = out.len();
    out.push_str(label);
    let (fg, bg) = style.tag_colors(label);
    highlights.push((
        dst..out.len(),
        HighlightStyle {
            color: Some(fg),
            background_color: Some(bg),
            ..Default::default()
        },
    ));
}

/// 毫秒时间戳 → `HH:MM:SS.mmm`。
///
/// `tz_offset_min` 是与 UTC 的分钟偏移（默认 0 = UTC）。
/// 渲染层不引入时间库，本地时区偏移由外壳通过 [`LogPanel::set_tz_offset_minutes`] 注入。
pub fn fmt_ts(ms: u64, tz_offset_min: i32) -> String {
    let total = (ms as i64 + tz_offset_min as i64 * 60_000).rem_euclid(86_400_000);
    let h = total / 3_600_000;
    let m = (total / 60_000) % 60;
    let s = (total / 1_000) % 60;
    let milli = total % 1_000;
    format!("{h:02}:{m:02}:{s:02}.{milli:03}")
}

// ── 面板 ────────────────────────────────────────────────────────────────

/// 行尺寸表的度量指纹：任一项变化都要整表重算。
#[derive(Clone, Copy, Debug, PartialEq)]
struct MetricsKey {
    line_h: f32,
    pad_y: f32,
    wrap: bool,
    invis: bool,
    hex: bool,
    ts: bool,
    /// 视口宽度（换行估算用）
    width: f32,
}

/// 日志面板。
pub struct LogPanel {
    buffer: LogBuffer,
    inbox: Arc<LogInbox>,
    /// 合并任务；必须持有，否则任务随 `Task` 一起被取消
    _pump: Task<()>,
    settings: Settings,
    recv: RecvOptions,
    style: RowStyle,
    palette: LogPalette,
    /// 外壳注入的配色；`set_settings` 时不被主题默认值覆盖
    /// 等宽字体族：由主题提供（`theme::mono_family`），不硬编码，
    /// 这样中文等 CJK 字形的回退策略只需在主题里改一处
    mono_family: SharedString,
    /// `Settings::invis`：用标签显示不可见字符
    invis: bool,
    paused: bool,
    pending_count: u64,
    /// 与 UTC 的分钟偏移，用于时间戳
    tz_offset_min: i32,
    /// 累计收到的原始字节数
    total_bytes: u64,
    scroll: VirtualListScrollHandle,
    /// 自有的行尺寸表：与 `buffer` 下标一一对应，增量维护
    size_vec: Vec<Size<Pixels>>,
    /// 交给 `VirtualList` 的快照；行数与度量都不变时**保持同一个 `Rc`**，
    /// 元素状态命中 `Rc::ptr_eq`，不触发 `VirtualList` 的 O(n) 前缀和重建
    sizes: Rc<Vec<Size<Pixels>>>,
    /// `sizes` 对应的 (显示行数, 度量, 过滤结构版本)
    sizes_key: Option<(usize, MetricsKey, u64)>,
    /// `size_vec` 对应的度量
    size_vec_key: Option<MetricsKey>,
    /// `size_vec` 里最宽的一行的内容宽度（关闭自动换行时决定内容区宽度）
    max_row_w: f32,
    /// 横向滚动：关闭自动换行时内容区可能宽于视口
    h_scroll: ScrollHandle,
    /// 上一帧的纵向滚动偏移：用来判断滚动是否已经停下来（停下来才做取整）
    last_scroll_y: Option<f32>,
    /// 用户是否主动滚动过日志区。
    ///
    /// 不能只看「是否贴底」：空面板刚接入数据时偏移还停在 0、`max_offset` 却已经变大，
    /// 会被误判成「用户上滚了」而停止跟随。滚轮一旦动过就置位，滚回底部再清掉。
    user_scrolled: bool,
    /// 终端式选区：坐标存在缓冲里（行号 + 行内字节列），滚动 / 头部裁剪都不会失效
    selection: Option<LogSelection>,
    /// 左键是否按下（拖动中）
    dragging: bool,
    /// 拖动时最后一次指针位置：边缘自动滚动要按它重算焦点
    drag_pos: Option<Point<Pixels>>,
    /// 拖动期间的自动滚动心跳；松开鼠标时丢弃即取消
    drag_tick: Option<Task<()>>,
    /// 日志视口自身的焦点：`Ctrl+C` 复制选区
    focus: FocusHandle,
    // ── 搜索 / 过滤 ────────────────────────────────────────────────────
    /// 搜索框状态；首帧在 `render` 里创建（`InputState::new` 需要 `Window`）
    search_input: Option<Entity<InputState>>,
    /// 查询原文（编译结果随选项变化重算）
    query_raw: String,
    search_opts: SearchOptions,
    search: SearchQuery,
    /// 是否只显示命中行
    filter_on: bool,
    /// 过滤后的显示行表（仅 `filter_on && search.is_active()` 时生效）
    filter_index: FilterIndex,
    /// 缓冲头部被裁剪、但尺寸表还没扣减的显示行数
    pending_head_drop: usize,
    /// 下一次尺寸同步强制整表重算（查询 / 过滤变化后显示行整体换了一批）
    sizes_dirty: bool,
    // ── 工具栏动作 ──────────────────────────────────────────────────────
    /// 所在会话的模型（工具栏按钮经由它调动作）
    model: Option<Entity<AppModel>>,
    /// 模型变化时重绘：录制状态、暂停待显示数等存在模型里
    _model_sub: Option<Subscription>,
    /// 本面板对应的会话 id
    sid: Option<String>,
}

impl LogPanel {
    /// 用给定设置创建。
    pub fn with_settings(settings: Settings, cx: &mut Context<Self>) -> Self {
        let (inbox, rx) = LogInbox::new();
        let style = RowStyle::new(&settings);
        let palette = LogPalette::for_theme(settings.theme);
        let buffer = LogBuffer::new(settings.log_max_lines);
        let pump = Self::start_pump(rx, cx);
        Self {
            buffer,
            inbox,
            _pump: pump,
            invis: settings.invis,
            settings,
            recv: RecvOptions::default(),
            style,
            palette,
            mono_family: crate::theme::mono_family(cx),
            paused: false,
            pending_count: 0,
            tz_offset_min: 0,
            total_bytes: 0,
            scroll: VirtualListScrollHandle::new(),
            size_vec: Vec::new(),
            sizes: Rc::new(Vec::new()),
            sizes_key: None,
            size_vec_key: None,
            max_row_w: 0.0,
            h_scroll: ScrollHandle::new(),
            last_scroll_y: None,
            user_scrolled: false,
            selection: None,
            dragging: false,
            drag_pos: None,
            drag_tick: None,
            focus: cx.focus_handle(),
            search_input: None,
            query_raw: String::new(),
            search_opts: SearchOptions::default(),
            search: SearchQuery::default(),
            filter_on: false,
            filter_index: FilterIndex::new(),
            pending_head_drop: 0,
            sizes_dirty: false,
            model: None,
            _model_sub: None,
            sid: None,
        }
    }

    /// 启动合并任务：有 poke → 等一个窗口 → 一次性取走并刷新。
    fn start_pump(rx: Receiver<()>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                // 16 ms 合并窗口：期间到达的批次全部并进下一次刷新
                let timer = cx.background_executor().timer(FLUSH_WINDOW);
                timer.await;
                let alive = this.update(cx, |panel, cx| panel.flush_inbox(cx)).is_ok();
                if !alive {
                    break;
                }
            }
        })
    }

    // ── 数据入口 ────────────────────────────────────────────────────────

    /// 投递一批日志行。**任意线程可调用**，实际刷新由合并窗口完成。
    pub fn push_batch(&self, batch: RxBatch) {
        self.inbox.push(&batch.session, batch.lines, batch.bytes);
    }

    /// 收件箱句柄：外壳的数据面直接往这里塞行（任意线程可调用）。
    pub fn inbox(&self) -> Arc<LogInbox> {
        self.inbox.clone()
    }

    /// 只接收指定会话的批次（`None` = 全部）；同时记住会话 id 供工具栏使用。
    pub fn set_session(&mut self, session: Option<String>) {
        self.inbox.set_session(session.clone());
        self.sid = session;
    }

    /// 绑定所在会话的模型：工具栏按钮要调 `toggle_pause` / `export_log` 等动作，
    /// 同时观察模型变化（录制状态、暂停待显示数存在模型里）后重绘。
    pub fn attach(&mut self, model: Entity<AppModel>, cx: &mut Context<Self>) {
        self._model_sub = Some(cx.observe(&model, |_this, _model, cx| cx.notify()));
        self.model = Some(model);
    }

    /// 合并窗口到期：取走收件箱 → 一次写入缓冲 → 一次 `notify`。
    fn flush_inbox(&mut self, cx: &mut Context<Self>) {
        let (lines, bytes) = self.inbox.take();
        self.total_bytes += bytes as u64;
        if lines.is_empty() {
            return;
        }
        // 先按「当前实际位置」判定是否贴底：用户上滚后这里会变成 false；
        // 用户还没主动滚过时无条件跟随（空面板接入数据的那一帧偏移仍在 0）。
        let at_bottom = !self.user_scrolled || self.is_at_bottom();
        let start = self.buffer.len();
        let outcome = self.buffer.extend(lines);
        self.apply_batch_to_filter(start, &outcome);
        // 头部被裁掉时选区跟着上移；整段都在被裁掉的头部就作废
        self.evict_selection(outcome.evicted);
        let dropped_px = self.sync_sizes();
        // 续写行会改变折行行数。只处理换行模式：关闭换行时行高按硬换行段数算，
        // 而断帧关闭时一条记录会不断变长，每批重算整行会把帧时间打满（O(n²)）。
        if self.recv.wrap {
            for &ix in &outcome.changed {
                self.refresh_row_size(ix as usize);
            }
        }
        // 拖选期间不强制贴底：定时发送时每批都把偏移写到底，拖选会跟着整屏抖；
        // 裁头补偿仍然要做，否则可视内容会整块上跳。
        if at_bottom && !self.dragging {
            self.follow_bottom();
        } else if dropped_px > 0.0 {
            self.compensate_scroll(dropped_px);
        }
        cx.notify();
    }

    // ── 过滤表维护 ──────────────────────────────────────────────────────

    /// 过滤是否生效：与参照实现一致，**没有查询或正则可编译**时即便开关打开也不过滤。
    fn filtering(&self) -> bool {
        self.filter_on && self.search.is_active()
    }

    /// 显示行数：过滤生效时是命中行数，否则是缓冲行数。
    fn row_count(&self) -> usize {
        if self.filtering() {
            self.filter_index.len()
        } else {
            self.buffer.len()
        }
    }

    /// 显示行 → 日志行。
    fn line_at(&self, ix: usize) -> Option<&LogLine> {
        if self.filtering() {
            self.filter_index
                .get(ix)
                .and_then(|buffer_ix| self.buffer.get(buffer_ix))
        } else {
            self.buffer.get(ix)
        }
    }

    /// 按当前查询整表重建过滤结果。
    fn rebuild_filter(&mut self) {
        if !self.filtering() {
            self.filter_index.clear();
            return;
        }
        let buffer = &self.buffer;
        let search = &self.search;
        let hex = self.recv.hex;
        self.filter_index.rebuild(buffer.len(), |ix| {
            buffer
                .get(ix)
                .is_some_and(|line| search.is_match(body_of(line, hex)))
        });
    }

    /// 一批行写入缓冲后同步过滤表（只在过滤生效时维护）。
    fn apply_batch_to_filter(&mut self, start: usize, outcome: &AppendOutcome) {
        if !self.filtering() {
            return;
        }
        let evicted = outcome.evicted;
        if evicted > 0 {
            self.pending_head_drop += self.filter_index.on_evict(evicted);
        }

        let buffer = &self.buffer;
        let search = &self.search;
        let hex = self.recv.hex;
        let hit = |ix: usize| {
            buffer
                .get(ix)
                .is_some_and(|line| search.is_match(body_of(line, hex)))
        };

        // 续写行可能翻转命中状态：就地插入 / 移除，避免整表重建
        for &ix in &outcome.changed {
            self.filter_index.update(ix as usize, hit(ix as usize));
        }

        // 新增行紧跟在缓冲末尾（头部裁剪已由 on_evict 处理）
        let from = start.saturating_sub(evicted);
        self.filter_index.on_append(from, self.buffer.len(), hit);
    }

    // ── 状态入口 ────────────────────────────────────────────────────────

    /// 应用新的全局设置（字号、配色、密度、行数上限、invis 开关…）。
    pub fn set_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        // 不可见字符开关会改写显示文本，行内字节列不再对应同一段文字
        let text_changed = self.invis != settings.invis;
        self.settings = settings.clone();
        self.invis = settings.invis;
        self.style = RowStyle::new(settings);
        self.palette = LogPalette::for_theme(settings.theme);
        let evicted = self.buffer.set_max_lines(settings.log_max_lines);
        if evicted > 0 && self.filtering() {
            self.pending_head_drop += self.filter_index.on_evict(evicted);
        }
        if text_changed {
            self.selection = None;
        } else {
            self.evict_selection(evicted);
        }
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 应用接收选项（hex / 时间戳 / 自动换行）。
    pub fn set_recv_options(&mut self, recv: &RecvOptions, cx: &mut Context<Self>) {
        if self.recv == *recv {
            return;
        }
        // HEX 开关会改变正文，过滤结果必须整表重算
        let hex_changed = self.recv.hex != recv.hex;
        let wrap_changed = self.recv.wrap != recv.wrap;
        self.recv = recv.clone();
        self.paused = recv.paused;
        if hex_changed {
            self.rebuild_filter();
        }
        // HEX / 换行都会改变「行内字节列 → 字符」的对应关系，选区作废
        if hex_changed || wrap_changed {
            self.selection = None;
        }
        if wrap_changed && self.recv.wrap {
            // 回到换行模式：横向偏移没有意义，归零后内容宽回落到视口宽
            self.h_scroll.set_offset(point(px(0.), px(0.)));
        }
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 暂停状态与待显示行数（暂停期间 core 只累加 `pending_count`）。
    pub fn set_paused(&mut self, paused: bool, pending_count: u64, cx: &mut Context<Self>) {
        self.paused = paused;
        self.pending_count = pending_count;
        cx.notify();
    }

    /// 注入与 UTC 的分钟偏移，让时间戳显示本地时间。
    pub fn set_tz_offset_minutes(&mut self, minutes: i32) {
        self.tz_offset_min = minutes;
    }

    /// 清空日志。
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        // 收件箱里可能还有本帧尚未合并的行；一起丢弃，避免清屏后旧行复活。
        self.inbox.clear();
        self.total_bytes = 0;
        self.buffer.clear();
        self.filter_index.clear();
        self.pending_head_drop = 0;
        self.sizes_key = None;
        self.max_row_w = 0.0;
        self.selection = None;
        self.h_scroll.set_offset(point(px(0.), px(0.)));
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 累计收到的原始字节数。
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// 当前是否贴底。
    ///
    /// `ScrollHandle::max_offset` 是**可滚动总量**（正值，= 内容高 - 视口高），
    /// 偏移则在 `[-max_offset, 0]` 之间取值；贴底时 `offset == -max_offset`，
    /// 因此「距底部还有多少像素」是 `max + cur`（cur 为负）。
    /// 内容不超过视口时（`max == 0`）永远算贴底，否则「空面板 → 第一批数据」
    /// 会因为偏移还停在 0 而被判成「用户上滚了」，从此不再跟随。
    pub fn is_at_bottom(&self) -> bool {
        let max = self.scroll.max_offset().y.as_f32();
        if max <= 0.0 {
            return true;
        }
        let cur = self.scroll.offset().y.as_f32();
        (max + cur) <= STICK_THRESHOLD_PX
    }

    // ── 搜索 / 过滤 ─────────────────────────────────────────────────────

    /// 首帧创建搜索框状态并订阅输入变化。
    ///
    /// `InputState::new` 要 `&mut Window`，面板是在 `cx.new` 里造的（没有 Window），
    /// 因此放到第一次渲染时惰性创建；订阅随输入框一起存活，`detach` 后不随句柄销毁。
    fn ensure_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索…"));
        cx.subscribe_in(&input, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                this.query_raw = state.read(cx).value().to_string();
                this.apply_search(cx);
            }
        })
        .detach();
        self.search_input = Some(input);
    }

    /// 全局「聚焦搜索」快捷键：确保输入框已创建并取得键盘焦点。
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_search_input(window, cx);
        if let Some(input) = &self.search_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// 窗口级 Capture 滚轮使用：指针是否位于已布局的日志列表视口内。
    pub fn search_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.search_input.as_ref().is_some_and(|input| {
            window
                .focused(cx)
                .is_some_and(|focused| focused == input.read(cx).focus_handle(cx))
        })
    }

    /// Ctrl+滚轮：每次按一个固定步长调整日志字号；普通滚轮交给列表。
    pub fn handle_ctrl_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(increase) = ctrl_wheel_direction(
            event.modifiers.control,
            event.position,
            self.viewport_bounds(),
            &event.delta,
        ) else {
            return false;
        };
        // Windows 上滚为正，增大字号；下滚减小。
        self.adjust_font_size(increase, cx);
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Ctrl+滚轮：每次按一个固定步长调整日志字号；普通滚轮交给列表。
    fn adjust_font_size(&mut self, increase: bool, cx: &mut Context<Self>) {
        let next = adjust_log_font_size(self.settings.log_font_size, increase);
        if (next - self.settings.log_font_size).abs() < f32::EPSILON {
            return;
        }
        self.settings.log_font_size = next;
        // 面板事件回调里直接更新模型可能重入 LogPanel；延到本轮更新之后。
        if let Some(model) = self.model.clone() {
            cx.defer(move |cx| {
                model.update(cx, |model, cx| {
                    model.update_settings(cx, |s| s.log_font_size = next);
                });
            });
        }
        cx.notify();
    }

    /// 重新编译查询并刷新过滤结果，同时回到顶部（过滤后旧位置已无意义）。
    fn apply_search(&mut self, cx: &mut Context<Self>) {
        self.search = SearchQuery::new(&self.query_raw, self.search_opts);
        self.rebuild_filter();
        self.selection = None;
        self.reset_scroll_top();
        self.sizes_dirty = true;
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 切换一个搜索开关（区分大小写 / 全字 / 正则）。
    fn toggle_search_flag(&mut self, flag: SearchFlag, cx: &mut Context<Self>) {
        self.search_opts = self.search_opts.toggled(flag);
        self.apply_search(cx);
    }

    /// 切换「只显示命中行」。
    fn toggle_filter(&mut self, cx: &mut Context<Self>) {
        self.filter_on = !self.filter_on;
        self.rebuild_filter();
        self.selection = None;
        self.reset_scroll_top();
        self.sizes_dirty = true;
        let _ = self.sync_sizes();
        cx.notify();
    }

    fn reset_scroll_top(&mut self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.h_scroll.set_offset(point(px(0.), px(0.)));
    }

    // ── 滚动 ────────────────────────────────────────────────────────────

    /// 日志视口（横向滚动容器）的布局范围。
    ///
    /// 关闭自动换行时虚拟列表本身比视口宽，不能用它的 `bounds()` 判断「指针是否在日志区」。
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        let bounds = self.h_scroll.bounds();
        if bounds.size.width > px(0.) {
            bounds
        } else {
            self.scroll.bounds()
        }
    }

    /// 视口宽度（换行估算与内容宽度的下限）。
    fn viewport_width(&self) -> f32 {
        self.viewport_bounds().size.width.as_f32()
    }

    /// 内容区宽度：关闭自动换行时取最宽的一行，且不小于视口宽。
    fn content_width(&self) -> f32 {
        self.max_row_w.max(self.viewport_width())
    }

    /// 贴底：把偏移直接写成「可滚动总量」的负数，并向零取整。
    ///
    /// 用 `max_offset`（虚拟列表自己的权威值）而不是自算的 `content_h`：
    /// 两者可能差一帧（尺寸表刚追加、元素还没按新尺寸重排），自算值一旦偏大
    /// 就会把偏移写到合法范围之外，滚动条的滑块会被顶出视口，看起来像「没有滚动条」。
    fn follow_bottom(&mut self) {
        let max = self.scroll.max_offset().y.as_f32();
        if max <= 0.0 {
            // 内容还没超过视口：顶部即底部。**不能**用 `scroll_to_bottom()`——
            // 它按 `items_count` 定位末项，首帧 items_count 还是 0，会把视图钉在第 0 行。
            self.scroll.set_offset(point(px(0.), px(0.)));
            return;
        }
        self.scroll.set_offset(point(px(0.), px(-max.trunc())));
    }

    /// 头部丢弃 `dropped_px` 像素后把滚动位置下移同样的量，保持可视内容不动。
    fn compensate_scroll(&mut self, dropped_px: f32) {
        let cur = self.scroll.offset().y.as_f32();
        let next = (cur + dropped_px).min(0.0);
        self.scroll.set_offset(point(px(0.), px(next.trunc())));
    }

    /// 偏移带小数时向零取整。
    ///
    /// 只在**滚动停下来之后**取整：滚动过程中每帧取整会与虚拟列表自己的
    /// 小数 `max_offset` 夹紧互相拉扯（贴底时尤其明显：取整后超出上限、下一帧
    /// 被拉回小数上限，表现为每几行有一行上下微微抖动）。
    /// 已经贴底时直接跳过：`max_offset` 本身带小数，任何整数偏移都不在合法范围内。
    fn snap_scroll_offset(&mut self) {
        let cur = self.scroll.offset().y.as_f32();
        let prev = self.last_scroll_y.replace(cur);
        if prev != Some(cur) {
            return;
        }
        if cur.fract() == 0.0 {
            return;
        }
        // 贴底判断用「距底部还剩多少」：max_offset 是正的可滚动总量，offset 为负
        let max = self.scroll.max_offset().y.as_f32();
        if (cur + max).abs() <= 1.0 {
            return;
        }
        self.scroll.set_offset(point(px(0.), px(cur.trunc())));
    }

    // ── 选区 ────────────────────────────────────────────────────────────

    /// 头部丢弃 `evicted` 行后修正选区。
    ///
    /// 过滤模式下显示行与缓冲行不是一回事（丢掉的行可能根本没显示），
    /// 直接作废选区；用户下一次拖选会重新建立。
    fn evict_selection(&mut self, evicted: usize) {
        if evicted == 0 {
            return;
        }
        if self.filtering() {
            self.selection = None;
            return;
        }
        if let Some(selection) = self.selection.as_mut() {
            if !selection.on_evict(evicted) {
                self.selection = None;
            }
        }
    }

    /// 一行的显示文本（正文 + 结尾符标签），与 [`body_render`] 渲染出来的完全一致。
    ///
    /// 选区的列号就落在这一段文本的字节下标上，所以命中和复制都用它。
    fn display_text(&self, line: &LogLine) -> String {
        let mut out = String::new();
        let body = self.body_text(line);
        if self.invis {
            for (_, seg) in invis_parts(body) {
                out.push_str(&seg);
            }
        } else {
            out.push_str(body);
        }
        for (_, seg) in invis_parts(line.eol.as_deref().unwrap_or("")) {
            out.push_str(&seg);
        }
        out
    }

    /// 时间戳栏的宽度（关闭时间戳时为 0），不含它与方向标签之间的间距。
    fn ts_width(&self) -> f32 {
        if self.recv.ts {
            TS_CHARS * self.style.font_size * CHAR_WIDTH_RATIO
        } else {
            0.0
        }
    }

    /// 正文起点相对行左边缘的偏移：左内边距 + 时间戳 + 方向标签 + 各自的间距。
    fn text_left(&self) -> f32 {
        ROW_PAD_X
            + if self.recv.ts {
                self.ts_width() + ROW_GAP
            } else {
                0.0
            }
            + self.style.tag_w
            + ROW_GAP
    }

    /// 换行模式下一条视觉行能容纳的字符数（按字符宽估算）。
    fn chars_per_line(&self) -> f32 {
        let char_w = self.style.font_size * CHAR_WIDTH_RATIO;
        let avail = (self.viewport_width() - self.text_left() - ROW_PAD_X).max(char_w);
        (avail / char_w).floor().max(1.0)
    }

    /// 指针位置 → 缓冲坐标（显示行号, 显示文本的字节列）。
    ///
    /// 只求「够用」：字符宽度按 [`char_em`] 估算（与行高估算同源），指针跑到
    /// 内容两端之外时向首 / 末行吸附，因此拖到视口外选区仍然继续延伸。
    fn pos_at(&self, position: Point<Pixels>) -> Option<Pos> {
        if self.size_vec.is_empty() {
            return None;
        }
        let viewport = self.scroll.bounds();
        if viewport.size.height <= px(0.) {
            return None;
        }
        let content_y = (position.y - viewport.top() - self.scroll.offset().y).as_f32();
        let (row, row_top) = row_at_content_y(&self.size_vec, content_y)?;
        let Some(line) = self.line_at(row) else {
            return Some(Pos::new(row, 0));
        };
        let text = self.display_text(line);
        let x = (position.x - self.viewport_bounds().left() - self.h_scroll.offset().x).as_f32()
            - self.text_left();
        let col = pos_in_text(
            &text,
            content_y - row_top - self.style.pad_y,
            x,
            self.style.line_h,
            self.chars_per_line(),
            self.recv.wrap,
            self.style.font_size,
        );
        Some(Pos::new(row, col))
    }

    /// 选区文本（按显示文本复制）；没有选区时为 `None`。
    fn selection_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        if selection.is_empty() {
            return None;
        }
        let text = selection.copy_text(|row| self.line_at(row).map(|line| self.display_text(line)));
        (!text.is_empty()).then_some(text)
    }

    /// `Ctrl+C` 与右键菜单共用：把选区写进剪贴板。
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// 左键按下：在按下处重建选区，并开始拖选。
    fn select_start(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let Some(pos) = self.pos_at(position) else {
            return;
        };
        self.selection = Some(LogSelection::collapsed(pos));
        self.dragging = true;
        self.drag_pos = Some(position);
        self.start_drag_ticker(cx);
        cx.notify();
    }

    /// 拖动：焦点跟着指针走（指针离开视口时由 [`Self::autoscroll_step`] 接手）。
    fn select_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.drag_pos = Some(position);
        self.update_drag_focus(position, cx);
    }

    /// 松开左键：结束拖选，顺手把心跳停掉。
    fn select_end(&mut self, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        self.drag_pos = None;
        self.drag_tick = None;
        cx.notify();
    }

    fn update_drag_focus(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(pos) = self.pos_at(position) else {
            return;
        };
        let Some(selection) = self.selection.as_mut() else {
            return;
        };
        if selection.focus() != pos {
            selection.set_focus(pos);
            cx.notify();
        }
    }

    /// 拖动期间的心跳：指针贴在视口上下边缘时持续滚动。
    ///
    /// 只在拖动时存在；松开鼠标（[`Self::select_end`]）丢弃 `Task` 即取消。
    fn start_drag_ticker(&mut self, cx: &mut Context<Self>) {
        if self.drag_tick.is_some() {
            return;
        }
        self.drag_tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let alive = this
                .update(cx, |panel, cx| {
                    if !panel.dragging {
                        return false;
                    }
                    panel.autoscroll_step(cx);
                    true
                })
                .unwrap_or(false);
            if !alive {
                break;
            }
        }));
    }

    /// 贴着视口上下边缘时滚动一档，并让焦点跟着滚出来的行走。
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) {
        let Some(position) = self.drag_pos else {
            return;
        };
        let viewport = self.scroll.bounds();
        if viewport.size.height <= px(0.) {
            return;
        }
        let top = viewport.top().as_f32();
        let bottom = viewport.bottom().as_f32();
        let y = position.y.as_f32();
        // 偏移越负越靠后：靠近上沿加、靠近下沿减
        let step = if y < top + EDGE_SCROLL_PX {
            EDGE_SCROLL_STEP_PX
        } else if y > bottom - EDGE_SCROLL_PX {
            -EDGE_SCROLL_STEP_PX
        } else {
            return;
        };
        let cur = self.scroll.offset().y.as_f32();
        // `ScrollHandle::max_offset` 是**正的可滚动总量**，偏移区间是 `[-max, 0]`。
        // 早期把它当成下限直接 clamp 会因 min > max 触发 f32 的 panic（release 下 abort）。
        let lower = -self.scroll.max_offset().y.as_f32();
        let next = (cur + step).clamp(lower, 0.0);
        if (next - cur).abs() < 0.5 {
            return;
        }
        self.scroll.set_offset(point(px(0.), px(next)));
        self.update_drag_focus(position, cx);
        cx.notify();
    }

    // ── 行尺寸表 ────────────────────────────────────────────────────────

    /// 把 `size_vec` 对齐到**显示行**（过滤生效时是命中行，否则是缓冲），
    /// 并按需生成新的 `Rc` 快照。
    ///
    /// 返回本次因为**头部丢弃**而移除的高度（像素），供滚动补偿使用。
    ///
    /// 维护策略：
    /// - 行数与度量都没变 → 直接返回，`sizes` 保持同一个 `Rc`（零成本）；
    /// - 只是行数变化 → 在自有 `Vec` 上增量 `push` / 头部 `drain`；
    /// - 度量变化（字号、换行、宽度…）或过滤结果整体换了 → 整表重算。
    ///
    /// 无论哪种情况，`Rc` 快照都只在**真正变化**时重建，不随每帧重建。
    fn sync_sizes(&mut self) -> f32 {
        let n = self.row_count();
        let key = self.metrics_key();
        let epoch = if self.filtering() {
            self.filter_index.epoch()
        } else {
            0
        };
        let mut dropped = 0.0;

        // 过滤模式下缓冲头部被裁剪：先按显示行扣掉尺寸表头部，再比对剩余部分
        if self.pending_head_drop > 0 {
            let take = self.pending_head_drop.min(self.size_vec.len());
            if take > 0 {
                dropped = self.drop_head_rows(take);
            }
            self.pending_head_drop = 0;
            self.sizes_key = None;
        }

        let wanted = (n, key, epoch);
        if self.sizes_key == Some(wanted) && !self.sizes_dirty {
            return dropped;
        }

        let epoch_changed = matches!(self.sizes_key, Some(prev) if prev.2 != epoch);
        let rebuild = self.sizes_dirty
            || self.size_vec_key != Some(key)
            // 过滤生效时，显示行减少或整体换批都不能沿用旧尺寸
            || (self.filtering() && (self.size_vec.len() > n || epoch_changed));

        if rebuild {
            // 整表重算时按新的显示行重新累计，头部扣减的像素不再参与滚动补偿
            dropped = 0.0;
            self.size_vec.clear();
            self.max_row_w = 0.0;
            self.pending_head_drop = 0;
        } else if self.size_vec.len() > n {
            // 非过滤模式：多出来的只可能是被上限裁掉的头部行
            let over = self.size_vec.len() - n;
            dropped += self.drop_head_rows(over);
        }

        self.size_vec_key = Some(key);
        self.sizes_dirty = false;

        while self.size_vec.len() < n {
            let ix = self.size_vec.len();
            let (w, h) = self.estimate_row(ix);
            self.max_row_w = self.max_row_w.max(w);
            self.size_vec.push(size(px(w), px(h)));
        }

        self.sizes = Rc::new(self.size_vec.clone());
        self.sizes_key = Some(wanted);
        dropped
    }

    /// 单行内容被覆盖后修正尺寸（只在换行模式下行高会变）。
    fn refresh_row_size(&mut self, buffer_ix: usize) {
        if buffer_ix >= self.buffer.len() {
            return;
        }
        let display_ix = if self.filtering() {
            match self.filter_index.position(buffer_ix) {
                Some(pos) => pos,
                None => return,
            }
        } else {
            buffer_ix
        };
        if display_ix >= self.size_vec.len() {
            return;
        }
        let (w, h) = self.estimate_row(display_ix);
        let old = self.size_vec[display_ix];
        let (old_w, old_h) = (old.width.as_f32(), old.height.as_f32());
        if (h - old_h).abs() < 0.5 && w == old_w {
            return;
        }
        self.size_vec[display_ix] = size(px(w), px(h));
        if w >= self.max_row_w {
            self.max_row_w = w;
        } else if old_w >= self.max_row_w {
            self.recompute_max_row_w();
        }
        self.sizes = Rc::new(self.size_vec.clone());
    }

    /// 丢掉尺寸表最前面的 `take` 行，返回丢掉的高度和。
    ///
    /// 顺手维护内容区宽度：被丢掉的正好是最宽的一行时，最大值要重新扫一遍。
    fn drop_head_rows(&mut self, take: usize) -> f32 {
        let mut height = 0.0f32;
        let mut width = 0.0f32;
        for row in self.size_vec.drain(..take) {
            height += row.height.as_f32();
            width = width.max(row.width.as_f32());
        }
        if width >= self.max_row_w {
            self.recompute_max_row_w();
        }
        height
    }

    fn recompute_max_row_w(&mut self) {
        self.max_row_w = self
            .size_vec
            .iter()
            .fold(0.0, |max, row| max.max(row.width.as_f32()));
    }

    fn metrics_key(&self) -> MetricsKey {
        MetricsKey {
            line_h: self.style.line_h,
            pad_y: self.style.pad_y,
            wrap: self.recv.wrap,
            invis: self.invis,
            hex: self.recv.hex,
            ts: self.recv.ts,
            // 不换行时行高与宽度无关：宽度变化不必整表重算
            width: if self.recv.wrap {
                self.viewport_width()
            } else {
                0.0
            },
        }
    }

    /// 估算第 `ix` 行的（内容宽, 行盒高），都是取整像素。
    ///
    /// 不换行时行高就是精确值；换行时按等宽字体的字符宽度估算折行数，
    /// 估算偏差由行元素的 `overflow_hidden` 兜住（宁可裁掉，也不与下一行重叠）。
    ///
    /// 内容宽只在不换行时有用（横向滚动范围），同样按字符宽度估算。
    fn estimate_row(&self, ix: usize) -> (f32, f32) {
        let base = self.style.base_row_h();
        let Some(line) = self.line_at(ix) else {
            return (0.0, base);
        };
        let metrics = self.text_metrics(line);
        let text_w = metrics.iter().fold(0.0f32, |max, m| max.max(m.width));
        let hard_rows = metrics.len() as f32;
        let reserved = self.text_left() + ROW_PAD_X;
        let content_w = reserved + text_w;
        // 文本里的硬换行（关闭断帧时一条接收记录会累积多行）必须计入行高，
        // 否则声明高度小于实际内容，`overflow_hidden` 会把后几行裁掉。
        let extra = (hard_rows - 1.0).max(0.0) * self.style.line_h;
        if !self.recv.wrap || self.viewport_width() <= 0.0 {
            return (content_w, (base + extra).round());
        }
        // 每个硬换行段各自折行，行高是各段折行数之和
        let per_line = self.chars_per_line();
        let rows = metrics
            .iter()
            .map(|m| (m.chars / per_line).ceil().max(1.0))
            .sum::<f32>();
        (content_w, (base + (rows - 1.0) * self.style.line_h).round())
    }

    /// 一行显示文本按**硬换行**拆开后的（字符数, 像素宽度）列表。
    ///
    /// 不可见字符按展开后的标签计（`CR` 算 2 个字符），与渲染出的文本一致；
    /// 关闭断帧时接收内容会累积成一条记录，`\r\n` 由渲染层当真正的换行处理，
    /// 因此这里按 `\n` 分段统计，供 [`Self::estimate_row`] 累加行高。
    fn text_metrics(&self, line: &LogLine) -> Vec<TextLineMetric> {
        hard_line_metrics(&self.display_text(line), self.style.font_size)
    }

    // ── 行渲染 ──────────────────────────────────────────────────────────

    /// 正文：SYS 行恒用文本，其余按 hex 开关取用 core 算好的结果。
    fn body_text<'a>(&self, line: &'a LogLine) -> &'a str {
        body_of(line, self.recv.hex)
    }

    fn render_row(&self, line: &LogLine, ix: usize, height: f32) -> Div {
        let st = &self.style;
        let tint_ix = dir_ix(line.dir);
        let wrap = self.recv.wrap;

        let mut row = div()
            .flex()
            .w_full()
            .relative()
            // 不能再用 items_baseline：一条记录里带 \\r\\n 时正文是多行文本，
            // 基线对齐会把时间戳/标签推到整段文本的基线（常常在视口外），
            // 表现就是「接收数据前面没有时间戳」。改为顶部对齐 + 首行等高盒居中，
            // 与 Tauri2 的 flex 布局（基线取首行）视觉一致。
            .items_start()
            .gap(px(ROW_GAP))
            .px(px(ROW_PAD_X))
            .py(px(st.pad_y))
            // 显式行高：声明尺寸必须与实际尺寸一致，否则虚拟列表会行重叠
            .h(px(height))
            .overflow_hidden()
            .rounded(px(st.radius))
            .font_family(self.mono_family.clone())
            .text_size(px(st.font_size))
            .line_height(px(st.line_h))
            .text_color(if line.dir == LineDir::Sys {
                self.palette.sys
            } else {
                self.palette.text
            });

        if let Some(tint) = st.tint[tint_ix] {
            // 底色比行高上下各收 1px：相邻同色行之间留一条细缝，
            // 否则整片 RX/TX 会糊成一块，看不出行边界（Tauri2 靠行内 padding 达到类似效果）。
            row = row.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .right(px(0.))
                    .top(px(1.))
                    .bottom(px(1.))
                    .rounded(px(st.radius))
                    .bg(tint),
            );
        }
        if !wrap {
            // 关闭自动换行：行不折行，超出视口的部分由外层横向滚动查看
            row = row.whitespace_nowrap();
        }

        if self.recv.ts {
            row = row.child(
                div()
                    .flex_none()
                    // 与正文首行等高并垂直居中，视觉上与首行文字对齐
                    .h(px(st.line_h))
                    .flex()
                    .items_center()
                    .text_color(self.palette.dim)
                    .child(fmt_ts(line.ts, self.tz_offset_min)),
            );
        }
        row.child(self.render_tag(line.dir)).child(
            div()
                .flex_1()
                .min_w(px(0.))
                // 正文区给 I 形光标；拖选由面板自己处理（终端式选区，不接窗口选区）
                .cursor(CursorStyle::IBeam)
                .child(self.render_body(line, ix)),
        )
    }

    fn render_tag(&self, dir: LineDir) -> Div {
        let st = &self.style;
        let ix = dir_ix(dir);
        let mut tag = div()
            .flex_none()
            .w(px(st.tag_w))
            .h(px(st.line_h))
            // 与时间戳同样按首行盒子居中：多行正文时标签仍贴在首行
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(st.tag_font))
            .rounded(px(4.))
            .text_color(st.tag_fg[ix])
            .child(dir_label(dir).to_string());
        if st.tag_solid {
            tag = tag.bg(st.tag_bg[ix]);
        }
        tag
    }

    /// 正文：一段带高亮的文本。
    ///
    /// 不用 `SelectableText`（窗口级选区）：日志是追加流，行元素每帧都可能被
    /// 虚拟列表重建，窗口选区的锚点会随绘制顺序漂移。选区改由 [`LogSelection`]
    /// 存在缓冲坐标里，这里只负责把选中区间画上去（`StyledText` 的背景色），
    /// 因此滚动、续写、头部裁剪都不会让选区错位。
    fn render_body(&self, line: &LogLine, ix: usize) -> AnyElement {
        let eol = line.eol.as_deref().unwrap_or("");
        let body = body_render(
            self.body_text(line),
            eol,
            self.invis,
            &self.search,
            &self.style,
        );
        let highlights = match self
            .selection
            .as_ref()
            .and_then(|selection| selection.range_in_row(ix, body.text.len()))
        {
            Some(range) => overlay_selection(body.highlights, range, self.style.sel),
            None => body.highlights,
        };
        StyledText::new(body.text)
            .with_highlights(highlights)
            .into_any()
    }

    /// 暂停提示：`已暂停 · N 条待显示`。
    fn pause_hint(&self) -> Option<String> {
        if !self.paused {
            return None;
        }
        Some(if self.pending_count > 0 {
            format!("已暂停 · {} 条待显示", self.pending_count)
        } else {
            "已暂停".to_string()
        })
    }

    // ── 工具栏 ──────────────────────────────────────────────────────────

    /// 工具栏：搜索行 + 动作行（与 Tauri2 的 `.toolbar` 两行结构一致）。
    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.design();
        let colors = theme.colors;

        let mut column = div().flex().flex_col().gap(px(6.)).flex_none();

        let mut row = div().flex().items_center().gap(px(8.));

        let on_case = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.toggle_search_flag(SearchFlag::CaseSensitive, cx)
        });
        let on_word = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.toggle_search_flag(SearchFlag::WholeWord, cx)
        });
        let on_regex = cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.toggle_search_flag(SearchFlag::Regex, cx)
        });
        let on_filter = cx.listener(|this, _: &ClickEvent, _w, cx| this.toggle_filter(cx));
        let on_wrap = cx.listener(|this, _: &ClickEvent, _w, cx| {
            let wrap = this.recv.wrap;
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| {
                    model.update(cx, |m, cx| m.patch_recv(cx, |r| r.wrap = !wrap));
                });
            }
        });
        let on_ts = cx.listener(|this, _: &ClickEvent, _w, cx| {
            let ts = this.recv.ts;
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| {
                    model.update(cx, |m, cx| m.patch_recv(cx, |r| r.ts = !ts));
                });
            }
        });
        let on_invis = cx.listener(|this, _: &ClickEvent, _w, cx| {
            let invis = this.invis;
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| {
                    model.update(cx, |m, cx| m.update_settings(cx, |s| s.invis = !invis));
                });
            }
        });

        if let Some(input) = self.search_input.as_ref() {
            let word_color = if self.search_opts.whole_word {
                theme.accent
            } else {
                theme.colors.dim
            };
            let toggles = div()
                .absolute()
                .right(px(4.))
                .top(px(0.))
                .h(px(28.))
                .flex()
                .items_center()
                .gap(px(1.))
                .child(self.search_toggle(
                    "log-search-case",
                    self.search_opts.case_sensitive,
                    div().child("Aa").into_any_element(),
                    "区分大小写",
                    cx,
                    on_case,
                ))
                .child(self.search_toggle(
                    "log-search-word",
                    self.search_opts.whole_word,
                    whole_word_glyph(word_color),
                    "全字匹配",
                    cx,
                    on_word,
                ))
                .child(self.search_toggle(
                    "log-search-regex",
                    self.search_opts.regex,
                    div().child(".*").into_any_element(),
                    "正则表达式",
                    cx,
                    on_regex,
                ));
            row = row.child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(140.))
                    .max_w(px(280.))
                    .child(search_input(input, cx))
                    .child(toggles),
            );
        }

        row = row
            // 以下四个与 Tauri2 的第一行一致：筛选 / 自动换行 / 不可见字符 / 时间戳
            .child(self.action_button(
                "log-toggle-filter",
                self.filter_on,
                icons::filter(16.),
                "筛选：开启后只显示匹配的行",
                cx,
                on_filter,
            ))
            .child(self.action_button(
                "log-toggle-wrap",
                self.recv.wrap,
                icons::wrap(16.),
                "自动换行",
                cx,
                on_wrap,
            ))
            .child(self.action_button(
                "log-toggle-invis",
                self.invis,
                icons::invis(16.),
                "显示不可见字符",
                cx,
                on_invis,
            ))
            .child(self.action_button(
                "log-toggle-ts",
                self.recv.ts,
                icons::clock(16.),
                "显示时间戳",
                cx,
                on_ts,
            ));

        if self.search.is_invalid() {
            row = row.child(
                div()
                    .text_size(px(11.5))
                    .text_color(colors.err)
                    .child("正则无效"),
            );
        } else if self.filtering() {
            row = row.child(
                div()
                    .text_size(px(11.5))
                    .text_color(colors.dim_2)
                    .child(format!(
                        "{} / {} 行",
                        self.filter_index.len(),
                        self.buffer.len()
                    )),
            );
        }

        column = column.child(row);
        if let Some(actions) = self.render_actions(cx) {
            column = column.child(actions);
        }
        column
    }

    /// 动作行：暂停 / 继续、打开记录文件、导出、录制、清空。
    ///
    /// 顺序与 Tauri2 的 `.toolbar-row.actions` 一致；导出走系统「另存为」对话框，
    /// 「打开」用系统关联程序打开自动记录文件。
    fn render_actions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let model = self.model.clone()?;
        let sid = self.sid.clone()?;
        let paused = self.paused;
        let recording = model
            .read(cx)
            .session(&sid)
            .map(|session| session.rec_path.is_some())
            .unwrap_or(false);

        // 面板自己的按钮不能在本实体更新过程中回调 `model`：模型会再回头更新面板，
        // 触发 "already being updated" panic。统一用 `App::defer` 排到本轮更新之后。
        let on_pause = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| model.update(cx, |m, cx| m.toggle_pause(cx)));
            }
        });
        let on_open = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| model.update(cx, |m, cx| m.reveal_log(cx)));
            }
        });
        let on_export = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| model.update(cx, |m, cx| m.export_log(cx)));
            }
        });
        let on_record = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| {
                    model.update(cx, |m, cx| {
                        let direct = m.settings().record_direct_manual;
                        m.toggle_record_ui(direct, cx);
                    });
                });
            }
        });
        let on_clear = cx.listener(|this, _: &ClickEvent, _w, cx| {
            if let Some(model) = this.model.clone() {
                cx.defer(move |cx| model.update(cx, |m, cx| m.clear_log(cx)));
            }
        });

        let pause_icon = if paused {
            icons::play(16.)
        } else {
            icons::pause(16.)
        };
        let record_icon = if recording {
            icons::stop(16.)
        } else {
            icons::record(16.)
        };

        Some(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(self.action_button(
                    "log-action-pause",
                    paused,
                    pause_icon,
                    if paused {
                        "继续显示"
                    } else {
                        "暂停显示"
                    },
                    cx,
                    on_pause,
                ))
                .child(self.action_button(
                    "log-action-open",
                    false,
                    icons::open(16.),
                    "打开记录文件",
                    cx,
                    on_open,
                ))
                .child(self.action_button(
                    "log-action-export",
                    false,
                    icons::export(16.),
                    "导出日志",
                    cx,
                    on_export,
                ))
                .child(self.action_button(
                    "log-action-record",
                    recording,
                    record_icon,
                    if recording {
                        "停止录制"
                    } else {
                        "开始录制"
                    },
                    cx,
                    on_record,
                ))
                .child(self.action_button(
                    "log-action-clear",
                    false,
                    icons::clear(16.),
                    "清空日志",
                    cx,
                    on_clear,
                )),
        )
    }

    /// 搜索框内的开关（`.sbtn`）：20px 高、等宽小字，激活时用强调色。
    fn search_toggle<F>(
        &self,
        id: &'static str,
        on: bool,
        content: AnyElement,
        hint: &'static str,
        cx: &App,
        handler: F,
    ) -> impl IntoElement
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        let theme = cx.design();
        div()
            .id(id)
            .h(px(20.))
            .min_w(px(26.))
            .px(px(3.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .cursor(CursorStyle::PointingHand)
            .font_family(mono_family(cx))
            .text_size(px(11.5))
            .when(on, |this| {
                this.bg(theme.colors.ctl_hover)
                    .text_color(theme.accent)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!on, |this| {
                this.text_color(theme.colors.dim)
                    .hover(|s| s.bg(theme.colors.ctl_hover).text_color(theme.colors.text))
            })
            .on_click(handler)
            .child(content)
            .hint(hint)
    }

    /// 动作按钮：`.ibtn` 尺寸（30×28、圆角 8），激活态用强调色 + 强调色描边。
    fn action_button<F>(
        &self,
        id: &'static str,
        on: bool,
        icon: Svg,
        hint: &'static str,
        cx: &App,
        handler: F,
    ) -> impl IntoElement
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        let theme = cx.design();
        let color = if on { theme.accent } else { theme.colors.dim };
        div()
            .id(id)
            .w(px(30.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(if on {
                theme.accent
            } else {
                Hsla::transparent_black()
            })
            .when(on, |this| this.bg(theme.colors.panel))
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(theme.colors.ctl_hover))
            .on_click(handler)
            .child(icon.text_color(color))
            .hint(hint)
    }
}

/// 全字匹配图标：`ab` 下加一条短横线（VSCode 的 whole-word 图标），
/// 与 `Aa` / `.*` 一起读作「区分大小写 / 全字 / 正则」。
pub(crate) fn whole_word_glyph(color: Hsla) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(1.))
        .child(div().line_height(px(11.)).child("ab"))
        .child(div().w(px(13.)).h(px(1.)).rounded(px(0.5)).bg(color))
        .into_any_element()
}

/// 判断一次滚轮是否应调整日志字号；返回 `true` 表示增大。
pub(crate) fn ctrl_wheel_direction(
    control: bool,
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
    delta: &ScrollDelta,
) -> Option<bool> {
    if !control || !bounds.contains(&position) {
        return None;
    }
    let dy = match delta {
        ScrollDelta::Pixels(point) => point.y.as_f32(),
        ScrollDelta::Lines(point) => point.y * 20.0,
    };
    (dy.abs() >= f32::EPSILON).then_some(dy > 0.0)
}

/// Ctrl+滚轮的字号规则：固定 0.5px 步进，夹紧到设置页使用的 10–20px。
pub(crate) fn adjust_log_font_size(current: f32, increase: bool) -> f32 {
    let delta = if increase { 0.5 } else { -0.5 };
    (current + delta).clamp(10.0, 20.0)
}

impl Render for LogPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_search_input(window, cx);
        let _ = self.sync_sizes();
        // 滚回底部（或内容本来就不够长）时恢复自动跟随
        if self.user_scrolled && self.is_at_bottom() {
            self.user_scrolled = false;
        }
        self.snap_scroll_offset();

        let sizes = self.sizes.clone();
        let mut list = v_virtual_list(
            cx.entity(),
            "serialtools-log-list",
            sizes,
            // 只渲染可见区间：按区间直接下标取行，不克隆整段缓冲
            |this, range, _window, _cx| {
                let mut rows = Vec::with_capacity(range.len());
                for ix in range {
                    let Some(line) = this.line_at(ix) else {
                        continue;
                    };
                    let h = this
                        .size_vec
                        .get(ix)
                        .map(|s| s.height.as_f32())
                        .unwrap_or_else(|| this.style.base_row_h());
                    rows.push(this.render_row(line, ix, h));
                }
                rows
            },
        )
        .track_scroll(&self.scroll);

        // 关闭自动换行时内容区宽于视口，虚拟列表按内容宽布局，横向滚动由外层负责
        let content_w = if self.recv.wrap {
            0.0
        } else {
            self.content_width()
        };
        if content_w > 0.0 {
            list = list.w(px(content_w));
        }

        let hint = self.pause_hint();
        let toolbar = self.render_toolbar(cx);
        let theme = cx.design();
        let mut panel = div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(6.))
            .font_family(self.mono_family.clone())
            .text_size(px(self.style.font_size));

        panel = panel.child(toolbar);

        if let Some(hint) = hint {
            panel = panel.child(
                div()
                    .flex_none()
                    .px(px(2.))
                    .text_size(px(12.))
                    .text_color(self.palette.hint)
                    .whitespace_nowrap()
                    .child(hint),
            );
        }

        // 右键菜单只判断「有没有选区」。复制文本**不能**在这里拼：选区可以覆盖几十万行，
        // 每帧拼一遍会直接把内存和帧时间打爆（定时发送时表现为滚动/选择卡死）。
        let has_selection = self
            .selection
            .is_some_and(|selection| !selection.is_empty());
        let entity = cx.entity();
        // 视口：关闭自动换行时内容宽于视口，横向滚动交给这层容器
        let viewport = div()
            .id("log-viewport")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            // 视口自己拿焦点：`Ctrl+C` 复制选区（选区不接窗口选区，没人替我们处理）
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.select_start(ev.position, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                this.select_drag(ev.position, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| this.select_end(cx)),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                if ev.keystroke.modifiers.control && ev.keystroke.key == "c" {
                    this.copy_selection(cx);
                    cx.stop_propagation();
                }
            }))
            // 滚轮只做「用户主动滚动过」的标记，事件继续交给列表自己处理
            .on_scroll_wheel(cx.listener(|this, _ev: &ScrollEvent, _window, cx| {
                if !this.user_scrolled {
                    this.user_scrolled = true;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id("log-horizontal")
                    .size_full()
                    .overflow_hidden()
                    .track_scroll(&self.h_scroll)
                    .child(list),
            )
            .when(!self.recv.wrap, |this| {
                // 横向区只吃横向滚轮：竖向滚轮继续交给虚拟列表，不被映射成横向滚动
                this.child(
                    ScrollableMask::new(Axis::Horizontal, &self.h_scroll)
                        .id("log-horizontal-wheel"),
                )
            })
            .when(!self.recv.wrap && content_w > 0.0, |this| {
                this.child(Scrollbar::horizontal(&self.h_scroll))
            })
            // 纵向滚动条：内容超出视口时常显（默认只在滚动时淡入，用户会觉得“没有滚动条”）；
            // 视口取自身布局边界——虚拟列表在关闭换行时宽度等于内容宽，
            // 用 handle 的 viewport 会让滚动条跟着文本跑到右边看不见。
            // 外再包一层绝对定位容器：`Scrollbar` 自身是 absolute + 100% 尺寸，
            // 直接当 flex 子元素时拿不到确定高度，滑块会退化成一个点。
            // 滑块最小 40px：关闭断帧时一条记录能累积上千行，内容高是视口的百倍，
            // 按比例算出来的滑块只有几个像素，看起来就像「没有滚动条」。
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .bottom(px(0.))
                    .right(px(0.))
                    .w(px(14.))
                    .child(
                        Scrollbar::vertical(&self.scroll)
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout()
                            .styles(|styles| styles.thumb(|thumb| thumb.min_length(px(40.)))),
                    ),
            )
            // 右键：有选区才给「复制」；点击别处由菜单自己关掉（与 Tauri2 的 `.ctx-menu` 一致）
            .context_menu(move |menu, _window, _cx| {
                if !has_selection {
                    return menu;
                }
                let entity = entity.clone();
                menu.item(PopupMenuItem::new("复制").on_click(move |_, _window, cx| {
                    if let Some(text) = entity.read(cx).selection_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }))
            });

        // 日志本体是一张卡片（`.logs`：面板底色 + 描边 + 圆角 + 阴影，内边距由行内边距承担）
        panel.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .bg(self.palette.panel)
                .rounded(theme.metrics.radius)
                .overflow_hidden()
                .when(theme.metrics.card_border, |this| {
                    this.border_1().border_color(theme.colors.hairline)
                })
                .when(theme.metrics.card_shadow, |this| {
                    this.shadow(theme.card_shadows())
                })
                .child(viewport),
        )
    }
}

#[cfg(test)]
mod tests {
    // 刻意不用 `use super::*`：父模块的 `use gpui_kit::*` 会把 GPUI 的 `test`
    // 属性宏带进来，遮蔽内置的 `#[test]`（宏展开时递归爆栈）。
    use super::{
        adjust_log_font_size, body_render, char_em, col_in_line, ctrl_wheel_direction, fmt_ts,
        hard_line_metrics, hard_lines, invis_parts, overlay_selection, pos_in_text,
        row_at_content_y, RowStyle, CHAR_WIDTH_RATIO,
    };
    use gpui_kit::{point, px, size, Bounds, HighlightStyle, Hsla, ScrollDelta};
    use serialtools_core::search::{SearchOptions, SearchQuery};
    use serialtools_core::types::Settings;

    #[test]
    fn ctrl_wheel_font_size_uses_half_pixel_steps_and_limits() {
        assert_eq!(adjust_log_font_size(12.5, true), 13.0);
        assert_eq!(adjust_log_font_size(12.5, false), 12.0);
        assert_eq!(adjust_log_font_size(10.0, false), 10.0);
        assert_eq!(adjust_log_font_size(20.0, true), 20.0);
        assert_eq!(adjust_log_font_size(20.0, false), 19.5);
    }

    #[test]
    fn ctrl_wheel_requires_control_and_pointer_inside_log_viewport() {
        let bounds = Bounds::new(
            point(px(100.0), px(80.0)),
            gpui_kit::size(px(500.0), px(300.0)),
        );
        let inside = point(px(200.0), px(160.0));
        let outside = point(px(20.0), px(160.0));
        let up = ScrollDelta::Pixels(point(px(0.0), px(12.0)));
        let down = ScrollDelta::Lines(point(0.0, -1.0));

        assert_eq!(ctrl_wheel_direction(true, inside, bounds, &up), Some(true));
        assert_eq!(
            ctrl_wheel_direction(true, inside, bounds, &down),
            Some(false)
        );
        assert_eq!(ctrl_wheel_direction(false, inside, bounds, &up), None);
        assert_eq!(ctrl_wheel_direction(true, outside, bounds, &up), None);
        assert_eq!(
            ctrl_wheel_direction(
                true,
                inside,
                bounds,
                &ScrollDelta::Pixels(point(px(0.0), px(0.0)))
            ),
            None
        );
    }

    #[test]
    fn invis_parts_tags_control_characters() {
        let parts = invis_parts("a\r\n\tb\u{0}c\u{1b}d\u{7}e\u{7f}f");
        let tags: Vec<&str> = parts
            .iter()
            .filter(|(is_tag, _)| *is_tag)
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(tags, ["CR", "LF", "TAB", "NUL", "ESC", "BEL", "0x7F"]);
        assert_eq!(parts[0], (false, "a".to_string()));
    }

    #[test]
    fn invis_parts_keeps_printable_and_unicode() {
        let parts = invis_parts("你好 abc");
        assert_eq!(parts, vec![(false, "你好 abc".to_string())]);
    }

    #[test]
    fn body_render_maps_search_hits_to_display_offsets() {
        let style = RowStyle::new(&Settings::default());
        let search = SearchQuery::new("beta", SearchOptions::default());
        let out = body_render("alpha beta", "", false, &search, &style);
        assert_eq!(out.text, "alpha beta");
        let ranges: Vec<_> = out.highlights.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [6..10]);
    }

    #[test]
    fn body_render_expands_invisible_characters_in_order() {
        let style = RowStyle::new(&Settings::default());
        let out = body_render("a\r\nb", "\r\n", true, &SearchQuery::default(), &style);
        // 正文里的控制字符与结尾符都换成标签
        assert_eq!(out.text, "aCRLFbCRLF");
        let ranges: Vec<_> = out.highlights.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [1..3, 3..5, 6..8, 8..10]);
        // 高亮区间必须有序且不重叠（`StyledText::with_highlights` 的契约）
        assert!(out
            .highlights
            .windows(2)
            .all(|w| w[0].0.end <= w[1].0.start));
    }

    #[test]
    fn body_render_always_expands_the_eol_even_without_invis() {
        let style = RowStyle::new(&Settings::default());
        let out = body_render("x", "\r\n", false, &SearchQuery::default(), &style);
        assert_eq!(out.text, "xCRLF");
    }

    #[test]
    fn body_render_keeps_search_hits_out_of_invisible_tags() {
        let style = RowStyle::new(&Settings::default());
        let search = SearchQuery::new("CR", SearchOptions::default());
        let out = body_render("\r", "", true, &search, &style);
        // 只有标签本身那一段高亮（着色），标签文本不参与搜索命中
        assert_eq!(out.text, "CR");
        let ranges: Vec<_> = out.highlights.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..2]);
    }

    #[test]
    fn row_at_content_y_accumulates_row_heights_and_clamps_at_both_ends() {
        let sizes = vec![
            size(px(10.), px(20.)),
            size(px(10.), px(30.)),
            size(px(10.), px(40.)),
        ];
        assert_eq!(row_at_content_y(&sizes, 0.0), Some((0, 0.0)));
        assert_eq!(row_at_content_y(&sizes, 19.9), Some((0, 0.0)));
        assert_eq!(row_at_content_y(&sizes, 20.0), Some((1, 20.0)));
        assert_eq!(row_at_content_y(&sizes, 49.9), Some((1, 20.0)));
        assert_eq!(row_at_content_y(&sizes, 50.0), Some((2, 50.0)));
        // 越界吸附到首 / 末行
        assert_eq!(row_at_content_y(&sizes, -30.0), Some((0, 0.0)));
        assert_eq!(row_at_content_y(&sizes, 9_999.0), Some((2, 50.0)));
        assert_eq!(row_at_content_y(&[], 0.0), None);
    }

    #[test]
    fn pos_in_text_walks_hard_lines_by_row_height() {
        // 两段：`abc` 与 `def`，行高 19
        let text = "abc\ndef";
        assert_eq!(
            pos_in_text(text, 0.0, 0.0, 19.0, f32::INFINITY, false, 10.0),
            0
        );
        assert_eq!(
            pos_in_text(text, 30.0, 0.0, 19.0, f32::INFINITY, false, 10.0),
            4
        );
        // 第二段的第一个字符之后
        assert_eq!(
            pos_in_text(text, 30.0, 4.0, 19.0, f32::INFINITY, false, 10.0),
            5
        );
        // 只有结尾换行、没有第二段文本时落到末尾
        assert_eq!(
            pos_in_text("abc\n", 40.0, 0.0, 19.0, f32::INFINITY, false, 10.0),
            4
        );
    }

    #[test]
    fn pos_in_text_maps_wrapped_visual_rows_back_to_characters() {
        // 8 个字符，每行 4 个 → 两条视觉行
        let text = "abcdefgh";
        assert_eq!(pos_in_text(text, 0.0, 0.0, 19.0, 4.0, true, 10.0), 0);
        assert_eq!(pos_in_text(text, 19.0, 0.0, 19.0, 4.0, true, 10.0), 4);
        assert_eq!(pos_in_text(text, 19.0, 4.0, 19.0, 4.0, true, 10.0), 5);
        // 折叠后仍按硬换行分段的起始偏移累计
        assert_eq!(pos_in_text("abcd\nef", 25.0, 0.0, 19.0, 4.0, true, 10.0), 5);
    }

    #[test]
    fn hard_lines_splits_without_keeping_the_trailing_empty_segment() {
        let text = "a\nbc\n";
        let parts = hard_lines(text);
        assert_eq!(parts, [(0, "a"), (2, "bc")]);
        // 段起始字节必须能安全切片回原文
        for (start, seg) in parts {
            assert_eq!(&text[start..start + seg.len()], seg);
        }
        // 真正的空行保留
        assert_eq!(hard_lines("a\n\nb"), [(0, "a"), (2, ""), (3, "b")]);
        assert!(hard_lines("").is_empty());
    }

    #[test]
    fn col_in_line_snaps_to_the_nearest_character_boundary() {
        // 字号 10、ASCII 宽 0.6em = 6px：边界在 0 / 3 / 9 / 15 / 21
        assert_eq!(col_in_line("abcd", 0.0, 0, 4, 10.0), 0);
        assert_eq!(col_in_line("abcd", 2.9, 0, 4, 10.0), 0);
        assert_eq!(col_in_line("abcd", 3.0, 0, 4, 10.0), 1);
        assert_eq!(col_in_line("abcd", 100.0, 0, 4, 10.0), 4);
        assert_eq!(col_in_line("abcd", -50.0, 0, 4, 10.0), 0);
        // 负坐标落在折行的下一条视觉行上时，落到段内对应的字符
        assert_eq!(col_in_line("abcd", -50.0, 2, 4, 10.0), 2);
        // limit 截断折行能画到的字符
        assert_eq!(col_in_line("abcd", 100.0, 0, 2, 10.0), 2);
    }

    #[test]
    fn col_in_line_counts_wide_characters_as_two_cells() {
        // 「中」宽 1.0em = 10px，'a' 宽 6px → 边界在 0 / 5 / 13
        assert_eq!(col_in_line("中a", 4.9, 0, 2, 10.0), 0);
        assert_eq!(col_in_line("中a", 5.1, 0, 2, 10.0), 3);
        assert_eq!(col_in_line("中a", 12.9, 0, 2, 10.0), 3);
        assert_eq!(col_in_line("中a", 13.1, 0, 2, 10.0), 4);
    }

    #[test]
    fn overlay_selection_stays_ordered_when_a_highlight_sits_after_it() {
        // 选区落在两段高亮之间（典型：正文只有行尾 CRLF 标签高亮）——
        // 补齐的选区段必须插在高亮**之前**，否则区间乱序会让 GPUI panic 并 abort。
        let sel = Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 0.5,
        };
        let tag = HighlightStyle {
            background_color: Some(Hsla {
                h: 0.,
                s: 0.,
                l: 0.,
                a: 1.,
            }),
            ..Default::default()
        };
        let out = overlay_selection(vec![(5..7, tag), (20..24, tag)], 8..12, sel);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [5..7, 8..12, 20..24]);
        assert!(out.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        assert_eq!(out[1].1.background_color, Some(sel));

        // 选区在所有高亮之后
        let out = overlay_selection(vec![(0..4, tag)], 6..9, sel);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..4, 6..9]);

        // 选区在所有高亮之前
        let out = overlay_selection(vec![(8..10, tag)], 1..4, sel);
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [1..4, 8..10]);
    }

    #[test]
    fn overlay_selection_always_returns_sorted_non_overlapping_runs() {
        // 穷举小范围的区间 / 选区组合，任何一组都不能乱序或重叠
        let sel_color = Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 0.5,
        };
        let style = HighlightStyle {
            background_color: Some(Hsla {
                h: 0.,
                s: 0.,
                l: 1.,
                a: 1.,
            }),
            ..Default::default()
        };
        for a in 0..4usize {
            for b in a..5usize {
                for c in b..5usize {
                    for d in c..6usize {
                        for s in 0..5usize {
                            for e in s..6usize {
                                let out = overlay_selection(
                                    vec![(a..b, style), (c..d, style)],
                                    s..e,
                                    sel_color,
                                );
                                assert!(
                                    out.windows(2).all(|w| w[0].0.end <= w[1].0.start),
                                    "乱序：选区 {s}..{e}，高亮 {a}..{b} / {c}..{d}，输出 {:?}",
                                    out.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>()
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn overlay_selection_covers_the_whole_range_and_stays_ordered() {
        let tag = Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 1.,
        };
        let sel = Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 0.5,
        };
        let highlight = HighlightStyle {
            color: Some(tag),
            background_color: Some(tag),
            ..Default::default()
        };
        let out = overlay_selection(vec![(0..2, highlight), (4..6, highlight)], 1..5, sel);
        // 有序、不重叠
        assert!(out.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        // 选区里没有任何空隙：底色一路铺到 ends
        let covered: Vec<_> = out
            .iter()
            .filter(|(_, style)| style.background_color == Some(sel))
            .map(|(range, _)| range.clone())
            .collect();
        assert_eq!(covered, [1..2, 2..4, 4..5]);
        // 选区之外的原有高亮保持不变
        assert_eq!(out[0].0, 0..1);
        assert_eq!(out[out.len() - 1].0, 5..6);
    }

    #[test]
    fn overlay_selection_without_highlights_paints_one_run() {
        let sel = Hsla {
            h: 0.,
            s: 0.,
            l: 0.,
            a: 0.5,
        };
        let out = overlay_selection(Vec::new(), 2..5, sel);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 2..5);
        assert_eq!(out[0].1.background_color, Some(sel));
        // 空选区不产生任何区间
        assert!(overlay_selection(Vec::new(), 3..3, sel).is_empty());
    }

    #[test]
    fn hard_line_metrics_counts_every_physical_line() {
        // 末尾换行不额外占一行：接收帧以 \r\n 结束时不应多出一条空白
        let metrics = hard_line_metrics("ab\ncd\n", 10.0);
        assert_eq!(metrics.len(), 2);
        assert_eq!(metrics[0].chars, 2.0);
        assert_eq!(metrics[1].chars, 2.0);
        assert!(metrics[0].width > 0.0);

        // 真正的空行（连续两个换行）要保留
        let with_blank = hard_line_metrics("ab\n\ncd", 10.0);
        assert_eq!(with_blank.len(), 3);
        assert_eq!(with_blank[1].chars, 0.0);

        // \r 记作 1 个字符（与渲染出来的文本一致），不会另起一行
        let crlf = hard_line_metrics("a\r\n", 10.0);
        assert_eq!(crlf.len(), 1);
        assert_eq!(crlf[0].chars, 2.0);

        // 没有换行时只有一段
        let single = hard_line_metrics("RS485_SendData:01", 10.0);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].chars, 17.0);
    }

    #[test]
    fn char_width_estimate_treats_wide_characters_as_two_cells() {
        assert_eq!(char_em('a'), CHAR_WIDTH_RATIO);
        assert_eq!(char_em('中'), 1.0);
        assert!(char_em('中') > char_em('a'));
    }

    #[test]
    fn fmt_ts_formats_time_of_day() {
        // 1970-01-01 00:00:00.000 UTC
        assert_eq!(fmt_ts(0, 0), "00:00:00.000");
        assert_eq!(fmt_ts(3_723_456, 0), "01:02:03.456");
        // +8 小时
        assert_eq!(fmt_ts(0, 480), "08:00:00.000");
        // 跨天回绕
        assert_eq!(fmt_ts(86_400_000, 0), "00:00:00.000");
    }

    #[test]
    fn row_style_rounds_line_height() {
        let mut s = Settings::default();
        s.log_font_size = 12.5;
        let style = RowStyle::new(&s);
        assert_eq!(style.line_h, 19.0);
        assert_eq!(style.base_row_h(), 21.0);
    }

    #[test]
    fn tint_follows_log_tint_switch() {
        let mut s = Settings::default();
        s.density.log_tint = false;
        assert!(RowStyle::new(&s).tint[0].is_none());
        s.density.log_tint = true;
        let style = RowStyle::new(&s);
        assert!(style.tint[0].is_some());
        assert!(style.tint[1].is_some());
        // SYS 行没有淡色底
        assert!(style.tint[2].is_none());
    }

    #[test]
    fn tag_background_follows_tag_solid() {
        let mut s = Settings::default();
        s.density.tag_solid = false;
        assert!(!RowStyle::new(&s).tag_solid);
        s.density.tag_solid = true;
        assert!(RowStyle::new(&s).tag_solid);
    }
}
