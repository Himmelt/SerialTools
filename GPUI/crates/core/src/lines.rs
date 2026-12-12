//! 接收流水线：断帧 → 解码 → 日志行组装。
//!
//! Tauri2 版把这一段放在前端（`store.tsx` 的 `pushFrame` / `pushLine` / `flush`），
//! 后端只投原始字节。这里整体下沉到 core：读线程每拿到一批字节，就在这里产出
//! [`LogLine`]，`text` 与 `hex_text` 一次算好，渲染层不再重算编码。
//!
//! 行为与前端保持一致的三点：
//! - 两条断帧规则都不可用时，所有接收数据**续写同一行**（`last_raw` 记住行 id 与累计字节，
//!   续写时按同一个 id 重新发出整行，外壳按 id 覆盖）；
//! - 暂停期间不生成日志行，只累加 `pending_count`（原始字节数照常回报）；
//! - 间隔规则的定时收尾：纯间隔模式下定时器从首字节起算、不被后续数据重置，
//!   混合模式下每批数据重置（否则固定间隔会把半个帧切走并重置同步状态）。

use std::sync::atomic::{AtomicU64, Ordering};

use crate::codec::decode_bytes;
use crate::frame::{
    feed_frame, force_flush, frame_config_signature, rules_usable, FrameSource, FramerState,
};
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
}

#[derive(Default)]
pub(crate) struct RxPipeline {
    framer: FramerState,
    /// 上一次的规则签名；变了要先收掉残余字节
    frame_sig: Option<String>,
    /// 间隔规则的收尾截止时间（毫秒）
    gap_deadline: Option<u64>,
    last_raw: Option<RawLine>,
    pending_count: u64,
}

impl RxPipeline {
    pub(crate) fn pending(&self) -> u64 {
        self.pending_count
    }

    pub(crate) fn clear_pending(&mut self) {
        self.pending_count = 0;
    }

    /// 连接关闭 / 回到监听中时调用：状态回到初始（与前端 `closeFramer` 删除状态一致）。
    pub(crate) fn reset(&mut self) {
        self.framer = FramerState::default();
        self.frame_sig = None;
        self.gap_deadline = None;
        self.last_raw = None;
    }

    /// 喂入一批原始字节，返回这批的字节数（供 `RxBatch.bytes` 计数）。
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        ts: u64,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
    ) -> usize {
        let (gap_on, delim_on) = rules_usable(&opts.frame_rules);
        let framing = gap_on || delim_on;
        // 首次喂数据时记下当前规则签名，之后规则变更才能据此补收残余字节
        if self.frame_sig.is_none() {
            self.frame_sig = Some(frame_config_signature(&opts.frame_rules));
        }

        if opts.paused {
            // 暂停：分帧器照常推进（保持标记同步），产出的帧直接丢弃并计数
            if framing {
                let (frames, wait) = feed_frame(&mut self.framer, bytes, ts, &opts.frame_rules);
                self.pending_count += frames.len() as u64;
                self.arm_gap_timer(wait, delim_on, ts);
            } else {
                self.pending_count += 1;
            }
            return bytes.len();
        }

        if framing {
            let (frames, wait) = feed_frame(&mut self.framer, bytes, ts, &opts.frame_rules);
            for f in frames {
                out.push(make_rx_line(next_line_id(), f.ts, &f.bytes, opts));
            }
            // 断帧产出的行都是完整行，后续原始数据不能续写它
            self.last_raw = None;
            self.arm_gap_timer(wait, delim_on, ts);
        } else {
            self.gap_deadline = None;
            match self.last_raw.take() {
                Some(mut raw) => {
                    raw.bytes.extend_from_slice(bytes);
                    raw.ts = ts;
                    out.push(make_rx_line(raw.id, raw.ts, &raw.bytes, opts));
                    self.last_raw = Some(raw);
                }
                None => {
                    let id = next_line_id();
                    out.push(make_rx_line(id, ts, bytes, opts));
                    self.last_raw = Some(RawLine {
                        id,
                        bytes: bytes.to_vec(),
                        ts,
                    });
                }
            }
        }
        bytes.len()
    }

    /// 读线程两次读之间的空档调用：间隔规则到点则把残余字节收成一帧。
    pub(crate) fn tick(&mut self, now: u64, opts: &RecvOptions, out: &mut Vec<LogLine>) -> usize {
        let Some(deadline) = self.gap_deadline else {
            return 0;
        };
        if now < deadline {
            return 0;
        }
        self.gap_deadline = None;
        self.flush_residue(opts, FrameSource::Timer, out)
    }

    /// 把缓冲里的残余字节收成一帧（定时器 / 关闭 / 规则变更）。
    pub(crate) fn flush_residue(
        &mut self,
        opts: &RecvOptions,
        source: FrameSource,
        out: &mut Vec<LogLine>,
    ) -> usize {
        self.gap_deadline = None;
        let Some(f) = force_flush(&mut self.framer, source) else {
            return 0;
        };
        if opts.paused {
            self.pending_count += 1;
            return 0;
        }
        out.push(make_rx_line(next_line_id(), f.ts, &f.bytes, opts));
        self.last_raw = None;
        1
    }

    /// 应用新的接收选项。断帧规则变化时先把残余字节按旧规则收成一帧，
    /// 避免旧规则下的数据被新规则吞掉。返回本次补发的行数。
    pub(crate) fn apply_options(&mut self, opts: &RecvOptions, out: &mut Vec<LogLine>) -> usize {
        let sig = frame_config_signature(&opts.frame_rules);
        let changed = self
            .frame_sig
            .as_deref()
            .map(|old| old != sig)
            .unwrap_or(false);
        self.frame_sig = Some(sig);
        if changed {
            return self.flush_residue(opts, FrameSource::Config, out);
        }
        0
    }

    fn arm_gap_timer(&mut self, wait: Option<u32>, delim_usable: bool, now: u64) {
        match wait {
            Some(ms) => {
                // 混合模式：每批数据重置；纯间隔：从首字节起算，不被后续数据推后
                if delim_usable || self.gap_deadline.is_none() {
                    self.gap_deadline = Some(now + ms as u64);
                }
            }
            None => self.gap_deadline = None,
        }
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
