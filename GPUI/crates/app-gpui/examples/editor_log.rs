//! 只读 Editor 日志原型（独立实验，不影响正式日志视图）。
//!
//! 目的：
//! - 用 gpui-kit 的只读 `Editor` 当整块日志文本，验证拖选/复制/光标是否稳定；
//! - 实测高频追加（默认 10000 行/秒）时的批处理耗时与帧率；
//! - 对比“保留 3000 行窗口”和“不裁剪”两种模式的代价；
//! - 着色走 `InputHighlighter`（按可见范围现算），避免 `TextDecoration` 的每行索引。
//!
//! 运行：
//! ```powershell
//! $env:PROTO_LPS = 10000      # 每秒追加行数（默认 10000；0 = 只预填不追加）
//! $env:PROTO_FILL = 3000      # 启动时预填行数
//! $env:PROTO_CAP = 3000       # 保留行数上限（0 = 不裁剪）
//! $env:PROTO_TRIM_DELETE = 1  # 裁头用范围删除（0 = set_value 整体重建）
//! $env:PROTO_WRAP = 1         # 软换行
//! $env:PROTO_TICK_MS = 16     # 追加定时器周期（1 = 模拟每 1ms 一帧）
//! $env:PROTO_FOLLOW = 0       # 强制跟随底部
//! cargo run -p serialtools-gpui --example editor_log
//! ```
//!
//! 快捷键：Space 暂停/继续，F 跟随到底，S 选区期间是否暂停追加。

use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{
    Editor, EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope, RopeExt,
};
use gpui_kit::*;

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

// ── 日志着色 ────────────────────────────────────────────────────────────

/// `styles()` 的调用统计：用来确认编辑器请求的是可见范围还是整份文档。
#[derive(Default)]
struct StylesStats {
    calls: AtomicU64,
    bytes: AtomicU64,
    max_range: AtomicUsize,
}

impl StylesStats {
    fn record(&self, len: usize) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(len as u64, Ordering::Relaxed);
        self.max_range.fetch_max(len, Ordering::Relaxed);
    }

    fn snapshot(&self) -> (u64, u64, usize) {
        (
            self.calls.load(Ordering::Relaxed),
            self.bytes.load(Ordering::Relaxed),
            self.max_range.load(Ordering::Relaxed),
        )
    }
}

/// 按固定列宽给时间戳 / 方向 / 正文上色。
///
/// `InputHighlighter::styles` 只对编辑器请求的可见字节范围调用，
/// 不在内存里保存逐行装饰，因此高频追加时不会被装饰索引拖垮。
struct LogHighlighter {
    text: Rope,
    stats: Arc<StylesStats>,
}

impl LogHighlighter {
    fn new(stats: Arc<StylesStats>) -> Self {
        Self {
            text: Rope::new(),
            stats,
        }
    }

    fn ts_style() -> HighlightStyle {
        HighlightStyle {
            color: Some(Hsla::from(rgb(0x8a93a5))),
            ..Default::default()
        }
    }

    fn body_style() -> HighlightStyle {
        HighlightStyle {
            color: Some(Hsla::from(rgb(0x1c2130))),
            ..Default::default()
        }
    }

    fn dir_style(dir: &str) -> HighlightStyle {
        let (color, bg) = match dir.trim() {
            "TX" => (rgb(0xb45309), Some(rgb(0xfef3c7))),
            "SYS" => (rgb(0x6b7385), None),
            _ => (rgb(0x0f766e), Some(rgb(0xe6f5f3))),
        };
        let mut style = HighlightStyle {
            color: Some(Hsla::from(color)),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        if let Some(bg) = bg {
            style.background_color = Some(Hsla::from(bg));
        }
        style
    }
}

impl InputHighlighter for LogHighlighter {
    fn language(&self) -> SharedString {
        "log".into()
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        // ropey 的 Rope 是分块树，clone 只共享块，不复制正文。
        self.text = text.clone();
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let len = self.text.len();
        if len == 0 || range.start >= range.end || range.start >= len {
            return Vec::new();
        }
        self.stats.record(range.end.min(len) - range.start);
        let query_start = range.start;
        let query_end = range.end.min(len);
        let default_style = HighlightStyle::default();
        let mut out = Vec::new();

        let mut row = self.text.offset_to_point(query_start).row;
        let rows = self.text.lines_len();
        while row < rows {
            let line_start = self.text.line_start_offset(row);
            if line_start >= query_end {
                break;
            }
            // 行尾（含换行符）由下一行起点决定
            let full_end = if row + 1 < rows {
                self.text.line_start_offset(row + 1)
            } else {
                len
            };
            let line_len = full_end.saturating_sub(line_start);
            let slice = self.text.slice_line(row);
            let body_len = slice.len();
            let line_str = slice.to_string();
            let dir = line_str.get(14..17).unwrap_or("");
            let segments = [
                (0usize, 12usize, Self::ts_style()),
                (12, 14, default_style.clone()),
                (14, 17, Self::dir_style(dir)),
                (17, 19, default_style.clone()),
                (19, body_len, Self::body_style()),
                // 换行符保持默认样式
                (body_len, line_len, default_style.clone()),
            ];
            for (a, b, style) in segments {
                let a = a.min(line_len);
                let b = b.min(line_len);
                if a >= b {
                    continue;
                }
                let lo = (line_start + a).max(query_start);
                let hi = (line_start + b).min(query_end);
                if lo < hi {
                    out.push((lo..hi, style));
                }
            }
            row += 1;
        }
        out
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

fn log_highlighter_factory(stats: Arc<StylesStats>) -> InputHighlighterFactory {
    Rc::new(move |language: &str| {
        let language = language.to_ascii_lowercase();
        if language == "log" || language == "plaintext" {
            Some(Box::new(LogHighlighter::new(stats.clone())) as Box<dyn InputHighlighter>)
        } else {
            None
        }
    })
}

// ── 原型 ────────────────────────────────────────────────────────────────

struct Proto {
    editor: Entity<EditorState>,
    focus: FocusHandle,
    _ticker: Task<()>,
    /// 每秒追加行数
    lps: usize,
    /// 保留行数（0 = 不裁剪）
    cap: usize,
    /// 超出上限多少行才裁一次（0 = 每批都裁）
    trim_extra: usize,
    /// 裁头用范围删除（true）还是 set_value 整体重建（false）
    trim_delete: bool,
    /// 追加到该行数后停止
    max_lines: usize,
    /// 当前窗口里的行（cap > 0 时维护，用于 set_value 重建）
    ring: VecDeque<String>,
    seq: u64,
    line_count: usize,
    appended_total: usize,
    paused: bool,
    follow: bool,
    pause_on_selection: bool,
    /// 上一秒的统计
    stat_window: Instant,
    stat_lines: usize,
    lps_actual: f32,
    last_append_ms: f32,
    last_trim_ms: f32,
    append_ms_avg: f32,
    trim_ms_avg: f32,
    /// 渲染帧率统计
    frames: u32,
    fps_window: Instant,
    fps: f32,
    selection_len: usize,
    skipped_batches: u64,
    /// `styles()` 调用统计（每秒刷新）
    styles_stats: Arc<StylesStats>,
    styles_calls: u64,
    styles_bytes: u64,
    styles_calls_s: f32,
    styles_bytes_s: f32,
    styles_max: usize,
    /// 上一次追加的时间，用于按真实经过时间补足行数
    last_tick: Instant,
}

impl Proto {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lps = env_usize("PROTO_LPS", 10_000);
        let cap = env_usize("PROTO_CAP", 0);
        let fill = env_usize("PROTO_FILL", 0);
        let styles_stats = Arc::new(StylesStats::default());

        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .line_number(env_usize("PROTO_LINENO", 1) != 0)
                .language("log")
                .default_value("");
            state.set_soft_wrap(env_usize("PROTO_WRAP", 1) != 0, window, cx);
            state.set_highlighter_factory(log_highlighter_factory(styles_stats.clone()), cx);
            state
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let tick_ms = env_usize("PROTO_TICK_MS", 16).max(1);
        let tick = Duration::from_millis(tick_ms as u64);
        let ticker = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(tick).await;
            if this
                .update_in(cx, |this, window, cx| this.tick(window, cx))
                .is_err()
            {
                break;
            }
        });

        let now = Instant::now();
        let mut this = Self {
            editor,
            focus,
            _ticker: ticker,
            lps,
            cap,
            trim_extra: env_usize("PROTO_TRIM_EXTRA", 0),
            trim_delete: env_usize("PROTO_TRIM_DELETE", 0) != 0,
            max_lines: env_usize("PROTO_MAX", 300_000),
            ring: VecDeque::new(),
            seq: 0,
            line_count: 0,
            appended_total: 0,
            paused: false,
            follow: env_usize("PROTO_FOLLOW", 0) != 0,
            pause_on_selection: true,
            stat_window: now,
            stat_lines: 0,
            lps_actual: 0.0,
            last_append_ms: 0.0,
            last_trim_ms: 0.0,
            append_ms_avg: 0.0,
            trim_ms_avg: 0.0,
            frames: 0,
            fps_window: now,
            fps: 0.0,
            selection_len: 0,
            skipped_batches: 0,
            styles_stats,
            styles_calls: 0,
            styles_bytes: 0,
            styles_calls_s: 0.0,
            styles_bytes_s: 0.0,
            styles_max: 0,
            last_tick: Instant::now(),
        };
        if fill > 0 {
            let mut lines = Vec::new();
            this.make_batch(fill, &mut lines);
            if this.cap > 0 {
                let keep = fill.min(this.cap);
                for line in lines.iter().skip(fill - keep) {
                    this.ring.push_back(line.clone());
                }
                let text: String = this.ring.iter().map(|s| s.as_str()).collect();
                this.editor.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                });
                this.line_count = this.ring.len();
            } else {
                let batch: String = lines.iter().map(|s| s.as_str()).collect();
                this.editor.update(cx, |state, cx| {
                    state.set_value(batch, window, cx);
                });
                this.line_count = fill;
            }
            this.appended_total = this.line_count;
        }
        this
    }

    fn make_batch(&mut self, count: usize, out: &mut Vec<String>) {
        out.clear();
        out.reserve(count);
        for _ in 0..count {
            self.seq += 1;
            let seq = self.seq;
            let dir = match seq % 5 {
                0 => "TX",
                1 => "SYS",
                _ => "RX",
            };
            let body = match dir {
                "SYS" => format!(
                    "SYS  currentSec: Time is 2026-12-13 18:{:02}:{:02}",
                    seq / 60 % 60,
                    seq % 60
                ),
                "TX" => format!(
                    "AT_SendCmd:AT+CIPSEND=1,{:02}  55 5A 3F 33 42 2C 36 30 45 15 44 55 00 {:02X}",
                    seq % 97,
                    seq as u8
                ),
                _ => format!(
                    "RS485_SendData:{:02X} {:02X} {:02X} {:02X} {:02X} {:02X}  simcom_RecData: +CSQ: 26,99",
                    seq as u8,
                    (seq >> 8) as u8,
                    (seq >> 16) as u8,
                    (seq >> 24) as u8,
                    (seq >> 32) as u8,
                    (seq >> 40) as u8
                ),
            };
            let ms = (seq * 3) % 1000;
            let sec = (seq / 333) % 60;
            let min = (seq / 20_000) % 60;
            out.push(format!(
                "18:{:02}:{:02}.{:03}  {:<3}  {}\n",
                min, sec, ms, dir, body
            ));
        }
    }

    fn scroll_to_bottom(editor: &Entity<EditorState>, cx: &mut Context<Self>) -> bool {
        editor.update(cx, |state, cx| {
            let Some(rows) = state.visible_row_range() else {
                return false;
            };
            if rows.is_empty() {
                return false;
            }
            let line_h = state
                .line_height()
                .map(|p| p.as_f32() as f64)
                .unwrap_or(20.0);
            let viewport_h = rows.len() as f64 * line_h;
            let target = -(state.content_height_f64() - viewport_h).max(0.0);
            state.set_scroll_y_f64(target, cx);
            true
        })
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tick_stats();
        if self.paused || self.lps == 0 || self.line_count >= self.max_lines {
            if self.line_count >= self.max_lines {
                self.paused = true;
            }
            return;
        }

        let selection = self.editor.read(cx).selected_range();
        self.selection_len = selection.len();
        if self.pause_on_selection && !selection.is_empty() {
            self.skipped_batches += 1;
            return;
        }

        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        // 按真实经过时间补足，避免定时器抖动导致达不到目标速率
        let count = ((self.lps as f64 * elapsed).round() as usize).clamp(1, self.lps.max(1));
        let mut lines = Vec::new();
        self.make_batch(count, &mut lines);

        let started = Instant::now();
        if self.cap > 0 {
            for line in &lines {
                self.ring.push_back(line.clone());
            }
        }
        {
            let batch: String = lines.iter().map(|s| s.as_str()).collect();
            self.editor.update(cx, |state, cx| {
                let len = state.text().len();
                state.set_selected_range(len..len, cx);
                state.insert(batch, window, cx);
            });
            if self.follow {
                Proto::scroll_to_bottom(&self.editor, cx);
            }
            self.line_count += lines.len();
        }
        if self.cap > 0 && self.ring.len() > self.cap + self.trim_extra {
            let over = self.ring.len().saturating_sub(self.cap);
            let mut dropped_bytes = 0usize;
            for _ in 0..over {
                if let Some(line) = self.ring.pop_front() {
                    dropped_bytes += line.len();
                }
            }
            let trim_started = Instant::now();
            if self.trim_delete {
                // 用「选中头部 + replace("")」做范围删除，避免 set_value 整体重建。
                self.editor.update(cx, |state, cx| {
                    let (selection, reversed) =
                        (state.selected_range(), state.is_selection_reversed());
                    state.set_selected_range(0..dropped_bytes, cx);
                    state.replace("", window, cx);
                    let shift = |v: usize| v.saturating_sub(dropped_bytes);
                    if !selection.is_empty() {
                        state.set_selected_range_with_direction(
                            shift(selection.start)..shift(selection.end),
                            reversed,
                            cx,
                        );
                    }
                });
            } else {
                let text: String = self.ring.iter().map(|s| s.as_str()).collect();
                self.editor.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                });
            }
            if self.follow {
                Proto::scroll_to_bottom(&self.editor, cx);
            }
            self.last_trim_ms = trim_started.elapsed().as_secs_f32() * 1000.0;
            self.trim_ms_avg = self.trim_ms_avg * 0.8 + self.last_trim_ms * 0.2;
            self.line_count = self.ring.len();
        }
        self.last_append_ms = started.elapsed().as_secs_f32() * 1000.0;
        self.append_ms_avg = self.append_ms_avg * 0.8 + self.last_append_ms * 0.2;
        self.appended_total += lines.len();
        self.stat_lines += lines.len();
        cx.notify();
    }

    fn tick_stats(&mut self) {
        let elapsed = self.stat_window.elapsed();
        if elapsed >= Duration::from_secs(1) {
            self.lps_actual = self.stat_lines as f32 / elapsed.as_secs_f32();
            self.stat_lines = 0;
            self.stat_window = Instant::now();

            let (calls, bytes, max_range) = self.styles_stats.snapshot();
            let call_delta = calls.saturating_sub(self.styles_calls);
            let byte_delta = bytes.saturating_sub(self.styles_bytes);
            self.styles_calls = calls;
            self.styles_bytes = bytes;
            self.styles_max = max_range;
            self.styles_calls_s = call_delta as f32 / elapsed.as_secs_f32();
            self.styles_bytes_s = byte_delta as f32 / elapsed.as_secs_f32();
        }
        let fps_elapsed = self.fps_window.elapsed();
        if fps_elapsed >= Duration::from_secs(1) {
            self.fps = self.frames as f32 / fps_elapsed.as_secs_f32();
            self.frames = 0;
            self.fps_window = Instant::now();
        }
    }
}

impl Render for Proto {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frames += 1;
        self.tick_stats();
        self.selection_len = self.editor.read(cx).selected_range().len();

        let status = format!(
            "行数 {} / 上限 {}   追加 {:.0} 行/秒   本批 {:.1} ms（均值 {:.1}）   重建 {:.1} ms（均值 {:.1}）   FPS {:.1}   选区 {} 字符   跳过 {} 批   styles {:.0} 次/秒 {:.1} KB/秒 最大 {} B",
            self.line_count,
            self.max_lines,
            self.lps_actual,
            self.last_append_ms,
            self.append_ms_avg,
            self.last_trim_ms,
            self.trim_ms_avg,
            self.fps,
            self.selection_len,
            self.skipped_batches,
            self.styles_calls_s,
            self.styles_bytes_s / 1024.0,
            self.styles_max
        );
        let flags =
            format!(
            "Space 暂停 {}   F 跟随 {}   S 选区暂停 {}   （只读 Editor，Ctrl+A 全选，Ctrl+C 复制）",
            if self.paused { "开" } else { "关" },
            if self.follow { "开" } else { "关" },
            if self.pause_on_selection { "开" } else { "关" }
        );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "space" => {
                        this.paused = !this.paused;
                        cx.notify();
                    }
                    "f" => {
                        this.follow = !this.follow;
                        cx.notify();
                    }
                    "s" => {
                        this.pause_on_selection = !this.pause_on_selection;
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgb(0xdddddd))
                    .text_size(px(12.))
                    .text_color(rgb(0x333333))
                    .child(status),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(4.))
                    .text_size(px(11.5))
                    .text_color(rgb(0x777777))
                    .child(flags),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .child(Editor::new(&self.editor).readonly(true).h_full()),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(80.), px(60.)),
                    size: size(px(1180.), px(780.)),
                })),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Proto::new(window, cx))
            })
            .detach();
        });
}
