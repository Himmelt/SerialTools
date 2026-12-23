import type { LineDir } from './types';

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

/** 本地时区相对 UTC 的分钟偏移（东八区为 +480），供原始日志导出使用 */
export function tzOffsetMinutes(): number {
  return -new Date().getTimezoneOffset();
}

/** Tauri invoke 失败一般是字符串；统一去掉 Error: 前缀 */
export function errText(e: unknown): string {
  return String(e).replace(/^Error:\s*/, '');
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
