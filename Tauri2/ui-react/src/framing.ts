import type { CustomFrameRule, FrameConfig } from './types';

/** 帧的来源，便于以后在日志行上做标记 */
export type FrameSource = 'idle' | 'interval' | 'custom' | 'overflow' | 'config' | 'close';

/** 本次喂入后需要挂的两条计时（毫秒，相对现在） */
export interface FrameWait {
  /** 空闲断帧：距上一批字节的静默阈值 */
  idleMs: number | null;
  /** 间隔断帧：距当前帧首字节的剩余窗口 */
  intervalMs: number | null;
}

export interface Frame {
  bytes: Uint8Array;
  /** 触发切帧的时间戳；时间规则取最后一个字节的时间 */
  ts: number;
  source: FrameSource;
}

export interface FramerState {
  /** 尚未成帧的字节（Uint8Array 每字节只占 1 字节，避免 number[] 的 8 倍内存与 GC 压力） */
  buf: Uint8Array;
  /** 缓冲首字节时间 */
  startTs: number | null;
  /** 最近一次收到字节的时间 */
  lastTs: number | null;
  /** 配置了起始标记时，是否还在等待下一个起始标记 */
  awaitingStart: boolean;
}

/** 超长帧保护：避免异常流无限占用内存 */
export const MAX_FRAME_BYTES = 65536;

export function newFramerState(): FramerState {
  return { buf: new Uint8Array(0), startTs: null, lastTs: null, awaitingStart: true };
}

/** 追加字节并返回新缓冲（帧通常很短，复制成本可忽略；避免 number[] 的逐字节装箱） */
function concatBytes(a: Uint8Array, b: Uint8Array): Uint8Array {
  if (!a.length) return b.slice();
  if (!b.length) return a;
  const out = new Uint8Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

/** 解析十六进制标记，兼容 "AA 55"、"AA55"、"0xAA,0x55" 等写法 */
export function parseHexPattern(text: string): number[] {
  const cleaned = text.replace(/0x/gi, ' ').replace(/[^0-9a-fA-F]/g, ' ').trim();
  if (!cleaned) return [];
  const hex = cleaned.replace(/\s+/g, '');
  if (hex.length % 2 !== 0) return [];
  const out: number[] = [];
  for (let i = 0; i < hex.length; i += 2) out.push(parseInt(hex.slice(i, i + 2), 16));
  return out;
}

function indexOf(hay: Uint8Array, needle: number[], from: number): number {
  if (!needle.length) return -1;
  const last = hay.length - needle.length;
  for (let i = Math.max(0, from); i <= last; i++) {
    let ok = true;
    for (let j = 0; j < needle.length; j++) {
      if (hay[i + j] !== needle[j]) {
        ok = false;
        break;
      }
    }
    if (ok) return i;
  }
  return -1;
}

function takeAll(state: FramerState, source: FrameSource): Frame | null {
  if (!state.buf.length) return null;
  const bytes = state.buf.slice();
  const ts = state.lastTs ?? state.startTs ?? Date.now();
  state.buf = new Uint8Array(0);
  state.startTs = null;
  state.awaitingStart = true;
  return { bytes, ts, source };
}

function takeUntil(
  state: FramerState,
  endIndex: number,
  endLen: number,
  startLen: number,
  include: CustomFrameRule['include'],
  ts: number
): Frame {
  const keepStart = include === 'both' || include === 'start';
  const keepEnd = include === 'both' || include === 'end';
  const from = keepStart ? 0 : Math.min(startLen, state.buf.length);
  const to = keepEnd ? endIndex + endLen : endIndex;
  /* from > to 时 slice 返回空，属于标记重叠的退化情况，调用方会跳过空帧 */
  const bytes = state.buf.slice(from, to);
  state.buf = state.buf.slice(endIndex + endLen);
  state.startTs = state.buf.length ? state.startTs : null;
  state.awaitingStart = true;
  return { bytes, ts, source: 'custom' };
}

/** 再次遇到帧头：上一帧在此结束，新帧从该帧头开始（帧头不计入上一帧） */
function takeAtNextStart(
  state: FramerState,
  nextIdx: number,
  startLen: number,
  include: CustomFrameRule['include'],
  ts: number
): Frame {
  const keepStart = include === 'both' || include === 'start';
  /* 起点最多跳到下一帧帧头；重叠标记下 nextIdx 可能小于 startLen，夹紧避免出现空帧 */
  const from = keepStart ? 0 : Math.min(startLen, nextIdx);
  const bytes = state.buf.slice(from, nextIdx);
  state.buf = state.buf.slice(nextIdx);
  state.startTs = ts;
  state.awaitingStart = false;
  return { bytes, ts, source: 'custom' };
}

/** 三条规则里是否有真正可用的（与 GPUI 的 `rules_usable` 对齐） */
export function framingActive(cfg: FrameConfig): boolean {
  const idleOn = cfg.idle.enabled && cfg.idle.idleMs > 0;
  const intervalOn = cfg.interval.enabled && cfg.interval.intervalMs > 0;
  const customOn =
    cfg.custom.enabled &&
    (parseHexPattern(cfg.custom.startHex).length > 0 ||
      parseHexPattern(cfg.custom.endHex).length > 0);
  return idleOn || intervalOn || customOn;
}

/** 把新收到的字节喂给分帧器，返回本次切出的帧和需要挂的计时 */
export function feedFrame(
  state: FramerState,
  bytes: Uint8Array,
  ts: number,
  cfg: FrameConfig
): { frames: Frame[]; wait: FrameWait } {
  const frames: Frame[] = [];
  const idleOn = cfg.idle.enabled && cfg.idle.idleMs > 0;
  const intervalOn = cfg.interval.enabled && cfg.interval.intervalMs > 0;
  const start = cfg.custom.enabled ? parseHexPattern(cfg.custom.startHex) : [];
  const end = cfg.custom.enabled ? parseHexPattern(cfg.custom.endHex) : [];
  const customOn = cfg.custom.enabled && (start.length > 0 || end.length > 0);
  const none: FrameWait = { idleMs: null, intervalMs: null };
  if (!idleOn && !intervalOn && !customOn) return { frames, wait: none };

  /* 时间规则都在「新字节到来之前」结算：空闲看静默，间隔看固定窗口 */
  const idleDue = idleOn && state.lastTs !== null && ts - state.lastTs > cfg.idle.idleMs;
  const intervalDue =
    intervalOn && state.startTs !== null && ts - state.startTs >= cfg.interval.intervalMs;
  if (idleDue || intervalDue) {
    const f = takeAll(state, idleDue ? 'idle' : 'interval');
    if (f) frames.push(f);
  }

  state.buf = concatBytes(state.buf, bytes);
  if (state.startTs === null) state.startTs = ts;
  state.lastTs = ts;

  if (customOn) {
    while (true) {
      if (state.awaitingStart && start.length) {
        const idx = indexOf(state.buf, start, 0);
        if (idx < 0) {
          /* 起始标记之前的噪声丢弃，等待下一次同步 */
          state.buf = new Uint8Array(0);
          state.startTs = null;
          break;
        }
        if (idx > 0) state.buf = state.buf.slice(idx);
        state.awaitingStart = false;
        state.startTs = ts;
      }
      const endIdx = end.length ? indexOf(state.buf, end, 0) : -1;
      /* 从 1 开始找，避免把当前帧自己的帧头当成下一帧边界 */
      const startIdx = start.length && !state.awaitingStart ? indexOf(state.buf, start, 1) : -1;
      if (endIdx < 0 && startIdx < 0) break;
      /* 标记重叠/包含时可能切出零字节帧，直接跳过，避免界面上多出空行 */
      if (endIdx >= 0 && (startIdx < 0 || endIdx <= startIdx)) {
        const f = takeUntil(state, endIdx, end.length, start.length, cfg.custom.include, ts);
        if (f.bytes.length) frames.push(f);
      } else {
        const f = takeAtNextStart(state, startIdx, start.length, cfg.custom.include, ts);
        if (f.bytes.length) frames.push(f);
      }
    }
  }

  if (state.buf.length > MAX_FRAME_BYTES) {
    const f = takeAll(state, 'overflow');
    if (f) frames.push(f);
  }

  if (!state.buf.length) return { frames, wait: none };
  const startedAt = state.startTs ?? ts;
  return {
    frames,
    wait: {
      idleMs: idleOn ? cfg.idle.idleMs : null,
      /* 窗口从帧首字节起算；到点前剩多少就挂多久 */
      intervalMs: intervalOn
        ? Math.max(1, cfg.interval.intervalMs - (ts - startedAt))
        : null,
    },
  };
}

/** 定时器到点、连接关闭或规则变更时，把缓冲里的残余字节收成一帧 */
export function forceFlush(state: FramerState, source: FrameSource = 'idle'): Frame | null {
  return takeAll(state, source);
}

export function frameConfigSignature(cfg: FrameConfig): string {
  return JSON.stringify(cfg);
}
