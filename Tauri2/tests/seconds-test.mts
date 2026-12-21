/**
 * 发送卡的两个「间隔」以秒为单位显示、允许小数：换算逻辑必须是纯函数。
 * 语义与 GPUI `views/left_column.rs` 的 `parse_seconds` / `fmt_seconds` 逐条对齐。
 */
import assert from 'node:assert/strict';
import { fmtSeconds, parseSeconds } from '../ui-react/src/utils.ts';

const cases: Array<[string, () => void]> = [
  [
    '整数秒与小数秒都换算成毫秒',
    () => {
      assert.equal(parseSeconds('1', 10, 60000), 1000);
      assert.equal(parseSeconds('0.5', 10, 60000), 500);
      assert.equal(parseSeconds('1.234', 10, 60000), 1234);
      assert.equal(parseSeconds(' 2 ', 10, 60000), 2000);
    },
  ],
  [
    '越界、负数与非法输入返回 null',
    () => {
      assert.equal(parseSeconds('0.001', 10, 60000), null);
      assert.equal(parseSeconds('61', 10, 60000), null);
      assert.equal(parseSeconds('-1', 10, 60000), null);
      assert.equal(parseSeconds('abc', 10, 60000), null);
      assert.equal(parseSeconds('', 10, 60000), null);
      assert.equal(parseSeconds('1e3', 10, 60000), null);
    },
  ],
  [
    '毫秒显示成秒并去掉尾随 0',
    () => {
      assert.equal(fmtSeconds(1000), '1');
      assert.equal(fmtSeconds(500), '0.5');
      assert.equal(fmtSeconds(1500), '1.5');
      assert.equal(fmtSeconds(10), '0.01');
      assert.equal(fmtSeconds(0), '0');
    },
  ],
];

let failed = 0;
for (const [name, run] of cases) {
  try {
    run();
    console.log(`  ok  ${name}`);
  } catch (e) {
    failed++;
    console.error(`  FAIL  ${name}`);
    console.error(e);
  }
}

if (failed) {
  console.error(`\n${failed} 项失败`);
  process.exit(1);
}
console.log(`\n全部通过：${cases.length} 项`);
