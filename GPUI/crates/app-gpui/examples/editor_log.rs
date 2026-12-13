//! 只读 Editor 日志原型（独立实验，不影响正式日志视图）。
//!
//! 目的：
//! - 用 gpui-kit 的只读 `Editor` 当整块日志文本，验证拖选/复制/光标是否稳定；
//! - 实测高频追加（默认 10000 行/秒）时的批处理耗时与帧率；
//! - 对比“保留 3000 行窗口”和“不裁剪”两种模式的代价。
//!
//! 运行：
//! ```powershell
//! $env:PROTO_LPS = 10000      # 每秒追加行数（默认 10000）
//! $env:PROTO_CAP = 3000       # 保留行数上限（0 = 不裁剪，默认 0）
//! $env:PROTO_MAX = 300000     # 追加到多少行后停止（默认 300000）
//! cargo run -p serialtools-gpui --example editor_log
//! ```
//!
//! 快捷键：Space 暂停/继续，F 跟随到底，S 选区期间是否暂停追加。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Editor, EditorState, TextDecoration, TextDecorationCollection};
use gpui_kit::*;

const TICK: Duration = Duration::from_millis(16);

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// 把一组装饰的字节区间整体平移；完全落在负区间的丢弃。
fn offset_decorations(decs: Vec<TextDecoration>, offset: isize) -> Vec<TextDecoration> {
    decs.into_iter()
        .filter_map(|mut decoration| {
            let start = decoration.range.start as isize + offset;
            let end = decoration.range.end as isize + offset;
            if end <= 0 {
                return None;
            }
            decoration.range = start.max(0) as usize..end as usize;
            Some(decoration)
        })
        .collect()
}

struct Proto {
    editor: Entity<EditorState>,
    /// 时间戳 / 方向 / 正文的着色装饰集合
    decorations: TextDecorationCollection,
    /// 尚未提交的装饰（节流提交，避免每批都重建装饰索引）
    pending_decorations: Vec<TextDecoration>,
    decor_ms: u64,
    decor_last: Instant,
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
    /// 首帧布局完成后再滚到底（预填时 content_height 还是 0）
    need_bottom: bool,
    /// 上一次追加的时间，用于按真实经过时间补足行数
    last_tick: Instant,
}

impl Proto {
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
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lps = env_usize("PROTO_LPS", 10_000);
        let cap = env_usize("PROTO_CAP", 0);
        let fill = env_usize("PROTO_FILL", 0);

        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .line_number(env_usize("PROTO_LINENO", 1) != 0)
                .default_value("");
            state.set_soft_wrap(env_usize("PROTO_WRAP", 1) != 0, window, cx);
            state
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let decorations = editor.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });

        let ticker = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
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
            decorations,
            pending_decorations: Vec::new(),
            decor_ms: env_usize("PROTO_DECOR_MS", 0) as u64,
            decor_last: Instant::now(),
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
            need_bottom: false,
            last_tick: Instant::now(),
        };
        if fill > 0 {
            let mut lines = Vec::new();
            let mut decs = this.make_batch(fill, &mut lines);
            if this.cap > 0 {
                let keep = fill.min(this.cap);
                let dropped_bytes: usize = lines.iter().take(fill - keep).map(|s| s.len()).sum();
                for line in lines.iter().skip(fill - keep) {
                    this.ring.push_back(line.clone());
                }
                let text: String = this.ring.iter().map(|s| s.as_str()).collect();
                decs = offset_decorations(decs, -(dropped_bytes as isize));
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
            this.decorations.set(decs, cx);
            this.appended_total = this.line_count;
        }
        this
    }

    fn make_batch(&mut self, count: usize, out: &mut Vec<String>) -> Vec<TextDecoration> {
        out.clear();
        out.reserve(count);
        let ts_style = HighlightStyle {
            color: Some(Hsla::from(rgb(0x8a93a5))),
            ..Default::default()
        };
        let body_style = HighlightStyle {
            color: Some(Hsla::from(rgb(0x1c2130))),
            ..Default::default()
        };
        let mut decorations = Vec::with_capacity(count * 3);
        let mut base = 0;
        for _ in 0..count {
            self.seq += 1;
            let seq = self.seq;
            let dir = match seq % 5 {
                0 => "TX",
                1 => "SYS",
                _ => "RX",
            };
            let (dir_color, dir_bg) = match dir {
                "TX" => (rgb(0xb45309), Some(rgb(0xfef3c7))),
                "SYS" => (rgb(0x6b7385), None),
                _ => (rgb(0x0f766e), Some(rgb(0xe6f5f3))),
            };
            let body = match dir {
                "SYS" => format!("SYS  currentSec: Time is 2026-12-13 18:{:02}:{:02}", seq / 60 % 60, seq % 60),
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
            let line = format!("18:{:02}:{:02}.{:03}  {:<3}  {}\n", min, sec, ms, dir, body);
            // 时间戳 12 字节，两个空格，方向 3 字节，两个空格，正文
            let ts = base..base + 12;
            let dir_range = base + 14..base + 17;
            let body_range = base + 19..base + 19 + body.len();
            let mut dir_style = HighlightStyle {
                color: Some(Hsla::from(dir_color)),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            };
            if let Some(bg) = dir_bg {
                dir_style.background_color = Some(Hsla::from(bg));
            }
            decorations.push(TextDecoration::new(ts, ts_style));
            decorations.push(TextDecoration::new(dir_range, dir_style));
            decorations.push(TextDecoration::new(body_range, body_style));
            base += line.len();
            out.push(line);
        }
        decorations
    }

    fn flush_decorations(&mut self, cx: &mut Context<Self>) {
        if self.pending_decorations.is_empty() {
            return;
        }
        if self.decor_ms > 0 && self.decor_last.elapsed() < Duration::from_millis(self.decor_ms) {
            return;
        }
        self.flush_decorations_now(cx);
    }

    fn flush_decorations_now(&mut self, cx: &mut Context<Self>) {
        if self.pending_decorations.is_empty() {
            return;
        }
        let decorations = std::mem::take(&mut self.pending_decorations);
        self.decorations.append(decorations, cx);
        self.decor_last = Instant::now();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tick_stats();
        if self.need_bottom {
            let height = self.editor.read(cx).content_height_f64();
            if height > 0.0 && Proto::scroll_to_bottom(&self.editor, cx) {
                self.need_bottom = false;
            }
        }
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
        let batch_decorations = self.make_batch(count, &mut lines);

        let started = Instant::now();
        if self.cap > 0 {
            for line in &lines {
                self.ring.push_back(line.clone());
            }
        }
        {
            let batch: String = lines.iter().map(|s| s.as_str()).collect();
            let start = self.editor.read(cx).text().len();
            self.editor.update(cx, |state, cx| {
                let len = state.text().len();
                state.set_selected_range(len..len, cx);
                state.insert(batch, window, cx);
            });
            self.pending_decorations
                .extend(offset_decorations(batch_decorations, start as isize));
            self.flush_decorations(cx);
            if self.follow {
                Proto::scroll_to_bottom(&self.editor, cx);
            }
            self.line_count += lines.len();
        }
        if self.cap > 0 && self.ring.len() > self.cap + self.trim_extra {
            // 裁头前先把待提交的装饰落到集合里，之后由集合自动跟随删除
            self.flush_decorations_now(cx);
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
                    // 选区整体左移；落在被删区域里的夹到 0
                    let shift = |v: usize| v.saturating_sub(dropped_bytes);
                    let start = shift(selection.start);
                    let end = shift(selection.end);
                    if !selection.is_empty() {
                        state.set_selected_range_with_direction(start..end, reversed, cx);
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
            "行数 {} / 上限 {}   追加 {:.0} 行/秒   本批 {:.1} ms（均值 {:.1}）   重建 {:.1} ms（均值 {:.1}）   FPS {:.1}   选区 {} 字符   跳过 {} 批",
            self.line_count,
            self.max_lines,
            self.lps_actual,
            self.last_append_ms,
            self.append_ms_avg,
            self.last_trim_ms,
            self.trim_ms_avg,
            self.fps,
            self.selection_len,
            self.skipped_batches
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
