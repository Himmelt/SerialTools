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
use gpui_kit::base::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::*;

use serialtools_core::event::{CoreEvent, Notifier, RxBatch};
use serialtools_core::types::{LineDir, LogLine, RecvOptions, Settings, ThemeMode};

use super::log_buffer::LogBuffer;
use super::log_inbox::LogInbox;

/// 合并窗口：约 60 fps。窗口内到达的所有批次合成一次刷新。
pub const FLUSH_WINDOW: Duration = Duration::from_millis(16);
/// 距底部多少像素以内算「贴底」（与 Tauri2 的 `< 60` 一致）。
pub const STICK_THRESHOLD_PX: f32 = 60.0;
/// 行高 = 字号 × 该系数，取整（与 Tauri2 的 `--ln-lh` 同源）。
pub const LINE_HEIGHT_RATIO: f32 = 1.55;
/// 等宽字体字符宽度占字号的估算比例（仅用于换行模式估算行高）。
pub const CHAR_WIDTH_RATIO: f32 = 0.6;
/// 日志区等宽字体。
pub const MONO_FONT: &str = "Cascadia Mono";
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
    palette_override: Option<LogPalette>,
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
    /// `sizes` 对应的 (行数, 度量)
    sizes_key: Option<(usize, MetricsKey)>,
    /// `size_vec` 对应的度量
    size_vec_key: Option<MetricsKey>,
    /// `size_vec` 的高度和（贴底计算用，避免每次全表求和）
    content_h: f32,
}

impl LogPanel {
    /// 用默认设置创建。
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with_settings(Settings::default(), cx)
    }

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
            palette_override: None,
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

    /// 数据面入口：只处理 [`CoreEvent::Rx`]，其余变体交给外壳的其他部分。
    /// **任意线程可调用**。
    pub fn handle_core_event(&self, event: CoreEvent) {
        if let CoreEvent::Rx(batch) = event {
            self.push_batch(batch);
        }
    }

    /// 生成给 core 的 [`Notifier`]（在 UI 线程上调用一次，之后可跨线程使用）。
    pub fn notifier(&self) -> Notifier {
        let inbox = self.inbox.clone();
        Arc::new(move |event: CoreEvent| {
            if let CoreEvent::Rx(batch) = event {
                inbox.push(&batch.session, batch.lines, batch.bytes);
            }
        })
    }

    /// 收件箱句柄：外壳的数据面直接往这里塞行（任意线程可调用）。
    pub fn inbox(&self) -> Arc<LogInbox> {
        self.inbox.clone()
    }

    /// 只接收指定会话的批次（`None` = 全部）。
    pub fn set_session(&self, session: Option<String>) {
        self.inbox.set_session(session);
    }

    /// 立即取走收件箱并刷新（不等下一个合并窗口）。
    pub fn flush_now(&mut self, cx: &mut Context<Self>) {
        self.flush_inbox(cx);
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
        self.buffer.extend(lines);
        let dropped_px = self.sync_sizes();
        if at_bottom {
            self.follow_bottom();
        } else if dropped_px > 0.0 {
            self.compensate_scroll(dropped_px);
        }
        cx.notify();
    }

    // ── 状态入口 ────────────────────────────────────────────────────────

    /// 应用新的全局设置（字号、配色、密度、行数上限、invis 开关…）。
    pub fn set_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        self.settings = settings.clone();
        self.invis = settings.invis;
        self.style = RowStyle::new(settings);
        self.palette = self
            .palette_override
            .unwrap_or_else(|| LogPalette::for_theme(settings.theme));
        self.buffer.set_max_lines(settings.log_max_lines);
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 应用接收选项（hex / 时间戳 / 自动换行）。
    pub fn set_recv_options(&mut self, recv: &RecvOptions, cx: &mut Context<Self>) {
        self.recv = recv.clone();
        self.paused = recv.paused;
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 暂停状态与待显示行数（暂停期间 core 只累加 `pending_count`）。
    pub fn set_paused(&mut self, paused: bool, pending_count: u64, cx: &mut Context<Self>) {
        self.paused = paused;
        self.pending_count = pending_count;
        cx.notify();
    }

    /// 只更新待显示行数。
    pub fn set_pending_count(&mut self, pending_count: u64, cx: &mut Context<Self>) {
        if self.pending_count != pending_count {
            self.pending_count = pending_count;
            cx.notify();
        }
    }

    /// 覆盖日志区基础配色（主题由别的模块实现时可注入）；后续 `set_settings` 不会覆盖它。
    pub fn set_palette(&mut self, palette: LogPalette, cx: &mut Context<Self>) {
        self.palette_override = Some(palette);
        self.palette = palette;
        cx.notify();
    }

    /// 注入与 UTC 的分钟偏移，让时间戳显示本地时间。
    pub fn set_tz_offset_minutes(&mut self, minutes: i32) {
        self.tz_offset_min = minutes;
    }

    /// 清空日志。
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        let _ = self.sync_sizes();
        cx.notify();
    }

    /// 当前行数。
    pub fn line_count(&self) -> usize {
        self.buffer.len()
    }

    /// 累计收到的原始字节数。
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// 滚动句柄（外壳可用它做「回到底部」等操作）。
    pub fn scroll_handle(&self) -> &VirtualListScrollHandle {
        &self.scroll
    }

    /// 当前是否贴底。
    pub fn is_at_bottom(&self) -> bool {
        // offset ∈ [max_offset, 0]，越接近 max_offset 越贴底
        let max = self.scroll.max_offset().y.as_f32();
        let cur = self.scroll.offset().y.as_f32();
        (cur - max) <= STICK_THRESHOLD_PX
    }

    /// 立即贴底。
    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.follow_bottom();
        cx.notify();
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

    /// 把 `size_vec` 对齐到缓冲，并按需生成新的 `Rc` 快照。
    ///
    /// 返回本次因为**头部丢弃**而移除的高度（像素），供滚动补偿使用。
    ///
    /// 维护策略：
    /// - 行数与度量都没变 → 直接返回，`sizes` 保持同一个 `Rc`（零成本）；
    /// - 只是行数变化 → 在自有 `Vec` 上增量 `push` / 头部 `drain`；
    /// - 度量变化（字号、换行、宽度…）→ 整表重算（只在设置变化时发生）。
    ///
    /// 无论哪种情况，`Rc` 快照都只在**真正变化**时重建，不随每帧重建。
    fn sync_sizes(&mut self) -> f32 {
        let n = self.buffer.len();
        let key = self.metrics_key();
        if self.sizes_key == Some((n, key)) {
            return 0.0;
        }

        let mut dropped = 0.0;
        if self.size_vec_key != Some(key) {
            // 度量变了：旧尺寸全部作废
            self.size_vec.clear();
            self.content_h = 0.0;
            self.size_vec_key = Some(key);
        } else if self.size_vec.len() > n {
            let extra = self.size_vec.len() - n;
            dropped = self
                .size_vec
                .drain(..extra)
                .map(|s| s.height.as_f32())
                .sum();
            self.content_h -= dropped;
        }

        while self.size_vec.len() < n {
            let ix = self.size_vec.len();
            let h = self.estimate_row_h(ix);
            self.content_h += h;
            self.size_vec.push(size(px(0.), px(h)));
        }

        self.sizes = Rc::new(self.size_vec.clone());
        self.sizes_key = Some((n, key));
        dropped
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
        let Some(line) = self.buffer.get(ix) else {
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
            + line.eol.as_deref().map_or(0.0, |e| e.chars().count() as f32 * 3.0);
        let rows = (chars / per_line).ceil().max(1.0);
        (base + (rows - 1.0) * self.style.line_h).round()
    }

    // ── 行渲染 ──────────────────────────────────────────────────────────

    /// 正文：SYS 行恒用文本，其余按 hex 开关取用 core 算好的结果。
    fn body_text<'a>(&self, line: &'a LogLine) -> &'a str {
        match line.dir {
            LineDir::Sys => &line.text,
            _ => {
                if self.recv.hex {
                    &line.hex_text
                } else {
                    &line.text
                }
            }
        }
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
                parts.push(if is_tag {
                    self.render_invis_tag(&seg)
                } else {
                    div().child(seg)
                });
            }
        } else if !body.is_empty() {
            parts.push(div().child(body.to_string()));
        }

        // TX 行的结尾符恒以 CR / LF 标签显示（行高固定，不能直接渲染控制字符）
        for (is_tag, seg) in invis_parts(eol) {
            if seg.is_empty() {
                continue;
            }
            parts.push(if is_tag {
                self.render_invis_tag(&seg)
            } else {
                div().child(seg)
            });
        }

        if parts.len() == 1 && !self.invis && eol.is_empty() {
            // 纯文本快路径：不套 flex，直接让文字自然折行 / 省略
            return el.child(body.to_string());
        }
        el.flex().flex_wrap().items_baseline().children(parts)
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
}

impl Render for LogPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    let Some(line) = this.buffer.get(ix) else {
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
        let mut panel = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(self.palette.panel)
            .font_family(self.mono_family.clone())
            .text_size(px(self.style.font_size));

        if let Some(hint) = hint {
            panel = panel.child(
                div()
                    .flex_none()
                    .px(px(ROW_PAD_X))
                    .py(px(2.))
                    .text_size(px(12.))
                    .text_color(self.palette.hint)
                    .whitespace_nowrap()
                    .child(hint),
            );
        }

        panel.child(div().flex_1().min_h(px(0.)).child(list))
    }
}

#[cfg(test)]
mod tests {
    // 刻意不用 `use super::*`：父模块的 `use gpui_kit::*` 会把 GPUI 的 `test`
    // 属性宏带进来，遮蔽内置的 `#[test]`（宏展开时递归爆栈）。
    use super::{RowStyle, fmt_ts, invis_parts};
    use serialtools_core::types::Settings;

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
