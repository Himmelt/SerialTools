//! 断帧器：逐条移植自 `Tauri2/ui-react/src/framing.ts`。
//!
//! 规则与边界行为必须与参照实现完全一致（`Tauri2/tests/framing-test.mts` 覆盖的用例
//! 已翻译成本文件的单测）：静默间隔在「新字节到来之前」先收掉上一帧；
//! 起止标记按字节序列同步，起始标记之前的噪声丢弃；任一规则先命中即切帧。
//!
//! 与 TS 版的唯一差别是时间戳类型（`u64` 毫秒）与缓冲表示（`Vec<u8>`）。

use crate::state::now_ms;
use crate::types::{FrameConfig, FrameInclude};

/// 超长帧保护：避免异常流无限占用内存
pub(crate) const MAX_FRAME_BYTES: usize = 65536;

/// 帧的来源，便于在日志行上做标记
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameSource {
    Gap,
    Delimiter,
    Timer,
    Overflow,
    Config,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) bytes: Vec<u8>,
    /// 触发切帧的时间戳；间隔断帧取最后一个字节的时间
    pub(crate) ts: u64,
    pub(crate) source: FrameSource,
}

/// 尚未成帧的字节与同步状态
#[derive(Clone, Debug)]
pub(crate) struct FramerState {
    pub(crate) buf: Vec<u8>,
    /// 缓冲首字节时间
    pub(crate) start_ts: Option<u64>,
    /// 最近一次收到字节的时间
    pub(crate) last_ts: Option<u64>,
    /// 配置了起始标记时，是否还在等待下一个起始标记
    pub(crate) awaiting_start: bool,
}

impl Default for FramerState {
    fn default() -> Self {
        Self {
            buf: Vec::new(),
            start_ts: None,
            last_ts: None,
            awaiting_start: true,
        }
    }
}

/// 解析十六进制标记，兼容 `"AA 55"`、`"AA55"`、`"0xAA,0x55"` 等写法；
/// 奇数个十六进制数字视为无效，返回空。
pub(crate) fn parse_hex_pattern(text: &str) -> Vec<u8> {
    let lowered = text.to_ascii_lowercase().replace("0x", " ");
    let hex: String = lowered.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.is_empty() || hex.len() % 2 != 0 {
        return Vec::new();
    }
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
        .collect()
}

fn index_of(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let last = hay.len() - needle.len();
    let mut i = from;
    while i <= last {
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn take_all(state: &mut FramerState, source: FrameSource) -> Option<Frame> {
    if state.buf.is_empty() {
        return None;
    }
    let bytes = std::mem::take(&mut state.buf);
    let ts = state.last_ts.or(state.start_ts).unwrap_or_else(now_ms);
    state.start_ts = None;
    state.awaiting_start = true;
    Some(Frame { bytes, ts, source })
}

fn take_until(
    state: &mut FramerState,
    end_index: usize,
    end_len: usize,
    start_len: usize,
    include: FrameInclude,
    ts: u64,
) -> Frame {
    let keep_start = matches!(include, FrameInclude::Both | FrameInclude::Start);
    let keep_end = matches!(include, FrameInclude::Both | FrameInclude::End);
    let from = if keep_start {
        0
    } else {
        start_len.min(state.buf.len())
    };
    let to = if keep_end {
        end_index + end_len
    } else {
        end_index
    };
    // from > to 时为空，属于标记重叠的退化情况，调用方会跳过空帧
    let bytes = if from < to {
        state.buf[from..to].to_vec()
    } else {
        Vec::new()
    };
    state.buf.drain(..end_index + end_len);
    if state.buf.is_empty() {
        state.start_ts = None;
    }
    state.awaiting_start = true;
    Frame {
        bytes,
        ts,
        source: FrameSource::Delimiter,
    }
}

/// 再次遇到帧头：上一帧在此结束，新帧从该帧头开始（帧头不计入上一帧）
fn take_at_next_start(
    state: &mut FramerState,
    next_idx: usize,
    start_len: usize,
    include: FrameInclude,
    ts: u64,
) -> Frame {
    let keep_start = matches!(include, FrameInclude::Both | FrameInclude::Start);
    // 起点最多跳到下一帧帧头；重叠标记下 next_idx 可能小于 start_len，夹紧避免出现空帧
    let from = if keep_start {
        0
    } else {
        start_len.min(next_idx)
    };
    let bytes = if from < next_idx {
        state.buf[from..next_idx].to_vec()
    } else {
        Vec::new()
    };
    state.buf.drain(..next_idx);
    state.start_ts = Some(ts);
    state.awaiting_start = false;
    Frame {
        bytes,
        ts,
        source: FrameSource::Delimiter,
    }
}

/// 两条规则是否真正可用。
///
/// 返回 `(间隔规则可用, 起止标记规则可用)`。注意「规则被启用」不等于「可用」：
/// 间隔为 0、或起止标记都留空时，参照实现的 `feedFrame` 会直接丢弃数据，
/// 这里统一把这类配置视为「不参与断帧」，交由调用方按「两条规则都关闭」的旧行为续写。
pub(crate) fn rules_usable(cfg: &FrameConfig) -> (bool, bool) {
    let gap_on = cfg.gap.enabled && cfg.gap.gap_ms > 0;
    let delimiter_on = cfg.delimiter.enabled
        && (!parse_hex_pattern(&cfg.delimiter.start_hex).is_empty()
            || !parse_hex_pattern(&cfg.delimiter.end_hex).is_empty());
    (gap_on, delimiter_on)
}

/// 把新收到的字节喂给分帧器，返回本次切出的帧和间隔规则需要的定时器时长。
pub(crate) fn feed_frame(
    state: &mut FramerState,
    bytes: &[u8],
    ts: u64,
    cfg: &FrameConfig,
) -> (Vec<Frame>, Option<u32>) {
    let mut frames = Vec::new();
    let (gap_on, delimiter_on) = rules_usable(cfg);
    if !gap_on && !delimiter_on {
        return (frames, None);
    }
    let start = if delimiter_on {
        parse_hex_pattern(&cfg.delimiter.start_hex)
    } else {
        Vec::new()
    };
    let end = if delimiter_on {
        parse_hex_pattern(&cfg.delimiter.end_hex)
    } else {
        Vec::new()
    };

    // 间隔断帧发生在「新字节到来之前」：先收掉静默期之前的帧
    if gap_on {
        if let Some(last) = state.last_ts {
            if ts.saturating_sub(last) > cfg.gap.gap_ms as u64 {
                if let Some(f) = take_all(state, FrameSource::Gap) {
                    frames.push(f);
                }
            }
        }
    }

    state.buf.extend_from_slice(bytes);
    if state.start_ts.is_none() {
        state.start_ts = Some(ts);
    }
    state.last_ts = Some(ts);

    if delimiter_on {
        loop {
            if state.awaiting_start && !start.is_empty() {
                match index_of(&state.buf, &start, 0) {
                    None => {
                        // 起始标记之前的噪声丢弃，等待下一次同步
                        state.buf.clear();
                        state.start_ts = None;
                        break;
                    }
                    Some(idx) => {
                        if idx > 0 {
                            state.buf.drain(..idx);
                        }
                        state.awaiting_start = false;
                        state.start_ts = Some(ts);
                    }
                }
            }
            let end_idx = if end.is_empty() {
                None
            } else {
                index_of(&state.buf, &end, 0)
            };
            // 从 1 开始找，避免把当前帧自己的帧头当成下一帧边界
            let start_idx = if !start.is_empty() && !state.awaiting_start {
                index_of(&state.buf, &start, 1)
            } else {
                None
            };
            if end_idx.is_none() && start_idx.is_none() {
                break;
            }
            // 标记重叠/包含时可能切出零字节帧，直接跳过，避免界面上多出空行
            let take_end = match (end_idx, start_idx) {
                (Some(e), None) => Some(e),
                (Some(e), Some(s)) if e <= s => Some(e),
                _ => None,
            };
            if let Some(e) = take_end {
                let f = take_until(state, e, end.len(), start.len(), cfg.delimiter.include, ts);
                if !f.bytes.is_empty() {
                    frames.push(f);
                }
            } else if let Some(s) = start_idx {
                let f = take_at_next_start(state, s, start.len(), cfg.delimiter.include, ts);
                if !f.bytes.is_empty() {
                    frames.push(f);
                }
            } else {
                break;
            }
        }
    }

    if state.buf.len() > MAX_FRAME_BYTES {
        if let Some(f) = take_all(state, FrameSource::Overflow) {
            frames.push(f);
        }
    }

    let wait = if gap_on && !state.buf.is_empty() {
        Some(cfg.gap.gap_ms)
    } else {
        None
    };
    (frames, wait)
}

/// 定时器到点、连接关闭或规则变更时，把缓冲里的残余字节收成一帧。
pub(crate) fn force_flush(state: &mut FramerState, source: FrameSource) -> Option<Frame> {
    take_all(state, source)
}

/// 规则签名字符串：规则变更时用它判断是否需要先把残余字节收成一帧。
pub(crate) fn frame_config_signature(cfg: &FrameConfig) -> String {
    serde_json::to_string(cfg).unwrap_or_default()
}
