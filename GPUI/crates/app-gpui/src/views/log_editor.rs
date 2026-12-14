//! 日志面板（Editor 版）：整块日志是**一个只读 `Editor` 文档**。
//!
//! 与 [`super::log_panel`]（每行一个 `SelectableText` 的虚拟列表）的分工：
//! 列表版按行参与 window selection，拖选跨虚拟滚动时选区会整段消失；这里把全部
//! 日志行拼成单一文本，拖选 / 复制 / 光标全部交给编辑器自己处理。
//!
//! 几条被实测约束过的做法（数据见 `GPUI/docs/log-editor-handoff.md`）：
//!
//! - **追加**用「光标移到末尾 + `insert`」，**裁头**用「选中头部 + `replace("")`」。
//!   只有 `set_value` 会清空 undo 历史，代价是整体重建，因此**不做周期性重建**。
//! - **所有文本编辑都发生在 `render` 里**：合并窗口（16 ms）只把缓冲差量记进
//!   [`Pending`]（**必须就地合并**：隐藏的 tab 不会被渲染，差量会一直攒着）。
//!   `EditorState` 的编辑 API 需要 `&mut Window`，渲染时才有。
//! - **着色走 `InputHighlighter::styles`**（只对可见字节范围调用），不在内存里保存
//!   逐行装饰；每行的结构（时间戳 / 方向 / 正文 / 结尾符的字节区间）由 [`LineSpan`] 给出。
//! - **重建一律分批 `insert`**：一次性 `set_value` 装 30 万行峰值 731 MB，
//!   分批插入时同规模只有 166 MB。

// 当前日志视图走 `log_panel`（列表 + 自研选区）；这份 Editor 版保留作对照，
// 暂不接线，因此允许存在没有调用方的实现。
#![allow(dead_code)]

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::async_util::Receiver;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::input::{
    Editor, EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputEvent,
    InputHighlighter, InputHighlighterFactory, InputState, Rope, RopeExt,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use serialtools_core::event::RxBatch;
use serialtools_core::search::{SearchFlag, SearchOptions, SearchQuery};
use serialtools_core::types::{LogLine, RecvOptions, Settings};

use crate::components::{search_input, HintExt};
use crate::dlog;
use crate::icons;
use crate::model::AppModel;
use crate::theme::{mono_family, DesignTheme as _};

use super::log_buffer::LogBuffer;
use super::log_inbox::LogInbox;
use super::log_panel::{
    adjust_log_font_size, body_of, ctrl_wheel_direction, dir_ix, dir_label, fmt_ts, invis_parts,
    whole_word_glyph, LogPalette,
};

/// 合并窗口：约 60 fps。
pub const FLUSH_WINDOW: Duration = Duration::from_millis(16);
/// 距底部多少像素以内算「贴底」。
pub const STICK_THRESHOLD_PX: f64 = 60.0;
/// 判定「用户自己滚过」的最小位移：一档滚轮只有几十像素，必须够小。
const USER_SCROLL_EPSILON: f64 = 2.0;
/// 重建时每批写入的行数：批越小峰值越低，批越大往返次数越少。
pub const REBUILD_CHUNK_LINES: usize = 2000;

// ── 行结构 ──────────────────────────────────────────────────────────────

/// 一行在文档里的字节区间与内部分段。
///
/// 行文本形如 `{ts}  {dir}  {body}{eol}\n`：
/// `[0, ts_len)` 时间戳、`[ts_len+2, ts_len+5)` 方向、`[body_off, eol_off)` 正文、
/// `[eol_off, end)` 结尾符标签，`end` 含行尾换行符。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineSpan {
    /// 行首在文档里的字节偏移
    pub start: u32,
    /// 行尾（含 `\n`）的字节偏移
    pub end: u32,
    /// 时间戳字节数（关闭时间戳时为 0）
    pub ts_len: u8,
    /// 正文起始（相对行首）
    pub body_off: u32,
    /// 结尾符标签起始（相对行首）
    pub eol_off: u32,
    /// 方向下标，见 [`dir_ix`]
    pub dir: u8,
}

/// 一行文本的拼装选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FmtOpts {
    pub ts: bool,
    pub invis: bool,
    pub hex: bool,
}

/// 把一行日志拼成文档里的一行文本，并给出它的分段。
///
/// 时间戳 12 字节 + 两空格 + 方向 3 字节 + 两空格是固定列宽，
/// 因此着色只需要按字节偏移切，不必在内存里保存逐行装饰。
pub fn format_line(
    line: &LogLine,
    opts: FmtOpts,
    tz_offset_min: i32,
    start: u32,
) -> (String, LineSpan) {
    let mut out = String::with_capacity(96);
    let ts_len = if opts.ts {
        out.push_str(&fmt_ts(line.ts, tz_offset_min));
        out.push_str("  ");
        12u16
    } else {
        0
    };
    // 方向补齐到 3 列（RX / TX 后面补一个空格），整列对齐、着色也只需按固定偏移切
    let label = dir_label(line.dir);
    out.push_str(label);
    for _ in label.len()..3 {
        out.push(' ');
    }
    out.push_str("  ");
    let body_off = (ts_len + 2 + 3 + 2) as u32;
    let body = body_of(line, opts.hex);
    if opts.invis {
        for (_, seg) in invis_parts(body) {
            out.push_str(&seg);
        }
    } else {
        out.push_str(body);
    }
    let eol_off = out.len() as u32;
    // 结尾符始终展开成 `CR` / `LF` 标签：直接留着控制字符会让行高与选区错乱
    for (_, seg) in invis_parts(line.eol.as_deref().unwrap_or("")) {
        out.push_str(&seg);
    }
    out.push('\n');
    // end 是**文档里的绝对偏移**（行首 + 本行长度），追加/裁头全靠它接续
    let end = start + out.len() as u32;

    (
        out,
        LineSpan {
            start,
            end,
            ts_len: ts_len as u8,
            body_off,
            eol_off,
            dir: dir_ix(line.dir) as u8,
        },
    )
}

/// 把 `ix` 之后所有行的偏移整体平移 `delta` 字节。
fn shift_spans(spans: &mut [LineSpan], from: usize, delta: i64) {
    if delta == 0 {
        return;
    }
    for span in &mut spans[from..] {
        span.start = (span.start as i64 + delta).max(0) as u32;
        span.end = (span.end as i64 + delta).max(0) as u32;
    }
}

// ── 着色 ────────────────────────────────────────────────────────────────

/// 着色需要的配色与查询，与行结构一起放在共享状态里：
/// 高亮器由编辑器内部持有，`styles()` 只能读，改配色 / 查询时由面板回写。
#[derive(Clone, Default)]
struct HighlightCfg {
    dim: Hsla,
    text: Hsla,
    sys: Hsla,
    dir_fg: [Hsla; 3],
    dir_bg: [Hsla; 3],
    dir_solid: bool,
    eol_fg: Hsla,
    eol_bg: Hsla,
    hit: Hsla,
    search: Rc<SearchQuery>,
}

impl HighlightCfg {
    fn from_settings(settings: &Settings, search: Rc<SearchQuery>) -> Self {
        let palette = LogPalette::for_theme(settings.theme);
        Self {
            dim: palette.dim,
            text: palette.text,
            sys: palette.sys,
            dir_fg: [
                parse(&settings.tag_rx_fg, "#0f766e"),
                parse(&settings.tag_tx_fg, "#5b4be0"),
                parse(&settings.tag_sys_fg, "#6b7385"),
            ],
            dir_bg: [
                parse(&settings.tag_rx_bg, "#e6f5f3"),
                parse(&settings.tag_tx_bg, "#eef0ff"),
                parse(&settings.tag_sys_bg, "#eef0f3"),
            ],
            dir_solid: settings.density.tag_solid,
            eol_fg: parse(&settings.invis_tag_fg, "#f59e0b"),
            eol_bg: parse(&settings.invis_tag_bg, "#3b2f14"),
            hit: Hsla {
                a: 0.28,
                ..parse(&settings.accent, "#5b4be0")
            },
            search,
        }
    }
}

fn parse(value: &str, fallback: &str) -> Hsla {
    Rgba::try_from(value)
        .or_else(|_| Rgba::try_from(fallback))
        .map(Hsla::from)
        .unwrap_or_default()
}

/// 行结构与配色，面板与高亮器共享。
#[derive(Default)]
struct HighlightShared {
    spans: Vec<LineSpan>,
    cfg: HighlightCfg,
}

struct LogHighlighter {
    text: Rope,
    shared: Rc<RefCell<HighlightShared>>,
}

impl LogHighlighter {
    fn ts_style(cfg: &HighlightCfg) -> HighlightStyle {
        HighlightStyle {
            color: Some(cfg.dim),
            ..Default::default()
        }
    }

    fn body_style(cfg: &HighlightCfg, dir: usize) -> HighlightStyle {
        HighlightStyle {
            color: Some(if dir == 2 { cfg.sys } else { cfg.text }),
            ..Default::default()
        }
    }

    fn dir_style(cfg: &HighlightCfg, dir: usize) -> HighlightStyle {
        let mut style = HighlightStyle {
            color: Some(cfg.dir_fg[dir]),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        if cfg.dir_solid {
            style.background_color = Some(cfg.dir_bg[dir]);
        }
        style
    }

    fn eol_style(cfg: &HighlightCfg) -> HighlightStyle {
        HighlightStyle {
            color: Some(cfg.eol_fg),
            background_color: Some(cfg.eol_bg),
            ..Default::default()
        }
    }

    fn hit_style(cfg: &HighlightCfg) -> HighlightStyle {
        HighlightStyle {
            background_color: Some(cfg.hit),
            ..Default::default()
        }
    }
}

/// 把 `[lo, hi)` 与查询区间求交后追加一段样式。
fn push_clipped(
    out: &mut Vec<(Range<usize>, HighlightStyle)>,
    lo: usize,
    hi: usize,
    query: Range<usize>,
    style: HighlightStyle,
) {
    let lo = lo.max(query.start);
    let hi = hi.min(query.end);
    if lo < hi {
        out.push((lo..hi, style));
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
        // ropey 的分块树 clone 只共享块，不复制正文
        self.text = text.clone();
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let shared = self.shared.borrow();
        let cfg = &shared.cfg;
        let spans = &shared.spans;
        let len = self.text.len();
        let query = range.start.min(len)..range.end.min(len);
        if query.is_empty() || spans.is_empty() {
            return Vec::new();
        }

        let mut out = Vec::new();
        let mut ix = spans.partition_point(|span| (span.end as usize) <= query.start);
        while let Some(span) = spans.get(ix) {
            if span.start as usize >= query.end {
                break;
            }
            let start = span.start as usize;
            let ts_end = start + span.ts_len as usize;
            let body_start = start + span.body_off as usize;
            let eol_start = start + span.eol_off as usize;
            let end = span.end as usize;
            let dir = (span.dir as usize).min(2);
            // 行首本身必须落在字符边界上，否则任何样式区间都可能把字符切开
            let head_ok = start <= len && self.text.is_char_boundary(start);

            if head_ok && ts_end > start {
                push_clipped(&mut out, start, ts_end, query.clone(), Self::ts_style(cfg));
            }
            // 方向标签两侧各留两字节空白，只给标签本体上色
            if head_ok {
                push_clipped(
                    &mut out,
                    ts_end + 2,
                    ts_end + 5,
                    query.clone(),
                    Self::dir_style(cfg, dir),
                );
            }

            // 正文：搜索命中要在正文内部切开，样式区间必须互不重叠。
            // 行结构与文档必须一致；万一不一致（偏移越界 / 落在字符中间），
            // 宁可只给整行上色也不能 panic —— paint 里 panic 会直接 abort。
            let slice_ok = body_start < eol_start
                && start < len
                && eol_start <= len
                && self.text.is_char_boundary(body_start)
                && self.text.is_char_boundary(eol_start);
            if body_start < eol_start && !slice_ok {
                dlog!(
                    "!! 行结构与文档不一致 行首={start} 正文={body_start} 结尾符={eol_start} 行尾={end} 文本={len}"
                );
            }
            if slice_ok {
                let body: String = self.text.slice(body_start..eol_start).to_string();
                let body_style = Self::body_style(cfg, dir);
                let hit_style = Self::hit_style(cfg);
                let mut cursor = body_start;
                for hit in cfg.search.ranges(&body) {
                    let hit_start = body_start + hit.start;
                    let hit_end = body_start + hit.end;
                    if hit_start > cursor {
                        push_clipped(
                            &mut out,
                            cursor,
                            hit_start,
                            query.clone(),
                            body_style.clone(),
                        );
                    }
                    push_clipped(
                        &mut out,
                        hit_start,
                        hit_end,
                        query.clone(),
                        hit_style.clone(),
                    );
                    cursor = hit_end;
                }
                if cursor < eol_start {
                    push_clipped(&mut out, cursor, eol_start, query.clone(), body_style);
                }
            }

            if eol_start < end && eol_start <= len && self.text.is_char_boundary(eol_start) {
                push_clipped(
                    &mut out,
                    eol_start,
                    end,
                    query.clone(),
                    Self::eol_style(cfg),
                );
            }
            ix += 1;
        }
        out
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

// ── 待应用的差量 ────────────────────────────────────────────────────────

/// 合并窗口只记录「缓冲发生了什么」，真正的文本编辑留给 `render`。
///
/// **必须就地合并，不能逐条排队**：面板所在 tab 没被渲染时（切到另一个会话），
/// `flush_inbox` 仍按 16 ms 攒差量。逐条排队会让一个隐藏几分钟的面板攒出上万条
/// `Append`，切回来那一帧把它们全部重放——同一条尾巴被反复追加、文本暴涨，
/// 表现就是切 tab 时先卡死后崩溃。
#[derive(Default)]
struct Pending {
    /// 整篇重建（会作废其余差量）
    rebuild: bool,
    /// 从投影头部丢弃的行数
    head_drop: usize,
    /// 需要整行覆盖的行下标
    replace: Vec<usize>,
    /// 需要追加的起始缓冲下标
    append_from: Option<usize>,
    /// 软换行开关
    wrap: Option<bool>,
}

/// 待覆盖的行下标上限：超过说明面板已经很久没渲染过，整篇重建更划算。
///
/// 逐条覆盖时每条都要把后续行的偏移整体平移，隐藏时间越长、缓冲越大，代价越高。
const MAX_PENDING_REPLACE: usize = 256;

impl Pending {
    fn is_empty(&self) -> bool {
        !self.rebuild
            && self.head_drop == 0
            && self.replace.is_empty()
            && self.append_from.is_none()
            && self.wrap.is_none()
    }

    fn rebuild_all(&mut self) {
        *self = Self {
            rebuild: true,
            ..Self::default()
        };
    }

    /// 头部丢弃 `n` 行：已排队的下标跟着减 `n`，落在被删区间里的作废。
    fn drop_head(&mut self, n: usize) {
        if self.rebuild || n == 0 {
            return;
        }
        self.head_drop += n;
        self.replace.retain(|&ix| ix >= n);
        for ix in &mut self.replace {
            *ix -= n;
        }
        if let Some(from) = &mut self.append_from {
            *from = from.saturating_sub(n);
        }
    }

    fn replace_line(&mut self, ix: usize) {
        if self.rebuild {
            return;
        }
        if !self.replace.contains(&ix) {
            self.replace.push(ix);
        }
        if self.replace.len() > MAX_PENDING_REPLACE {
            self.rebuild_all();
        }
    }

    fn append(&mut self, from: usize) {
        if self.rebuild {
            return;
        }
        self.append_from = Some(self.append_from.map_or(from, |queued| queued.min(from)));
    }

    fn set_wrap(&mut self, wrap: bool) {
        self.wrap = Some(wrap);
    }
}

// ── 面板 ────────────────────────────────────────────────────────────────

/// 日志面板（Editor 版）。
pub struct LogEditor {
    /// 首次渲染时创建：`EditorState::new` 需要 `&mut Window`
    editor: Option<Entity<EditorState>>,
    buffer: LogBuffer,
    inbox: Arc<LogInbox>,
    _pump: Task<()>,
    /// 行结构 + 配色，与高亮器共享
    shared: Rc<RefCell<HighlightShared>>,
    /// 待应用差量
    pending: Pending,
    settings: Settings,
    recv: RecvOptions,
    palette: LogPalette,
    invis: bool,
    paused: bool,
    pending_count: u64,
    tz_offset_min: i32,
    total_bytes: u64,
    /// 编辑器视口边界（Ctrl+滚轮判定用）。由 `on_prepaint` 每帧回写：
    /// 不能用 `track_scroll` 的 `ScrollHandle` 取边界——那会把面板登记成滚动容器，
    /// 滚轮和滚动条拖动都会被它吃掉，编辑器自己收不到。
    view_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    // ── 搜索 ────────────────────────────────────────────────────────────
    search_input: Option<Entity<InputState>>,
    query_raw: String,
    search_opts: SearchOptions,
    search: Rc<SearchQuery>,
    // ── 工具栏动作 ──────────────────────────────────────────────────────
    model: Option<Entity<AppModel>>,
    _model_sub: Option<Subscription>,
    sid: Option<String>,
    /// 渲染帧计数（调试日志按秒抽样用）
    frames: u64,
    /// 是否跟随底部
    follow: bool,
    /// 上一帧我们写进去的滚动位置（用来识别「用户自己滚了」）
    wrote_scroll: Option<f64>,
    /// 左键是否按在日志区（拖选期间暂停应用差量，否则每帧挪光标会打断拖选）
    mouse_down: bool,
    /// 诊断日志上次输出的时间
    last_dump: Option<Instant>,
}

impl LogEditor {
    pub fn with_settings(settings: Settings, cx: &mut Context<Self>) -> Self {
        let (inbox, rx) = LogInbox::new();
        let search = Rc::new(SearchQuery::default());
        let shared = Rc::new(RefCell::new(HighlightShared {
            spans: Vec::new(),
            cfg: HighlightCfg::from_settings(&settings, search.clone()),
        }));
        let buffer = LogBuffer::new(settings.log_max_lines);
        let pump = Self::start_pump(rx, cx);
        Self {
            editor: None,
            buffer,
            inbox,
            _pump: pump,
            shared,
            pending: Pending::default(),
            palette: LogPalette::for_theme(settings.theme),
            invis: settings.invis,
            recv: RecvOptions::default(),
            settings,
            paused: false,
            pending_count: 0,
            tz_offset_min: 0,
            total_bytes: 0,
            view_bounds: Rc::new(RefCell::new(None)),
            search_input: None,
            query_raw: String::new(),
            search_opts: SearchOptions::default(),
            search,
            model: None,
            _model_sub: None,
            sid: None,
            frames: 0,
            follow: true,
            wrote_scroll: None,
            mouse_down: false,
            last_dump: None,
        }
    }

    fn start_pump(rx: Receiver<()>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                cx.background_executor().timer(FLUSH_WINDOW).await;
                let alive = this.update(cx, |panel, cx| panel.flush_inbox(cx)).is_ok();
                if !alive {
                    break;
                }
            }
        })
    }

    // ── 数据入口 ────────────────────────────────────────────────────────

    /// 投递一批日志行。**任意线程可调用**。
    pub fn push_batch(&self, batch: RxBatch) {
        self.inbox.push(&batch.session, batch.lines, batch.bytes);
    }

    pub fn inbox(&self) -> Arc<LogInbox> {
        self.inbox.clone()
    }

    pub fn set_session(&mut self, session: Option<String>) {
        self.inbox.set_session(session.clone());
        self.sid = session;
    }

    pub fn attach(&mut self, model: Entity<AppModel>, cx: &mut Context<Self>) {
        self._model_sub = Some(cx.observe(&model, |_this, _model, cx| cx.notify()));
        self.model = Some(model);
    }

    fn fmt_opts(&self) -> FmtOpts {
        FmtOpts {
            ts: self.recv.ts,
            invis: self.invis,
            hex: self.recv.hex,
        }
    }

    /// 合并窗口到期：只更新缓冲并把差量排进队列。
    fn flush_inbox(&mut self, cx: &mut Context<Self>) {
        let (lines, bytes) = self.inbox.take();
        self.total_bytes += bytes as u64;
        if lines.is_empty() {
            return;
        }
        let start = self.buffer.len();
        let batch = lines.len();
        let outcome = self.buffer.extend(lines);
        let evicted = outcome.evicted;
        // 顺序很重要：先裁头（投影与缓冲重新对齐），再按「裁头后的下标」覆盖与追加
        self.pending.drop_head(evicted);
        for ix in outcome.changed {
            let ix = ix as usize;
            if ix >= evicted {
                self.pending.replace_line(ix - evicted);
            }
        }
        let from = start.saturating_sub(evicted);
        if from < self.buffer.len() {
            self.pending.append(from);
        }
        dlog!(
            "flush[{}] 本批={} 字节={} 缓冲={} 裁头={} 覆盖={} 追加起点={:?} 待重建={}",
            self.sid.as_deref().unwrap_or("?"),
            batch,
            bytes,
            self.buffer.len(),
            self.pending.head_drop,
            self.pending.replace.len(),
            self.pending.append_from,
            self.pending.rebuild
        );
        cx.notify();
    }

    // ── 文本编辑 ────────────────────────────────────────────────────────

    /// 创建编辑器（首次渲染）。正文由重建差量在同一个渲染里补齐。
    fn ensure_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        let shared = self.shared.clone();
        let factory: InputHighlighterFactory = Rc::new(move |language: &str| {
            let language = language.to_ascii_lowercase();
            if language == "log" || language == "plaintext" {
                Some(Box::new(LogHighlighter {
                    text: Rope::new(),
                    shared: shared.clone(),
                }) as Box<dyn InputHighlighter>)
            } else {
                None
            }
        });
        let wrap = self.recv.wrap;
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                // 行号默认关：日志的时间戳已经在正文里，再加一列会挤占宽度
                .line_number(false)
                .language("log")
                // 末尾不留额外空白：滚动上限 = 内容高 - 视口高，贴底判定才对得上
                .scroll_beyond_last_line(Some(0))
                .default_value("");
            state.set_soft_wrap(wrap, window, cx);
            state.set_highlighter_factory(factory, cx);
            state
        });
        self.editor = Some(editor);
        dlog!(
            "创建编辑器[{}] 缓冲={} 换行={}",
            self.sid.as_deref().unwrap_or("?"),
            self.buffer.len(),
            self.recv.wrap
        );
        self.push_rebuild();
    }

    fn push_rebuild(&mut self) {
        self.pending.rebuild_all();
    }

    /// 在当前文本上做一次编辑。
    ///
    /// 贴底时把光标留在末尾：编辑器每次绘制都会把光标位置滚进视野，光标若留在别处
    /// 就会把视图拽回去，跟随因此失效。不贴底时恢复光标与滚动，用户看的位置不被挤走。
    fn edit(
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
        follow: bool,
        f: impl FnOnce(&mut EditorState, &mut Window, &mut Context<EditorState>),
    ) {
        editor.update(cx, |state, ecx| {
            let selection = state.selected_range();
            let reversed = state.is_selection_reversed();
            let scroll = state.scroll_y_f64();
            f(state, window, ecx);
            let len = state.text().len();
            if follow {
                state.set_selected_range(len..len, ecx);
            } else {
                let start = selection.start.min(len);
                let end = selection.end.min(len);
                state.set_selected_range_with_direction(start..end, reversed, ecx);
                state.set_scroll_y_f64(scroll, ecx);
            }
        });
    }

    /// 把排队的差量应用到文档上（渲染阶段，有 `&mut Window`）。
    fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if self.pending.is_empty() {
            return;
        }
        // 拖选/选区期间暂停应用：每一项编辑都要挪光标，会把拖选打断。
        // 与交接文档的决策一致——数据继续攒在缓冲里，交互结束后一次补上。
        if self.mouse_down || !editor.read(cx).selected_range().is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        let follow = self.follow;
        let projected = self.shared.borrow().spans.len();
        dlog!(
            "apply[{}] 重建={} 裁头={} 覆盖={} 追加起点={:?} 投影={} 缓冲={} 文本={} 贴底={}",
            self.sid.as_deref().unwrap_or("?"),
            pending.rebuild,
            pending.head_drop,
            pending.replace.len(),
            pending.append_from,
            projected,
            self.buffer.len(),
            editor.read(cx).text().len(),
            follow
        );

        // 投影比缓冲还长（隐藏期间裁头跨过了尚未投影的行）：直接重建，别硬算
        if pending.rebuild || projected > self.buffer.len() {
            self.rebuild(&editor, follow, window, cx);
        } else {
            if pending.head_drop > 0 {
                self.drop_head(&editor, pending.head_drop, follow, window, cx);
            }
            for ix in pending.replace {
                self.replace_line(&editor, ix, follow, window, cx);
            }
            if let Some(from) = pending.append_from {
                // 只追加还没投影的部分，避免任何情况下的重复追加
                self.append_lines(&editor, from.max(projected), follow, window, cx);
            }
        }
        if let Some(wrap) = pending.wrap {
            editor.update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
        }
        // 贴底时不需要手工滚到底：最后一次 insert 已经把光标带到末尾并自动滚过去了
        let text_len = editor.read(cx).text().len();
        let spans_end = self
            .shared
            .borrow()
            .spans
            .last()
            .map(|span| span.end as usize)
            .unwrap_or(0);
        if text_len != spans_end {
            // 行结构与文档对不上：这一帧的高亮已经跳过非法区间，下一帧整篇重建自愈
            dlog!(
                "!! 投影与文本不一致[{}] 文本={} 投影结束={} 缓冲={} 行",
                self.sid.as_deref().unwrap_or("?"),
                text_len,
                spans_end,
                self.buffer.len()
            );
            self.push_rebuild();
            cx.notify();
        }
        if text_len > 8 * 1024 * 1024 {
            dlog!(
                "!! 文本异常膨胀[{}] {} 字节 / 缓冲 {} 行 / 投影 {} 行",
                self.sid.as_deref().unwrap_or("?"),
                text_len,
                self.buffer.len(),
                self.shared.borrow().spans.len()
            );
        }
    }

    /// 丢掉投影头部 `n` 行（行数上限裁头）。
    fn drop_head(
        &mut self,
        editor: &Entity<EditorState>,
        n: usize,
        follow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (bytes, dropped) = {
            let mut spans = self.shared.borrow_mut();
            let dropped = n.min(spans.spans.len());
            if dropped == 0 {
                return;
            }
            let bytes = spans.spans[dropped - 1].end;
            spans.spans.drain(..dropped);
            shift_spans(&mut spans.spans, 0, -(bytes as i64));
            (bytes as usize, dropped)
        };
        dlog!(
            "裁头[{}] 行={} 字节={}",
            self.sid.as_deref().unwrap_or("?"),
            dropped,
            bytes
        );
        // 头部被删掉、上方内容整体上移：非贴底时滚动位置要同步右移，
        // 否则视口会跳到新内容上。
        let line_h = editor
            .read(cx)
            .line_height()
            .map(|h| h.as_f32() as f64)
            .unwrap_or(0.0);
        editor.update(cx, |state, ecx| {
            let selection = state.selected_range();
            let reversed = state.is_selection_reversed();
            let scroll = state.scroll_y_f64();
            state.set_selected_range(0..bytes, ecx);
            state.replace("", window, ecx);
            let len = state.text().len();
            if follow {
                state.set_selected_range(len..len, ecx);
            } else {
                let start = selection.start.saturating_sub(bytes).min(len);
                let end = selection.end.saturating_sub(bytes).min(len);
                state.set_selected_range_with_direction(start..end, reversed, ecx);
                state.set_scroll_y_f64(scroll + line_h * dropped as f64, ecx);
            }
        });
    }

    /// 整行覆盖第 `ix` 行（续写行按 id 重发整行）。
    fn replace_line(
        &mut self,
        editor: &Entity<EditorState>,
        ix: usize,
        follow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(line) = self.buffer.get(ix).cloned() else {
            return;
        };
        let (start, old_len, old_end, span_ix) = {
            let spans = self.shared.borrow();
            let Some(span) = spans.spans.get(ix).copied() else {
                return;
            };
            (span.start, span.end - span.start, span.end, ix)
        };
        let (text, span) = format_line(&line, self.fmt_opts(), self.tz_offset_min, start);
        let delta = text.len() as i64 - old_len as i64;
        {
            let mut spans = self.shared.borrow_mut();
            spans.spans[span_ix] = span;
            shift_spans(&mut spans.spans, span_ix + 1, delta);
        }
        let (start, old_end) = (start as usize, old_end as usize);
        editor.update(cx, |state, ecx| {
            let selection = state.selected_range();
            let reversed = state.is_selection_reversed();
            let scroll = state.scroll_y_f64();
            state.set_selected_range(start..old_end, ecx);
            state.replace(text, window, ecx);
            let len = state.text().len();
            if follow {
                state.set_selected_range(len..len, ecx);
            } else {
                // 被覆盖行之后的偏移整体平移，光标/选区跟着走（不会滚动视口）
                let remap = |v: usize| {
                    if v >= old_end {
                        (v as i64 + delta).max(0) as usize
                    } else {
                        v
                    }
                };
                let s = remap(selection.start).min(len);
                let e = remap(selection.end).min(len);
                state.set_selected_range_with_direction(s..e, reversed, ecx);
                state.set_scroll_y_f64(scroll, ecx);
            }
        });
    }

    /// 把缓冲里 `from..` 的行追加到文档末尾（积压很多时按批写入）。
    fn append_lines(
        &mut self,
        editor: &Entity<EditorState>,
        from: usize,
        follow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total = self.buffer.len();
        if from >= total {
            return;
        }
        let opts = self.fmt_opts();
        let tz = self.tz_offset_min;
        let mut ix0 = from;
        while ix0 < total {
            let ix1 = (ix0 + REBUILD_CHUNK_LINES).min(total);
            let mut start = {
                let spans = self.shared.borrow();
                spans.spans.last().map(|span| span.end).unwrap_or(0)
            };
            let mut text = String::with_capacity(96 * (ix1 - ix0));
            let mut new_spans = Vec::with_capacity(ix1 - ix0);
            for ix in ix0..ix1 {
                let Some(line) = self.buffer.get(ix) else {
                    continue;
                };
                let (chunk, span) = format_line(line, opts, tz, start);
                start = span.end;
                text.push_str(&chunk);
                new_spans.push(span);
            }
            {
                let mut spans = self.shared.borrow_mut();
                spans.spans.extend(new_spans);
            }
            Self::edit(editor, window, cx, follow, |state, window, cx| {
                let len = state.text().len();
                state.set_selected_range(len..len, cx);
                state.insert(text, window, cx);
            });
            ix0 = ix1;
        }
        dlog!(
            "追加[{}] {from}..{total} 文本={}",
            self.sid.as_deref().unwrap_or("?"),
            editor.read(cx).text().len()
        );
    }

    /// 整篇重建：`set_value("")` 后分批 `insert`，避免一次性大文档的峰值。
    fn rebuild(
        &mut self,
        editor: &Entity<EditorState>,
        follow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved_scroll = editor.read(cx).scroll_y_f64();
        {
            let mut spans = self.shared.borrow_mut();
            spans.spans.clear();
        }
        Self::edit(editor, window, cx, false, |state, window, cx| {
            state.set_value("", window, cx);
        });

        let opts = self.fmt_opts();
        let tz = self.tz_offset_min;
        let total = self.buffer.len();
        dlog!(
            "重建开始[{}] 行={} 批={}",
            self.sid.as_deref().unwrap_or("?"),
            total,
            total.div_ceil(REBUILD_CHUNK_LINES)
        );
        let mut from = 0;
        while from < total {
            let to = (from + REBUILD_CHUNK_LINES).min(total);
            let mut start = {
                let spans = self.shared.borrow();
                spans.spans.last().map(|span| span.end).unwrap_or(0)
            };
            let mut text = String::with_capacity(96 * (to - from));
            let mut new_spans = Vec::with_capacity(to - from);
            for ix in from..to {
                let Some(line) = self.buffer.get(ix) else {
                    continue;
                };
                let (chunk, span) = format_line(line, opts, tz, start);
                start = span.end;
                text.push_str(&chunk);
                new_spans.push(span);
            }
            {
                let mut spans = self.shared.borrow_mut();
                spans.spans.extend(new_spans);
            }
            Self::edit(editor, window, cx, follow, |state, window, cx| {
                let len = state.text().len();
                state.set_selected_range(len..len, cx);
                state.insert(text, window, cx);
            });
            from = to;
        }
        if !follow {
            editor.update(cx, |state, ecx| state.set_scroll_y_f64(saved_scroll, ecx));
        }
        // 重建后滚动回到起点，跟随状态保持不变
        dlog!(
            "重建完成[{}] 文本={} 投影={}",
            self.sid.as_deref().unwrap_or("?"),
            editor.read(cx).text().len(),
            self.shared.borrow().spans.len()
        );
    }

    // ── 滚动 ────────────────────────────────────────────────────────────

    fn viewport_height(state: &EditorState) -> f64 {
        let rows = state
            .visible_row_range()
            .map(|rows| rows.len())
            .unwrap_or(0);
        let line_h = state
            .line_height()
            .map(|h| h.as_f32() as f64)
            .unwrap_or(20.0);
        rows as f64 * line_h
    }

    fn max_scroll(state: &EditorState) -> f64 {
        (state.content_height_f64() - Self::viewport_height(state)).max(0.0)
    }

    /// 每帧重算「是否跟随底部」，跟随中就把光标与滚动都钉到底部。
    ///
    /// - **关**：只由「鼠标向上滚」这一件事触发（见 `render` 里的滚轮监听），
    ///   不靠比较滚动偏移——内容高来自上一帧布局，一批追加就会让几何比较误判，
    ///   跟随一旦误关就再也回不来（用户看到的就是"日志不再刷新"）。
    /// - **开**：滚动位置真的到底了（用户自己滚回来）就恢复。
    fn settle_follow(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let (observed, target, selecting, text_len, scroll_x) = {
            let state = editor.read(cx);
            if Self::viewport_height(state) <= 0.0 {
                return;
            }
            (
                state.scroll_y_f64(),
                -Self::max_scroll(state),
                !state.selected_range().is_empty(),
                state.text().len(),
                state.scroll_offset().x.as_f32(),
            )
        };
        // 横向偏移非零 = 用户正在横着看长行：一旦继续跟随，光标会被钉到末尾，
        // 编辑器「把光标滚进视野」会顺手把横向偏移拉回去，横向就再也拖不动。
        if scroll_x.abs() > 1.0 && self.follow {
            self.follow = false;
            dlog!(
                "跟随[{}] 关（横向浏览 x={:.1}）",
                self.sid.as_deref().unwrap_or("?"),
                scroll_x
            );
        }
        // 用户自己往上滚（滚轮或拖滚动条）：偏移会高于我们上次写进去的值。
        // 阈值要小：一档滚轮只有几十像素，用 60px 会把第一下吞掉。
        if text_len > 0 {
            if let Some(wrote) = self.wrote_scroll {
                if observed > wrote + USER_SCROLL_EPSILON && self.follow {
                    self.follow = false;
                    dlog!(
                        "跟随[{}] 关（用户上滚 滚动={:.1} 上次写={:.1}）",
                        self.sid.as_deref().unwrap_or("?"),
                        observed,
                        wrote
                    );
                }
            }
        }
        // 真的到底了就恢复跟随（用户自己滚回来）；横向浏览中不恢复
        if scroll_x.abs() <= 1.0 && (observed - target).abs() <= STICK_THRESHOLD_PX {
            if !self.follow {
                dlog!(
                    "跟随[{}] 开（滚动到底）",
                    self.sid.as_deref().unwrap_or("?")
                );
            }
            self.follow = true;
        }
        if !self.follow || selecting || self.mouse_down {
            return;
        }
        editor.update(cx, |state, ecx| {
            let len = state.text().len();
            // 光标钉到末尾：编辑器每次绘制都会把光标滚进视野，
            // 光标留在别处会和我们写的滚动位置互相拉扯。
            state.set_selected_range(len..len, ecx);
            state.set_scroll_y_f64(target, ecx);
        });
        self.wrote_scroll = if text_len > 0 { Some(target) } else { None };
        if (observed - target).abs() > 0.5 {
            // 内容高下一帧才更新，再排一帧把位置补准
            cx.notify();
        }
    }

    /// 每秒打一条现场：文档行数、最长行字节数、投影行数与前几行 span。
    fn dump_diagnostics(&mut self, cx: &mut Context<Self>) {
        if !crate::debug_log::enabled() {
            return;
        }
        let now = std::time::Instant::now();
        if self
            .last_dump
            .is_some_and(|at| now.duration_since(at).as_secs_f32() < 1.0)
        {
            return;
        }
        self.last_dump = Some(now);
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let spans = self.shared.borrow();
        let state = editor.read(cx);
        let rows = state.text().lines_len();
        let mut max = 0usize;
        let mut sample = String::new();
        for row in 0..rows.min(2000) {
            let line = state.text().slice_line(row);
            max = max.max(line.len());
            if row < 3 {
                sample.push_str(&format!(
                    "r{row}:{len}B/{span:?} ",
                    len = line.len(),
                    span = spans.spans.get(row)
                ));
            }
        }
        dlog!(
            "诊断[{}] 文档行={} 最长行={}B 投影={} 跟随={} {}",
            self.sid.as_deref().unwrap_or("?"),
            rows,
            max,
            spans.spans.len(),
            self.follow,
            sample
        );
    }

    // ── 状态入口 ────────────────────────────────────────────────────────

    pub fn set_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let invis_changed = self.invis != settings.invis;
        self.settings = settings.clone();
        self.invis = settings.invis;
        self.palette = LogPalette::for_theme(settings.theme);
        self.shared.borrow_mut().cfg = HighlightCfg::from_settings(settings, self.search.clone());
        let evicted = self.buffer.set_max_lines(settings.log_max_lines);
        if evicted > 0 {
            self.pending.drop_head(evicted);
        }
        if invis_changed {
            self.push_rebuild();
        }
        cx.notify();
    }

    pub fn set_recv_options(&mut self, recv: &RecvOptions, cx: &mut Context<Self>) {
        if self.recv == *recv {
            return;
        }
        let rebuild = self.recv.ts != recv.ts || self.recv.hex != recv.hex;
        let wrap_changed = self.recv.wrap != recv.wrap;
        dlog!(
            "接收选项[{}] 时间戳 {}->{} HEX {}->{} 换行 {}->{} 暂停={}",
            self.sid.as_deref().unwrap_or("?"),
            self.recv.ts,
            recv.ts,
            self.recv.hex,
            recv.hex,
            self.recv.wrap,
            recv.wrap,
            recv.paused
        );
        self.recv = recv.clone();
        self.paused = recv.paused;
        // 重建会清空队列，软换行要排在它之后，否则会被一起丢掉
        if rebuild {
            self.push_rebuild();
        }
        if wrap_changed {
            self.pending.set_wrap(recv.wrap);
        }
        cx.notify();
    }

    pub fn set_paused(&mut self, paused: bool, pending_count: u64, cx: &mut Context<Self>) {
        self.paused = paused;
        self.pending_count = pending_count;
        cx.notify();
    }

    pub fn set_tz_offset_minutes(&mut self, minutes: i32) {
        self.tz_offset_min = minutes;
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        // 收件箱里可能还有本帧尚未合并的行；一起丢弃，避免清屏后旧行复活
        dlog!("清空日志[{}]", self.sid.as_deref().unwrap_or("?"));
        self.inbox.clear();
        self.total_bytes = 0;
        self.buffer.clear();
        self.push_rebuild();
        cx.notify();
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    // ── 搜索 ────────────────────────────────────────────────────────────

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

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_search_input(window, cx);
        if let Some(input) = &self.search_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    pub fn search_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.search_input.as_ref().is_some_and(|input| {
            window
                .focused(cx)
                .is_some_and(|focused| focused == input.read(cx).focus_handle(cx))
        })
    }

    pub fn handle_ctrl_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bounds) = *self.view_bounds.borrow() else {
            return false;
        };
        let Some(increase) = ctrl_wheel_direction(
            event.modifiers.control,
            event.position,
            bounds,
            &event.delta,
        ) else {
            return false;
        };
        self.adjust_font_size(increase, cx);
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn adjust_font_size(&mut self, increase: bool, cx: &mut Context<Self>) {
        let next = adjust_log_font_size(self.settings.log_font_size, increase);
        if (next - self.settings.log_font_size).abs() < f32::EPSILON {
            return;
        }
        self.settings.log_font_size = next;
        // 面板事件回调里直接更新模型可能重入本实体；延到本轮更新之后
        if let Some(model) = self.model.clone() {
            cx.defer(move |cx| {
                model.update(cx, |model, cx| {
                    model.update_settings(cx, |s| s.log_font_size = next);
                });
            });
        }
        cx.notify();
    }

    fn apply_search(&mut self, cx: &mut Context<Self>) {
        self.search = Rc::new(SearchQuery::new(&self.query_raw, self.search_opts));
        self.shared.borrow_mut().cfg.search = self.search.clone();
        cx.notify();
    }

    fn toggle_search_flag(&mut self, flag: SearchFlag, cx: &mut Context<Self>) {
        self.search_opts = self.search_opts.toggled(flag);
        self.apply_search(cx);
    }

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
                    "log-editor-search-case",
                    self.search_opts.case_sensitive,
                    div().child("Aa").into_any_element(),
                    "区分大小写",
                    cx,
                    on_case,
                ))
                .child(self.search_toggle(
                    "log-editor-search-word",
                    self.search_opts.whole_word,
                    whole_word_glyph(word_color),
                    "全字匹配",
                    cx,
                    on_word,
                ))
                .child(self.search_toggle(
                    "log-editor-search-regex",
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
            .child(self.action_button(
                "log-editor-toggle-wrap",
                self.recv.wrap,
                icons::wrap(16.),
                "自动换行",
                cx,
                on_wrap,
            ))
            .child(self.action_button(
                "log-editor-toggle-invis",
                self.invis,
                icons::invis(16.),
                "显示不可见字符",
                cx,
                on_invis,
            ))
            .child(self.action_button(
                "log-editor-toggle-ts",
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
        } else if !self.query_raw.is_empty() {
            row = row.child(
                div()
                    .text_size(px(11.5))
                    .text_color(colors.dim_2)
                    .child(format!("{} 行", self.buffer.len())),
            );
        }

        column = column.child(row);
        if let Some(actions) = self.render_actions(cx) {
            column = column.child(actions);
        }
        column
    }

    fn render_actions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let model = self.model.clone()?;
        let sid = self.sid.clone()?;
        let paused = self.paused;
        let recording = model
            .read(cx)
            .session(&sid)
            .map(|session| session.rec_path.is_some())
            .unwrap_or(false);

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
                    "log-editor-action-pause",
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
                    "log-editor-action-open",
                    false,
                    icons::open(16.),
                    "打开记录文件",
                    cx,
                    on_open,
                ))
                .child(self.action_button(
                    "log-editor-action-export",
                    false,
                    icons::export(16.),
                    "导出日志",
                    cx,
                    on_export,
                ))
                .child(self.action_button(
                    "log-editor-action-record",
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
                    "log-editor-action-clear",
                    false,
                    icons::clear(16.),
                    "清空日志",
                    cx,
                    on_clear,
                )),
        )
    }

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

impl Render for LogEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frames = self.frames.wrapping_add(1);
        self.ensure_editor(window, cx);
        self.ensure_search_input(window, cx);
        // 先按当前滚动位置定「是否跟随」，再应用差量（应用后由下一帧补底）
        self.settle_follow(cx);
        self.apply_pending(window, cx);
        self.dump_diagnostics(cx);
        if self.frames % 60 == 0 {
            let text = self
                .editor
                .as_ref()
                .map(|editor| editor.read(cx).text().len())
                .unwrap_or(0);
            dlog!(
                "render[{}] 帧={} 文本={} 缓冲={} 投影={} 待处理={}",
                self.sid.as_deref().unwrap_or("?"),
                self.frames,
                text,
                self.buffer.len(),
                self.shared.borrow().spans.len(),
                !self.pending.is_empty()
            );
        }

        let toolbar = self.render_toolbar(cx);
        let hint = self.pause_hint();
        let theme = cx.design();

        let mut panel = div().flex().flex_col().size_full().gap(px(6.));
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

        let bounds_cell = self.view_bounds.clone();
        let body = div()
            .id("log-editor-viewport")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            // 只量边界，不登记滚动容器：滚轮与滚动条都留给编辑器自己
            .on_prepaint(move |bounds, _window, _cx| {
                *bounds_cell.borrow_mut() = Some(bounds);
            })
            // 左键按下/抬起：拖选期间暂停应用差量（否则每帧挪光标会打断拖选）
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                    this.mouse_down = true;
                    dlog!(
                        "鼠标按下[{}] 选区={}",
                        this.sid.as_deref().unwrap_or("?"),
                        this.editor
                            .as_ref()
                            .map(|editor| editor.read(cx).selected_range().len())
                            .unwrap_or(0)
                    );
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, cx| {
                    this.mouse_down = false;
                    dlog!(
                        "鼠标抬起[{}] 选区={}",
                        this.sid.as_deref().unwrap_or("?"),
                        this.editor
                            .as_ref()
                            .map(|editor| editor.read(cx).selected_range().len())
                            .unwrap_or(0)
                    );
                    cx.notify();
                }),
            )
            .child(match self.editor.as_ref() {
                Some(editor) => div()
                    .flex_1()
                    .min_h(px(0.))
                    .child(Editor::new(editor).readonly(true).h_full())
                    .into_any_element(),
                None => div().into_any_element(),
            });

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
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        format_line, shift_spans, FmtOpts, HighlightCfg, HighlightShared, HighlightStyleResolver,
        InputHighlighter, LineSpan, LogHighlighter, Pending, Rope, MAX_PENDING_REPLACE,
    };
    use serialtools_core::types::{LineDir, LogLine};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct NoStyles;

    impl HighlightStyleResolver for NoStyles {
        fn style(&self, _: &str) -> Option<gpui_kit::HighlightStyle> {
            None
        }
    }

    fn line(id: u64, dir: LineDir, text: &str) -> LogLine {
        LogLine {
            id,
            dir,
            ts: 0,
            text: text.to_string(),
            hex_text: "01 02".to_string(),
            eol: None,
        }
    }

    #[test]
    fn format_line_splits_fixed_columns() {
        let opts = FmtOpts {
            ts: true,
            invis: false,
            hex: false,
        };
        let (text, span) = format_line(&line(1, LineDir::Rx, "abc"), opts, 480, 0);
        // 时间戳 12 + 两空格 + 方向 3 列 + 两空格 + 正文 3 + 换行
        assert_eq!(text, "08:00:00.000  RX   abc\n");
        assert_eq!(span.start, 0);
        assert_eq!(span.end, text.len() as u32);
        assert_eq!(span.ts_len, 12);
        assert_eq!(span.body_off, 19);
        assert_eq!(span.eol_off, 22);
        assert_eq!(span.dir, 0);
    }

    #[test]
    fn format_line_without_timestamp_moves_body_left() {
        let opts = FmtOpts {
            ts: false,
            invis: false,
            hex: true,
        };
        let (text, span) = format_line(&line(1, LineDir::Tx, "ignored"), opts, 0, 100);
        assert_eq!(text, "TX   01 02\n");
        assert_eq!(span.start, 100);
        // end 是绝对偏移：行首 + 本行长度
        assert_eq!(span.end as usize, 100 + text.len());
        assert_eq!(span.ts_len, 0);
        assert_eq!(span.body_off, 7);
        assert_eq!(span.eol_off, 10);
        assert_eq!(span.dir, 1);
    }

    #[test]
    fn format_line_expands_invisible_characters_in_body() {
        let opts = FmtOpts {
            ts: false,
            invis: true,
            hex: false,
        };
        let (text, span) = format_line(&line(1, LineDir::Sys, "a\rb"), opts, 0, 0);
        assert_eq!(text, "SYS  aCRb\n");
        // 正文展开后结尾符区间跟着后移
        assert_eq!(span.eol_off, text.len() as u32 - 1);
    }

    /// 连续编号后每行的 `start/end` 必须首尾相接（追加与裁头全靠这个不变量）。
    #[test]
    fn format_line_offsets_chain_across_lines() {
        let opts = FmtOpts {
            ts: true,
            invis: false,
            hex: false,
        };
        let mut start = 0u32;
        let mut total = String::new();
        for _ in 0..3 {
            let (text, span) = format_line(&line(1, LineDir::Rx, "abc"), opts, 0, start);
            assert_eq!(span.start, start);
            assert_eq!(span.end as usize, total.len() + text.len());
            start = span.end;
            total.push_str(&text);
        }
        assert_eq!(start as usize, total.len());
    }
    #[test]
    fn format_line_keeps_offsets_for_very_long_lines() {
        let opts = FmtOpts {
            ts: true,
            invis: false,
            hex: false,
        };
        // 30 KB 正文 → HEX 文本约 90 KB，远超 u16
        let payload = "AB ".repeat(30_000);
        let (text, span) = format_line(&line(1, LineDir::Rx, &payload), opts, 0, 0);
        assert!(span.eol_off > u16::MAX as u32);
        assert_eq!(span.eol_off as usize, 19 + payload.len());
        assert_eq!(span.end as usize, text.len());
        assert!(span.body_off < span.eol_off);
    }

    #[test]
    fn shift_spans_moves_suffix_only() {
        let mut spans = [
            LineSpan {
                start: 0,
                end: 10,
                ..Default::default()
            },
            LineSpan {
                start: 10,
                end: 20,
                ..Default::default()
            },
        ];
        shift_spans(&mut spans, 1, 5);
        assert_eq!(spans[0].start, 0);
        assert_eq!(spans[1].start, 15);
        assert_eq!(spans[1].end, 25);
        shift_spans(&mut spans, 0, -10);
        assert_eq!(spans[0].start, 0);
        assert_eq!(spans[1].start, 5);
    }

    #[test]
    fn pending_append_coalesces_to_the_earliest_index() {
        let mut pending = Pending::default();
        pending.append(10);
        pending.append(40);
        pending.append(25);
        assert_eq!(pending.append_from, Some(10));
    }

    #[test]
    fn pending_drop_head_shifts_and_drops_queued_indices() {
        let mut pending = Pending::default();
        pending.append(100);
        pending.replace_line(150);
        pending.replace_line(3);
        pending.drop_head(10);
        // 追加起点与覆盖下标都跟着左移，落在被删区间里的覆盖项作废
        assert_eq!(pending.append_from, Some(90));
        assert_eq!(pending.replace, vec![140]);
        assert_eq!(pending.head_drop, 10);
    }

    #[test]
    fn pending_replace_list_is_bounded() {
        let mut pending = Pending::default();
        for ix in 0..MAX_PENDING_REPLACE {
            pending.replace_line(ix);
        }
        assert!(!pending.rebuild);
        pending.replace_line(MAX_PENDING_REPLACE);
        // 覆盖项过多说明积压太久，直接退化成整篇重建
        assert!(pending.rebuild);
        assert!(!pending.is_empty());
    }

    #[test]
    fn pending_rebuild_swallows_later_edits() {
        let mut pending = Pending::default();
        pending.rebuild_all();
        pending.append(5);
        pending.replace_line(2);
        pending.drop_head(3);
        assert_eq!(pending.append_from, None);
        assert!(pending.replace.is_empty());
        assert_eq!(pending.head_drop, 0);
        assert!(pending.rebuild);
    }

    /// 高亮区间必须落回各自那一行：只要偏移错了，绘制就会画到别的行上（阶梯状色块）。
    #[test]
    fn highlighter_ranges_stay_inside_their_own_line() {
        let opts = FmtOpts {
            ts: true,
            invis: false,
            hex: false,
        };
        let payload = "a".repeat(200);
        let mut text = String::new();
        let mut spans = Vec::new();
        let mut start = 0u32;
        for _ in 0..4 {
            let (chunk, span) = format_line(&line(1, LineDir::Rx, &payload), opts, 0, start);
            start = span.end;
            text.push_str(&chunk);
            spans.push(span);
        }
        let expected = spans.clone();
        let shared = Rc::new(RefCell::new(HighlightShared {
            spans,
            cfg: HighlightCfg::default(),
        }));
        let highlighter = LogHighlighter {
            text: Rope::from_str(&text),
            shared,
        };
        let out = highlighter.styles(&(0..text.len()), &NoStyles);

        assert_eq!(
            out.len(),
            expected.len() * 4,
            "每行应有 时间戳/方向/正文/结尾符 四段"
        );
        for (line_ix, span) in expected.iter().enumerate() {
            let base = line_ix * 4;
            let line = &out[base..base + 4];
            let (start, end) = (span.start as usize, span.end as usize);
            for (range, _) in line {
                assert!(
                    start <= range.start && range.end <= end,
                    "第 {line_ix} 行的样式 {range:?} 越出 [{start}, {end})"
                );
            }
            // 顺序固定：时间戳 → 方向 → 正文 → 结尾符
            assert!(line[0].0.start <= line[1].0.start);
            assert!(line[1].0.end <= line[2].0.start);
            assert!(line[2].0.end <= line[3].0.start);
        }
    }

    /// 隐藏的 tab 会持续攒差量：必须合并成固定几个字段，而不是越攒越多。
    #[test]
    fn pending_stays_small_for_a_hidden_panel() {
        let mut pending = Pending::default();
        // 模拟 30 秒、每 16 ms 一批、每批裁头 160 行、续写最后一行
        for batch in 0..1800usize {
            pending.drop_head(160);
            pending.append(batch * 160);
            pending.replace_line(4000 + batch);
        }
        assert!(!pending.replace.is_empty() || pending.rebuild);
        // 覆盖列表被阈值挡住，不会无限增长
        assert!(pending.replace.len() <= MAX_PENDING_REPLACE);
    }
}
