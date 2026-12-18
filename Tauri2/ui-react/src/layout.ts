/**
 * 表单行的标签列宽度。
 *
 * 规则：列宽 = 本组最长标签的宽度 + 8px 间距。
 * - CJK 按 1 个字宽、ASCII 按 0.55 个字宽估算（`em` 相对 `.row` 的字号）；
 * - 同一组（同一卡片 / 同一栏）共用一个宽度，控件左边才能对齐；
 * - 只按最长标签算，短标签（端口、校验…）不再留一大片空白，控件能分到更多空间。
 */

/** 估算一段文字的宽度（单位：em）。 */
function textEm(text: string): number {
  let w = 0;
  for (const ch of text) {
    w += (ch.codePointAt(0) ?? 0) >= 0x2e80 ? 1 : 0.55;
  }
  return w;
}

/** 本组最长标签的宽度（单位：em），不含间距。 */
export function labelEm(labels: string[]): number {
  let max = 0;
  for (const label of labels) {
    const w = textEm(label);
    if (w > max) max = w;
  }
  return Number(max.toFixed(2));
}

/** 生成标签列宽度，形如 `calc(3em + 8px)`。 */
export function labelWidth(labels: string[]): string {
  return `calc(${labelEm(labels)}em + 8px)`;
}

/**
 * 开关标签列宽度：形如 `calc(3em + 10px)`。
 *
 * 间距用 10px（与 `.sw` 的 gap 一致）。同一组的开关共用一个宽度，
 * 开关才会整齐地排在同一个位置。
 */
export function swLabelWidth(labels: string[]): string {
  return `calc(${labelEm(labels)}em + 10px)`;
}
