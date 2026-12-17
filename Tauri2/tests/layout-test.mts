/**
 * 标签列宽计算测试：验证「列宽 = 本组最长标签 + 8px 间距」的规则。
 *
 * 运行：node --experimental-strip-types tests/layout-test.mts
 */
import assert from 'node:assert/strict';
import { labelWidth } from '../ui-react/src/layout.ts';

let passed = 0;
function check(name: string, fn: () => void) {
  fn();
  passed++;
  console.log(`  ok  ${name}`);
}

check('中文标签按字宽计算', () => {
  assert.equal(labelWidth(['端口']), 'calc(2em + 8px)');
  assert.equal(labelWidth(['波特率']), 'calc(3em + 8px)');
});

check('ASCII 按 0.55 字宽折算', () => {
  assert.equal(labelWidth(['IP']), 'calc(1.1em + 8px)');
  assert.equal(labelWidth(['远端 IP']), 'calc(3.65em + 8px)');
});

check('取本组最长标签，短标签一起让位', () => {
  assert.equal(labelWidth(['端口', '波特率', '数据位', '停止位']), 'calc(3em + 8px)');
  assert.equal(labelWidth(['校验', '流控']), 'calc(2em + 8px)');
  assert.equal(labelWidth(['编码', '空闲超时', '间隔窗口']), 'calc(4em + 8px)');
});

check('空标签组退化为 0 字宽', () => {
  assert.equal(labelWidth([]), 'calc(0em + 8px)');
});

console.log(`\n全部通过：${passed} 项`);
