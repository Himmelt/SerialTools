//! 接收流水线：断帧 → 解码 → 日志行组装。
//!
//! Tauri2 版把这一段放在前端（`store.tsx` 的 `pushFrame` / `pushLine` / `flush`），
//! 后端只投原始字节。这里整体下沉到 core：读线程每拿到一批字节，就在这里产出
//! [`LogLine`]，`text` 与 `hex_text` 一次算好，渲染层不再重算编码。
//!
//! 行为与前端保持一致的三点：
//! - 两条断帧规则都不可用时，所有接收数据**续写同一行**（`last_raw` 记住行 id 与累计字节，
//!   续写时按同一个 id 重新发出整行，外壳按 id 覆盖）；
//! - 暂停期间照常分帧和组装日志行，但把行留在待显示队列；恢复时一次补发，
//!   不清空已接收的数据（原始字节数照常回报）；
//! - 间隔规则的定时收尾：纯间隔模式下定时器从首字节起算、不被后续数据重置，
//!   混合模式下每批数据重置（否则固定间隔会把半个帧切走并重置同步状态）。

use std::sync::atomic::{AtomicU64, Ordering};

use crate::codec::decode_bytes;
use crate::frame::{
    feed_frame, force_flush, frame_config_signature, rules_usable, FrameSource, FrameWait,
    FramerState,
};
use crate::rawlog::{RawRecord, RecordKind};
use crate::types::{LineDir, LogLine, RecvOptions};

static NEXT_LINE_ID: AtomicU64 = AtomicU64::new(1);

/// 行 id 全局自增（与前端 `lineSeq` 一致，跨会话唯一，便于外壳按 id 合并续写行）。
pub(crate) fn next_line_id() -> u64 {
    NEXT_LINE_ID.fetch_add(1, Ordering::Relaxed)
}

/// 十六进制表示：`AA 55 0D 0A`，空输入返回空串。
pub(crate) fn to_hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(bytes.len() * 3 - 1);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

/// 「两条规则都关闭」时续写用的行状态
struct RawLine {
    id: u64,
    bytes: Vec<u8>,
    ts: u64,
    /// 当前 `bytes` 中已经显示到界面的长度；暂停期间增长时保持不变。
    shown_len: usize,
}

/// 已成形但尚未决定是否立即显示的帧；暂停时保留原始字节，恢复时再解码。
struct StagedLine {
    id: u64,
    ts: u64,
    bytes: Vec<u8>,
    /// 暂停前已经显示的无断帧前缀长度；断帧行恒为 0。
    shown_len: usize,
    /// 是否可在恢复后继续接收同一无断帧行。连接重置会把旧队列标为 false。
    unframed: bool,
}

#[derive(Default)]
pub(crate) struct RxPipeline {
    framer: FramerState,
    /// 上一次的规则签名；变了要先收掉残余字节
    frame_sig: Option<String>,
    /// 空闲断帧截止时间（毫秒）；每批数据重置
    idle_deadline: Option<u64>,
    /// 间隔断帧截止时间（毫秒）；从帧首字节起算，不随新数据重置
    interval_deadline: Option<u64>,
    last_raw: Option<RawLine>,
    /// 暂停显示期间已组装、等待恢复后投递的原始帧。
    pending_lines: Vec<StagedLine>,
    /// 参照 Tauri2：暂停期间累计的待处理接收批次/帧数。
    pending_count: u64,
    /// 暂停期间出现过 TX/SYS：恢复时旧的 RX 行不能再覆盖到本地行之前的位置。
    local_interleaved: bool,
}

impl RxPipeline {
    pub(crate) fn pending(&self) -> u64 {
        self.pending_count
    }

    /// 丢弃暂停期间尚未显示的行（清空日志时使用）。
    pub(crate) fn clear_pending(&mut self) {
        self.pending_lines.clear();
        self.pending_count = 0;
        self.local_interleaved = false;
        // 清屏后下一批字节必须另起一行，不能续写清空前的 last_raw。
        self.last_raw = None;
    }

    /// 恢复显示：按当前解码设置生成日志行并取走全部待投递内容。
    pub(crate) fn take_pending(&mut self, opts: &RecvOptions) -> Vec<LogLine> {
        self.pending_count = 0;
        let interleaved = self.local_interleaved;
        self.local_interleaved = false;
        let pending = std::mem::take(&mut self.pending_lines);
        if pending.is_empty() {
            // 没有待显示数据时，不能打断当前无断帧行的续写状态。
            return Vec::new();
        }

        let mut lines = Vec::new();
        let mut last_raw = None;
        let mut ix = 0;
        while ix < pending.len() {
            let line = &pending[ix];
            if !line.unframed {
                let id = if interleaved { next_line_id() } else { line.id };
                lines.push(make_rx_line(id, line.ts, &line.bytes, opts));
                last_raw = None;
                ix += 1;
                continue;
            }

            let id = if interleaved { next_line_id() } else { line.id };
            let start = if interleaved {
                line.shown_len.min(line.bytes.len())
            } else {
                0
            };
            let mut bytes = line.bytes[start..].to_vec();
            let ts = line.ts;
            let mut last_ts = line.ts;
            ix += 1;

            // 恢复时所有暂停批次已经离开真实的 TX/SYS 时间点；与 Tauri2 的
            // 队列重放一致，相邻的无断帧内容继续组成同一条 RX 行。
            while interleaved && ix < pending.len() && pending[ix].unframed {
                let next = &pending[ix];
                let start = next.shown_len.min(next.bytes.len());
                bytes.extend_from_slice(&next.bytes[start..]);
                last_ts = next.ts;
                ix += 1;
            }
            if bytes.is_empty() {
                last_raw = None;
                continue;
            }
            lines.push(make_rx_line(id, ts, &bytes, opts));
            last_raw = Some(RawLine {
                id,
                bytes,
                ts: last_ts,
                shown_len: 0,
            });
        }

        if let Some(raw) = last_raw.as_mut() {
            // 恢复出的整行已经显示；下一批非暂停数据在它后面继续追加。
            raw.shown_len = raw.bytes.len();
        }
        self.last_raw = last_raw;
        lines
    }

    /// 按暂停状态暂存或投递本批产生的原始帧。
    fn emit_lines(
        &mut self,
        paused: bool,
        lines: impl IntoIterator<Item = StagedLine>,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
    ) {
        for line in lines {
            if !paused {
                out.push(make_rx_line(line.id, line.ts, &line.bytes, opts));
                continue;
            }
            self.pending_count += 1;
            // 同一续写 id 只保留最后一版，避免累积存储不断变长的历史副本。
            if self.pending_lines.last().map(|l| l.id) == Some(line.id) {
                if let Some(last) = self.pending_lines.last_mut() {
                    *last = line;
                }
            } else {
                self.pending_lines.push(line);
            }
        }
    }

    /// 本地 TX/SYS 行已经显示：断开无断帧 RX 的续写关系。
    ///
    /// 与 Tauri2 `pushLine` 更新 `lastLineRef` 的效果一致：后续 RX 从新行开始。
    /// 若暂停队列已有内容，再标记恢复时重新编号，避免旧 id 落到本地行之前。
    pub(crate) fn note_local_line(&mut self, paused: bool) {
        if paused && !self.pending_lines.is_empty() {
            // 只有确实存在待恢复的 RX 行时，才需要在恢复时重排这些行。
            self.local_interleaved = true;
        }
        // 参照 Tauri2 pushLine：lastLineRef 立即指向本地行，后续 RX 必须另起一行。
        self.last_raw = None;
    }

    /// 连接关闭 / 回到监听中时调用：状态回到初始（与前端 `closeFramer` 删除状态一致）。
    pub(crate) fn reset(&mut self) {
        self.framer = FramerState::default();
        self.frame_sig = None;
        self.clear_deadlines();
        self.last_raw = None;
        // 参照 Tauri2 closeFramer + 删除 lastLineRef：旧的无断帧行不能跨连接续写。
        // 已显示前缀从暂存内容中剥离；所有暂存行按原顺序统一换 id，避免与相邻
        // framed 行出现新旧 id 倒序而被外壳判 stale。
        for line in &mut self.pending_lines {
            if line.unframed {
                let start = line.shown_len.min(line.bytes.len());
                if start > 0 {
                    line.bytes.drain(..start);
                }
                line.shown_len = 0;
                line.unframed = false;
            }
            line.id = next_line_id();
        }
        // pending_lines 本身跨断开/重连保留，清屏时才丢弃。
    }

    /// 喂入一批原始字节，返回这批的字节数（供 `RxBatch.bytes` 计数）。
    #[cfg(test)]
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        ts: u64,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
    ) -> usize {
        self.feed_raw(bytes, ts, opts, out, &mut Vec::new())
    }

    pub(crate) fn feed_raw(
        &mut self,
        bytes: &[u8],
        ts: u64,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
        raw: &mut Vec<RawRecord>,
    ) -> usize {
        let (idle_on, interval_on, custom_on) = rules_usable(&opts.frame_rules);
        let framing = idle_on || interval_on || custom_on;
        // 首次喂数据时记下当前规则签名，之后规则变更才能据此补收残余字节
        if self.frame_sig.is_none() {
            self.frame_sig = Some(frame_config_signature(&opts.frame_rules));
        }

        let mut produced = Vec::new();
        if framing {
            let (frames, wait) = feed_frame(&mut self.framer, bytes, ts, &opts.frame_rules);
            for f in frames {
                // 原始日志不随显示暂停/续写覆盖：每个成帧都原样记一条
                raw.push(RawRecord::new(f.ts, RecordKind::Rx, f.bytes.clone()));
                produced.push(StagedLine {
                    id: next_line_id(),
                    ts: f.ts,
                    bytes: f.bytes,
                    shown_len: 0,
                    unframed: false,
                });
            }
            // 断帧产出的行都是完整行，后续原始数据不能续写它
            self.last_raw = None;
            self.arm_timers(wait, ts);
        } else {
            self.clear_deadlines();
            // 无断帧：本次收到的原始字节整块入原始日志（界面续写行会覆盖，但原始数据不能丢）
            if !bytes.is_empty() {
                raw.push(RawRecord::new(ts, RecordKind::Rx, bytes.to_vec()));
            }
            match self.last_raw.take() {
                Some(mut raw) => {
                    raw.bytes.extend_from_slice(bytes);
                    raw.ts = ts;
                    if opts.paused {
                        produced.push(StagedLine {
                            id: raw.id,
                            ts: raw.ts,
                            bytes: raw.bytes.clone(),
                            shown_len: raw.shown_len,
                            unframed: true,
                        });
                    } else {
                        out.push(make_rx_line(raw.id, raw.ts, &raw.bytes, opts));
                        raw.shown_len = raw.bytes.len();
                    }
                    self.last_raw = Some(raw);
                }
                None => {
                    let mut raw = RawLine {
                        id: next_line_id(),
                        bytes: bytes.to_vec(),
                        ts,
                        shown_len: if opts.paused { 0 } else { bytes.len() },
                    };
                    if opts.paused {
                        produced.push(StagedLine {
                            id: raw.id,
                            ts: raw.ts,
                            bytes: raw.bytes.clone(),
                            shown_len: raw.shown_len,
                            unframed: true,
                        });
                    } else {
                        out.push(make_rx_line(raw.id, raw.ts, &raw.bytes, opts));
                        raw.shown_len = raw.bytes.len();
                    }
                    self.last_raw = Some(raw);
                }
            }
        }
        self.emit_lines(opts.paused, produced, opts, out);
        bytes.len()
    }

    /// 读线程两次读之间的空档调用：任一计时到点就把残余字节收成一帧。
    #[cfg(test)]
    pub(crate) fn tick(&mut self, now: u64, opts: &RecvOptions, out: &mut Vec<LogLine>) -> usize {
        self.tick_raw(now, opts, out, &mut Vec::new())
    }

    pub(crate) fn tick_raw(
        &mut self,
        now: u64,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
        raw: &mut Vec<RawRecord>,
    ) -> usize {
        let idle_due = self.idle_deadline.is_some_and(|d| now >= d);
        let interval_due = self.interval_deadline.is_some_and(|d| now >= d);
        if !idle_due && !interval_due {
            return 0;
        }
        let source = if idle_due {
            FrameSource::Idle
        } else {
            FrameSource::Interval
        };
        self.flush_residue_raw(opts, source, out, raw)
    }

    /// 把缓冲里的残余字节收成一帧（定时器 / 关闭 / 规则变更）。
    pub(crate) fn flush_residue_raw(
        &mut self,
        opts: &RecvOptions,
        source: FrameSource,
        out: &mut Vec<LogLine>,
        raw: &mut Vec<RawRecord>,
    ) -> usize {
        self.clear_deadlines();
        let Some(f) = force_flush(&mut self.framer, source) else {
            return 0;
        };
        raw.push(RawRecord::new(f.ts, RecordKind::Rx, f.bytes.clone()));
        let line = StagedLine {
            id: next_line_id(),
            ts: f.ts,
            bytes: f.bytes,
            shown_len: 0,
            unframed: false,
        };
        self.emit_lines(opts.paused, [line], opts, out);
        self.last_raw = None;
        1
    }

    /// 应用新的接收选项。断帧规则变化时先把残余字节按旧规则收成一帧，
    /// 避免旧规则下的数据被新规则吞掉。返回本次补发的行数。
    #[cfg(test)]
    pub(crate) fn apply_options(&mut self, opts: &RecvOptions, out: &mut Vec<LogLine>) -> usize {
        self.apply_options_raw(opts, out, &mut Vec::new())
    }

    pub(crate) fn apply_options_raw(
        &mut self,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
        raw: &mut Vec<RawRecord>,
    ) -> usize {
        let sig = frame_config_signature(&opts.frame_rules);
        let changed = self
            .frame_sig
            .as_deref()
            .map(|old| old != sig)
            .unwrap_or(false);
        self.frame_sig = Some(sig);
        if changed {
            return self.flush_residue_raw(opts, FrameSource::Config, out, raw);
        }
        0
    }

    fn arm_timers(&mut self, wait: FrameWait, now: u64) {
        self.idle_deadline = wait.idle_ms.map(|ms| now + ms as u64);
        self.interval_deadline = wait.interval_ms.map(|ms| now + ms as u64);
    }

    fn clear_deadlines(&mut self) {
        self.idle_deadline = None;
        self.interval_deadline = None;
    }
}

fn make_rx_line(id: u64, ts: u64, bytes: &[u8], opts: &RecvOptions) -> LogLine {
    LogLine {
        id,
        dir: LineDir::Rx,
        ts,
        text: decode_bytes(bytes, &opts.encoding),
        hex_text: to_hex(bytes),
        eol: None,
    }
}
