import type { LineDir } from './types';

/** 严格解析 HEX：只允许空白 / 逗号 / 0x 前缀，非法字符直接报错（回归 M4）。 */
export function parseHex(input: string): number[] {
  const out: number[] = [];
  let i = 0;
  const s = input;
  while (i < s.length) {
    const c = s[i];
    if (c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === ',' || c === '-') {
      i++;
      continue;
    }
    let digits = '';
    if (c === '0' && (s[i + 1] === 'x' || s[i + 1] === 'X')) {
      i += 2;
      while (i < s.length && /[0-9a-fA-F]/.test(s[i]) && digits.length < 2) digits += s[i++];
      if (!digits) throw new Error(`第 ${i} 处 "0x" 后缺少十六进制数字`);
    } else {
      while (i < s.length && /[0-9a-fA-F]/.test(s[i]) && digits.length < 2) digits += s[i++];
    }
    if (!digits) throw new Error(`含非法字符 "${s[i] ?? c}"，HEX 只允许 0-9 / A-F，可用空格或逗号分隔`);
    if (digits.length === 1 && /[0-9a-fA-F]/.test(s[i] ?? '')) {
      throw new Error(`"${digits}${s[i]}" 不是合法的字节，HEX 每字节需两位`);
    }
    out.push(parseInt(digits, 16));
  }
  return out;
}

export function toHex(bytes: number[] | Uint8Array): string {
  const arr = Array.from(bytes as ArrayLike<number>);
  if (!arr.length) return '';
  return arr.map((b) => b.toString(16).toUpperCase().padStart(2, '0')).join(' ');
}

const decoders = new Map<string, (b: Uint8Array) => string>();

export function decodeBytes(bytes: Uint8Array, enc: string): string {
  let dec = decoders.get(enc);
  if (!dec) {
    if (enc === 'ascii') {
      dec = (b: Uint8Array) => Array.from(b, (x) => (x < 0x80 ? String.fromCharCode(x) : '·')).join('');
    } else {
      let td: TextDecoder;
      try {
        td = new TextDecoder(enc);
      } catch {
        td = new TextDecoder('utf-8');
      }
      dec = (b: Uint8Array) => td.decode(b);
    }
    decoders.set(enc, dec);
  }
  return dec(bytes);
}

export function eolText(eol: string): string {
  if (eol === '\\r\\n') return '\r\n';
  if (eol === '\\n') return '\n';
  if (eol === '\\r') return '\r';
  return '';
}

/**
 * 秒（可带小数）→ 毫秒；超出 [minMs, maxMs] 或不是数字时返回 null。
 * 界面上的间隔以秒为单位显示，允许小数（如 0.5 = 500 ms）。
 */
export function parseSeconds(text: string, minMs: number, maxMs: number): number | null {
  const t = text.trim();
  if (!/^\d+(\.\d+)?$/.test(t)) return null;
  const ms = Math.round(Number(t) * 1000);
  if (!Number.isFinite(ms) || ms < minMs || ms > maxMs) return null;
  return ms;
}

/** 毫秒 → 秒的显示文本：去掉小数点后的尾随 0（1000 → "1"，500 → "0.5"）。 */
export function fmtSeconds(ms: number): string {
  const s = (ms / 1000).toFixed(3);
  const trimmed = s.replace(/0+$/, '').replace(/\.$/, '');
  return trimmed === '' ? '0' : trimmed;
}

/**
 * 把文本里的换行（\r\n / \n / \r）统一换成配置里的换行符写法。
 * 发送框里敲出来的换行默认是 \n，串口设备往往要 \r\n；
 * 未知写法（或空串）原样返回，避免把换行悄悄吃掉。
 */
export function applyNewline(text: string, newline: string): string {
  const nl = eolText(newline);
  if (!nl || !/[\r\n]/.test(text)) return text;
  return text.replace(/\r\n|\n|\r/g, nl);
}

export function fmtTs(ts: number): string {
  const d = new Date(ts);
  const p = (n: number, w = 2) => String(n).padStart(w, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(d.getMilliseconds(), 3)}`;
}

export function itemKey(it: { hex: boolean; text: string; eol?: string }): string {
  return `${it.hex ? 'H' : 'T'}:${it.text}|${it.eol ?? ''}`;
}

/**
 * 卡片上只显示一行：把真实的换行 / 制表符换成转义写法（`\r` `\n` `\t`）。
 *
 * 条目内容可以是多行的（弹窗里是多行文本框），卡片首行不能被撑成多行，
 * 所以显示时一律写成转义形式，其余字符原样保留。
 * 与 GPUI `views/util.rs` 的 `inline_escape` 逐条对齐。
 */
export function inlineText(text: string): string {
  return text.replace(/\r/g, '\\r').replace(/\n/g, '\\n').replace(/\t/g, '\\t');
}

/* ---------------- 颜色工具：主题色派生 ---------------- */

function hexToRgb(h: string): [number, number, number] {
  const n = parseInt(h.replace('#', ''), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

export function scaleColor(hex: string, f: number): string {
  const [r, g, b] = hexToRgb(hex);
  const c = (v: number) => Math.max(0, Math.min(255, Math.round(v * f)));
  return `rgb(${c(r)}, ${c(g)}, ${c(b)})`;
}

export function rgba(hex: string, a: number): string {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${a})`;
}

export function onAccent(hex: string): string {
  const [r, g, b] = hexToRgb(hex);
  return (0.299 * r + 0.587 * g + 0.114 * b) / 255 > 0.62 ? '#111827' : '#ffffff';
}

export function uid(prefix = 'id'): string {
  return `${prefix}${Date.now().toString(36)}${Math.random().toString(36).slice(2, 7)}`;
}

export function lineDirLabel(dir: LineDir): string {
  return dir.toUpperCase();
}

/* ---------------- 快捷键 ---------------- */

export function comboParts(combo: string): string[] {
  return combo.split('+').map((s) => s.trim()).filter(Boolean);
}

function normalizeKey(s: string): string {
  const k = s.toLowerCase();
  const alias: Record<string, string> = { esc: 'escape', escape: 'escape', space: ' ', del: 'delete', ins: 'insert' };
  return alias[k] ?? k;
}

/** 同时兼容 DOM 与 React 的键盘事件结构 */
export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** 判断键盘事件是否命中指定组合，如 Ctrl+N / Esc / Ctrl+\ */
export function comboMatches(e: KeyLike, combo: string): boolean {
  const parts = comboParts(combo);
  const key = normalizeKey(parts.pop() ?? '');
  const has = (m: string) => parts.some((p) => p.toLowerCase() === m);
  if (
    e.ctrlKey !== has('ctrl') ||
    e.shiftKey !== has('shift') ||
    e.altKey !== has('alt') ||
    e.metaKey !== has('meta')
  ) return false;
  return normalizeKey(e.key) === key;
}

/** 从键盘事件生成可保存的组合串；单独按修饰键时返回 null */
export function comboFromEvent(e: KeyLike): string | null {
  if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push('Ctrl');
  if (e.altKey) parts.push('Alt');
  if (e.shiftKey) parts.push('Shift');
  if (e.metaKey) parts.push('Meta');
  parts.push(e.key === ' ' ? 'Space' : e.key);
  return parts.join('+');
}
