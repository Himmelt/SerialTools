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

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::async_util::Receiver;
use gpui_kit::base::{v_virtual_list, VirtualListScrollHandle};
use gpui_kit::component::input::{InputEvent, InputState};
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
        }
    }

    /// 单行（不折行）时的行盒高度。
    fn base_row_h(&self) -> f32 {
        self.line_h + 2.0 * self.pad_y
    }
}

/// 方向在配色数组里的下标。
fn dir_ix(dir: LineDir) -> usize {
    match dir {
        LineDir::Rx => 0,
        LineDir::Tx => 1,
        LineDir::Sys => 2,
    }
}

fn dir_label(dir: LineDir) -> &'static str {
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
fn body_of(line: &LogLine, hex: bool) -> &str {
    match line.dir {
        LineDir::Sys => &line.text,
        _ if hex => &line.hex_text,
        _ => &line.text,
    }
}

/// 把不可见字符换成可读标签：CR / LF / TAB / NUL / ESC / BEL / `0xHH`。
///
/// 与 `LogPanel.tsx` 的 `invisParts` 逐条对齐。
fn invis_parts(text: &str) -> Vec<(bool, String)> {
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
    /// `size_vec` 的高度和（贴底计算用，避免每次全表求和）
    content_h: f32,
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
            content_h: 0.0,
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
        // 先按「当前实际位置」判定是否贴底：用户上滚后这里会变成 false
        let at_bottom = self.is_at_bottom();
        let start = self.buffer.len();
        let outcome = self.buffer.extend(lines);
        self.apply_batch_to_filter(start, &outcome);
        let dropped_px = self.sync_sizes();
        // 换行模式下续写行会改变折行行数，按覆盖下标就地修正尺寸表
        if self.recv.wrap {
            for &ix in &outcome.changed {
                self.refresh_row_size(ix as usize);
            }
        }
        if at_bottom {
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
        self.settings = settings.clone();
        self.invis = settings.invis;
        self.style = RowStyle::new(settings);
        self.palette = LogPalette::for_theme(settings.theme);
        let evicted = self.buffer.set_max_lines(settings.log_max_lines);
        if evicted > 0 && self.filtering() {
            self.pending_head_drop += self.filter_index.on_evict(evicted);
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
        self.recv = recv.clone();
        self.paused = recv.paused;
        if hex_changed {
            self.rebuild_filter();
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
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 累计收到的原始字节数。
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// 当前是否贴底。
    pub fn is_at_bottom(&self) -> bool {
        // offset ∈ [max_offset, 0]，越接近 max_offset 越贴底
        let max = self.scroll.max_offset().y.as_f32();
        let cur = self.scroll.offset().y.as_f32();
        (cur - max) <= STICK_THRESHOLD_PX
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
            self.scroll.bounds(),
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
        self.reset_scroll_top();
        self.sizes_dirty = true;
        let _ = self.sync_sizes();
        cx.notify();
    }

    fn reset_scroll_top(&mut self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    // ── 滚动 ────────────────────────────────────────────────────────────

    /// 贴底：把偏移直接写成「内容高 - 视口高」，并向零取整。
    ///
    /// 不用 `scroll_to_bottom()` 的延迟对齐，是因为它算出来的偏移可能带小数
    /// （视口高非整数时），下一帧整块文字就会按新的亚像素相位重栅格化。
    /// 向零取整后的偏移不会超出元素的下限，元素不会把它改回小数。
    fn follow_bottom(&mut self) {
        let viewport_h = self.scroll.bounds().size.height.as_f32();
        if viewport_h <= 0.0 {
            // 还没布局过：交给元素在首帧对齐末行
            self.scroll.scroll_to_bottom();
            return;
        }
        let abs = (self.content_h - viewport_h).max(0.0);
        self.scroll.set_offset(point(px(0.), px(-abs.trunc())));
    }

    /// 头部丢弃 `dropped_px` 像素后把滚动位置下移同样的量，保持可视内容不动。
    fn compensate_scroll(&mut self, dropped_px: f32) {
        let cur = self.scroll.offset().y.as_f32();
        let next = (cur + dropped_px).min(0.0);
        self.scroll.set_offset(point(px(0.), px(next.trunc())));
    }

    /// 偏移带小数时向零取整。
    fn snap_scroll_offset(&self) {
        let cur = self.scroll.offset().y.as_f32();
        if cur.fract() != 0.0 {
            self.scroll.set_offset(point(px(0.), px(cur.trunc())));
        }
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
                dropped = self.size_vec.drain(..take).map(|s| s.height.as_f32()).sum();
                self.content_h -= dropped;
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
            self.content_h = 0.0;
            self.pending_head_drop = 0;
        } else if self.size_vec.len() > n {
            // 非过滤模式：多出来的只可能是被上限裁掉的头部行
            let over = self.size_vec.len() - n;
            let px_dropped: f32 = self.size_vec.drain(..over).map(|s| s.height.as_f32()).sum();
            self.content_h -= px_dropped;
            dropped += px_dropped;
        }

        self.size_vec_key = Some(key);
        self.sizes_dirty = false;

        while self.size_vec.len() < n {
            let ix = self.size_vec.len();
            let h = self.estimate_row_h(ix);
            self.content_h += h;
            self.size_vec.push(size(px(0.), px(h)));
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
        let h = self.estimate_row_h(display_ix);
        let old = self.size_vec[display_ix].height.as_f32();
        if (h - old).abs() < 0.5 {
            return;
        }
        self.size_vec[display_ix] = size(px(0.), px(h));
        self.content_h += h - old;
        self.sizes = Rc::new(self.size_vec.clone());
    }

    fn metrics_key(&self) -> MetricsKey {
        MetricsKey {
            line_h: self.style.line_h,
            pad_y: self.style.pad_y,
            wrap: self.recv.wrap,
            invis: self.invis,
            hex: self.recv.hex,
            ts: self.recv.ts,
            width: self.scroll.bounds().size.width.as_f32(),
        }
    }

    /// 估算第 `ix` 行的行盒高度（取整）。
    ///
    /// 不换行时就是精确值；换行时按等宽字体的字符宽度估算折行数，
    /// 估算偏差由行元素的 `overflow_hidden` 兜住（宁可裁掉，也不与下一行重叠）。
    fn estimate_row_h(&self, ix: usize) -> f32 {
        let base = self.style.base_row_h();
        if !self.recv.wrap {
            return base;
        }
        let width = self.scroll.bounds().size.width.as_f32();
        let Some(line) = self.line_at(ix) else {
            return base;
        };
        if width <= 0.0 {
            return base;
        }
        let char_w = self.style.font_size * CHAR_WIDTH_RATIO;
        let mut reserved = 2.0 * ROW_PAD_X + 2.0 * ROW_GAP + self.style.tag_w;
        if self.recv.ts {
            reserved += TS_CHARS * char_w;
        }
        let avail = (width - reserved).max(char_w);
        let per_line = (avail / char_w).floor().max(1.0);
        // 结尾符以 CR / LF 标签显示，每个标签按 3 个字符宽度估算
        let chars = self.body_text(line).chars().count() as f32
            + line
                .eol
                .as_deref()
                .map_or(0.0, |e| e.chars().count() as f32 * 3.0);
        let rows = (chars / per_line).ceil().max(1.0);
        (base + (rows - 1.0) * self.style.line_h).round()
    }

    // ── 行渲染 ──────────────────────────────────────────────────────────

    /// 正文：SYS 行恒用文本，其余按 hex 开关取用 core 算好的结果。
    fn body_text<'a>(&self, line: &'a LogLine) -> &'a str {
        body_of(line, self.recv.hex)
    }

    fn render_row(&self, line: &LogLine, height: f32) -> Div {
        let st = &self.style;
        let ix = dir_ix(line.dir);
        let wrap = self.recv.wrap;

        let mut row = div()
            .flex()
            .items_baseline()
            .gap(px(ROW_GAP))
            .px(px(ROW_PAD_X))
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

        if let Some(tint) = st.tint[ix] {
            row = row.bg(tint);
        }
        if !wrap {
            row = row.whitespace_nowrap();
        }

        if self.recv.ts {
            row = row.child(
                div()
                    .flex_none()
                    .text_color(self.palette.dim)
                    .child(fmt_ts(line.ts, self.tz_offset_min)),
            );
        }
        row.child(self.render_tag(line.dir))
            .child(self.render_body(line))
    }

    fn render_tag(&self, dir: LineDir) -> Div {
        let st = &self.style;
        let ix = dir_ix(dir);
        let mut tag = div()
            .flex_none()
            .w(px(st.tag_w))
            .text_center()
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

    fn render_body(&self, line: &LogLine) -> Div {
        let wrap = self.recv.wrap;
        let body = self.body_text(line);
        let eol = line.eol.as_deref().unwrap_or("");

        let mut el = div().flex_1().min_w(px(0.));
        if !wrap {
            el = el.whitespace_nowrap().text_ellipsis().overflow_hidden();
        }

        // 正文：invis 打开时把不可见字符换成标签
        let mut parts: Vec<Div> = Vec::new();
        if self.invis {
            for (is_tag, seg) in invis_parts(body) {
                if seg.is_empty() {
                    continue;
                }
                if is_tag {
                    parts.push(self.render_invis_tag(&seg));
                } else {
                    self.push_text(&mut parts, &seg);
                }
            }
        } else {
            self.push_text(&mut parts, body);
        }

        // TX 行的结尾符恒以 CR / LF 标签显示（行高固定，不能直接渲染控制字符）
        for (is_tag, seg) in invis_parts(eol) {
            if seg.is_empty() {
                continue;
            }
            if is_tag {
                parts.push(self.render_invis_tag(&seg));
            } else {
                self.push_text(&mut parts, &seg);
            }
        }

        if parts.len() == 1 && !self.invis && eol.is_empty() && !self.search.is_active() {
            // 纯文本快路径：不套 flex，直接让文字自然折行 / 省略
            return el.child(body.to_string());
        }
        el.flex().flex_wrap().items_baseline().children(parts)
    }

    /// 追加一段普通文本；搜索命中时按区间拆成带底色的片段。
    fn push_text(&self, parts: &mut Vec<Div>, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.search.is_active() {
            parts.push(div().child(text.to_string()));
            return;
        }
        for (hit, seg) in self.search.runs(text) {
            if seg.is_empty() {
                continue;
            }
            if hit {
                parts.push(div().rounded(px(3.)).bg(self.style.hit).child(seg));
            } else {
                parts.push(div().child(seg));
            }
        }
    }

    fn render_invis_tag(&self, label: &str) -> Div {
        let st = &self.style;
        let (fg, bg) = match label {
            "LF" => (st.lf_fg, st.lf_bg),
            "CR" => (st.cr_fg, st.cr_bg),
            _ => (st.invis_fg, st.invis_bg),
        };
        div()
            .px(px(4.))
            .rounded(px(4.))
            .text_size(px(st.tag_font))
            .line_height(px(st.line_h))
            .text_color(fg)
            .bg(bg)
            .child(label.to_string())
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
fn whole_word_glyph(color: Hsla) -> AnyElement {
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
fn ctrl_wheel_direction(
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
fn adjust_log_font_size(current: f32, increase: bool) -> f32 {
    let delta = if increase { 0.5 } else { -0.5 };
    (current + delta).clamp(10.0, 20.0)
}

impl Render for LogPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_search_input(window, cx);
        let _ = self.sync_sizes();
        self.snap_scroll_offset();

        let sizes = self.sizes.clone();
        let list = v_virtual_list(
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
                    rows.push(this.render_row(line, h));
                }
                rows
            },
        )
        .track_scroll(&self.scroll);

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
                .child(div().flex_1().min_h(px(0.)).child(list)),
        )
    }
}

#[cfg(test)]
mod tests {
    // 刻意不用 `use super::*`：父模块的 `use gpui_kit::*` 会把 GPUI 的 `test`
    // 属性宏带进来，遮蔽内置的 `#[test]`（宏展开时递归爆栈）。
    use super::{adjust_log_font_size, ctrl_wheel_direction, fmt_ts, invis_parts, RowStyle};
    use gpui_kit::{point, px, Bounds, ScrollDelta};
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
