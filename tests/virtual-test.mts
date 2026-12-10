/**
 * 日志虚拟滚动窗口计算的边界测试。
 *
 * 运行：node --experimental-strip-types tests/virtual-test.mts
 */
import assert from 'node:assert/strict';
import { computeVirtualWindow } from '../ui-react/src/virtual.ts';

let count = 0;
function test(name: string, fn: () => void) {
  fn();
  count++;
  console.log(`ok ${count} - ${name}`);
}

const opts = { threshold: 200, overscan: 16 };
const W = (total: number, scrollTop: number, viewportH = 400, lineH = 20) =>
  computeVirtualWindow(total, scrollTop, viewportH, lineH, opts);

test('空列表不启用窗口化', () => {
  const w = W(0, 0);
  assert.equal(w.on, false);
  assert.equal(w.start, 0);
  assert.equal(w.end, 0);
  assert.equal(w.topPad, 0);
  assert.equal(w.botPad, 0);
});

test('阈值边界：等于阈值不启用，超过才启用', () => {
  assert.equal(W(200, 0).on, false);
  assert.equal(W(201, 0).on, true);
});

test('顶部：窗口从 0 开始，下方占位撑起总高度', () => {
  const w = W(3000, 0);
  assert.equal(w.start, 0);
  assert.equal(w.end, 36); // ceil(400/20)=20 + 16
  assert.equal(w.topPad, 0);
  assert.equal(w.botPad, (3000 - 36) * 20);
});

test('中间：窗口跟随滚动位置', () => {
  const w = W(3000, 10000);
  assert.equal(w.start, 484); // floor(10000/20)=500 - 16
  assert.equal(w.end, 536); // ceil(10400/20)=520 + 16
  assert.equal(w.topPad, 484 * 20);
  assert.equal(w.botPad, (3000 - 536) * 20);
});

test('滚到底：渲染到末行且无下方占位', () => {
  const w = W(3000, 59600); // 3000*20 - 400
  assert.equal(w.end, 3000);
  assert.equal(w.botPad, 0);
  assert.ok(w.start < w.end);
});

test('越界滚动被夹紧，与滚到底结果一致', () => {
  assert.deepEqual(W(3000, 999999), W(3000, 59600));
});

test('lineH 为 0 时不启用', () => {
  assert.equal(W(3000, 0, 400, 0).on, false);
});

test('窗口始终落在 [0, total] 内且 start <= end', () => {
  for (const total of [0, 1, 200, 201, 3000]) {
    for (const st of [0, 1, 500, 10000, 999999]) {
      const w = W(total, st);
      assert.ok(w.start >= 0 && w.start <= total, `start ${w.start} / total ${total}`);
      assert.ok(w.end >= 0 && w.end <= total, `end ${w.end} / total ${total}`);
      assert.ok(w.start <= w.end, `start ${w.start} > end ${w.end}`);
    }
  }
});

console.log(`\n${count} tests passed`);
