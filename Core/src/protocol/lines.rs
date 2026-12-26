//! 接收流水线：断帧 → 解码 → 日志行组装。
//!
//! Tauri2 版把这一段放在前端（`store.tsx` 的 `pushFrame` / `pushLine` / `flush`），
//! 后端只投原始字节。这里整体下沉到 core：读线程每拿到一批字节，就在这里产出
//! [`LogLine`]，`text` 与 `hex_text` 一次算好，渲染层不再重算编码。
//!
//! 行为与前端保持一致的三点：
//! - 两条断帧规则都不可用时，所有接收数据**续写同一行**（`last_raw` 记住行 id 与累计字节，
//!   续写时按同一个 id 重新发出整行，外壳按 id 覆盖）；
//! - 暂停只是停止界面显示：暂停期间不产生界面行，原始字节仍照常写入原始日志库；
//!   恢复后不补发暂停期间的数据，并从新行开始；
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
}

impl RxPipeline {
    /// 暂停/继续切换：暂停期间不显示新行，恢复后也不补发；
    /// 原始字节仍照常进原始日志库，这里只清理显示侧状态并收尾残余帧。
    pub(crate) fn on_pause_changed(
        &mut self,
        opts: &RecvOptions,
        out: &mut Vec<LogLine>,
        raw: &mut Vec<RawRecord>,
    ) {
        // 暂停期间/暂停瞬间缓冲的残余字节仍要进原始库，但一律不产生显示行。
        let mut silent = opts.clone();
        silent.paused = true;
        self.flush_residue_raw(&silent, FrameSource::Config, out, raw);
        self.clear_deadlines();
        self.last_raw = None;
        self.framer = FramerState::default();
    }

    /// 本地 TX/SYS 行已经显示：断开无断帧 RX 的续写关系。
    pub(crate) fn note_local_line(&mut self) {
        self.last_raw = None;
    }

    /// 连接关闭 / 回到监听中时调用：状态回到初始（与前端 `closeFramer` 删除状态一致）。
    pub(crate) fn reset(&mut self) {
        self.framer = FramerState::default();
        self.frame_sig = None;
        self.clear_deadlines();
        self.last_raw = None;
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

        if framing {
            let (frames, wait) = feed_frame(&mut self.framer, bytes, ts, &opts.frame_rules);
            for f in frames {
                // 原始日志不随显示暂停/续写覆盖：每个成帧都原样记一条
                raw.push(RawRecord::new(f.ts, RecordKind::Rx, f.bytes.clone()));
                if !opts.paused {
                    out.push(make_rx_line(next_line_id(), f.ts, &f.bytes, opts));
                }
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
            if opts.paused {
                // 暂停显示：不生成界面行，也不维护续写状态（原始字节上面已记录）
                self.last_raw = None;
                return bytes.len();
            }
            match self.last_raw.take() {
                Some(mut raw) => {
                    raw.bytes.extend_from_slice(bytes);
                    raw.ts = ts;
                    out.push(make_rx_line(raw.id, raw.ts, &raw.bytes, opts));
                    self.last_raw = Some(raw);
                }
                None => {
                    let raw = RawLine {
                        id: next_line_id(),
                        bytes: bytes.to_vec(),
                        ts,
                    };
                    out.push(make_rx_line(raw.id, raw.ts, &raw.bytes, opts));
                    self.last_raw = Some(raw);
                }
            }
        }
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
        if !opts.paused {
            out.push(make_rx_line(next_line_id(), f.ts, &f.bytes, opts));
        }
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
