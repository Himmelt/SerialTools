/**
 * 日志虚拟滚动的窗口计算。
 *
 * 抽成纯函数，便于单测覆盖边界（空列表、阈值边界、滚动到底、越界滚动），
 * 也避免组件里那套数学逻辑只能靠肉眼验证。
 */
export interface VirtualWindow {
  /** 是否启用窗口化 */
  on: boolean;
  /** 渲染区间 [start, end) */
  start: number;
  end: number;
  /** 上方占位高度（px） */
  topPad: number;
  /** 下方占位高度（px） */
  botPad: number;
}

export interface VirtualOptions {
  /** 行数超过该值才启用窗口化 */
  threshold: number;
  /** 可视区上下额外渲染的行数 */
  overscan: number;
}

export function computeVirtualWindow(
  total: number,
  scrollTop: number,
  viewportH: number,
  lineH: number,
  { threshold, overscan }: VirtualOptions
): VirtualWindow {
  const on = total > threshold && lineH > 0;
  if (!on) return { on, start: 0, end: total, topPad: 0, botPad: 0 };

  /* 滚动位置夹紧到有效范围：内容变短或滚动越界时不会算出负的/越界的窗口 */
  const maxScroll = Math.max(0, total * lineH - viewportH);
  const top = Math.max(0, Math.min(scrollTop, maxScroll));

  const start = Math.max(0, Math.floor(top / lineH) - overscan);
  const end = Math.min(total, Math.ceil((top + viewportH) / lineH) + overscan);
  return {
    on,
    start,
    end,
    topPad: start * lineH,
    botPad: Math.max(0, (total - end) * lineH),
  };
}
