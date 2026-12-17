/**
 * 「本地 IP」下拉的候选与取值。
 *
 * 语义与后端 `local_ip.rs` 一致：留空 = 自动（由系统按远端地址族选择），
 * 下拉里第一项固定是「自动」，后面是本机网卡地址。
 *
 * Radix 的 `Select.Item` 不接受空字符串取值，所以「自动」用一个哨兵值，
 * 取回时再换回空串。
 */

/** 「自动」选项在下拉里的取值（不会写进配置）。 */
export const AUTO_IP_VALUE = '__auto__';

/**
 * 候选列表：自动 + 本机地址。
 *
 * 当前值不在本机地址列表里时（配置来自别的机器 / 网卡已拔掉）也要列出来，
 * 否则下拉框里找不到当前值，会显示成空。
 */
export function localIpOptions(current: string, ips: string[]): { value: string; label: string }[] {
  const options = [{ value: AUTO_IP_VALUE, label: '自动' }];
  for (const ip of ips) {
    options.push({ value: ip, label: ip });
  }
  if (current && current !== AUTO_IP_VALUE && !ips.includes(current)) {
    options.push({ value: current, label: current });
  }
  return options;
}

/** 下拉当前显示的取值（空串 → 「自动」）。 */
export function localIpValue(current: string): string {
  return current || AUTO_IP_VALUE;
}

/** 下拉选中的值 → 写回配置的值（「自动」→ 空串）。 */
export function localIpFromValue(value: string): string {
  return value === AUTO_IP_VALUE ? '' : value;
}
