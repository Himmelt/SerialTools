/**
 * 「本地 IP」下拉的候选与取值测试。
 *
 * 运行：node --experimental-strip-types tests/local-ip-test.mts
 */
import assert from 'node:assert/strict';
import { AUTO_IP_VALUE, localIpFromValue, localIpOptions, localIpValue } from '../ui-react/src/net.ts';

let passed = 0;
function check(name: string, fn: () => void) {
  fn();
  passed++;
  console.log(`  ok  ${name}`);
}

check('第一项固定是「自动」，后面跟本机地址', () => {
  const options = localIpOptions('', ['192.168.1.10', '127.0.0.1']);
  assert.equal(options.length, 3);
  assert.equal(options[0].value, AUTO_IP_VALUE);
  assert.equal(options[0].label, '自动');
  assert.deepEqual(
    options.slice(1).map((o) => o.value),
    ['192.168.1.10', '127.0.0.1'],
  );
});

check('当前值不在本机列表里时补进候选', () => {
  const options = localIpOptions('10.0.0.9', ['192.168.1.10']);
  assert.equal(options.length, 3);
  assert.equal(options[2].value, '10.0.0.9');
});

check('当前值已在本机列表里时不重复', () => {
  const options = localIpOptions('192.168.1.10', ['192.168.1.10']);
  assert.equal(options.length, 2);
});

check('「自动」与空串互转', () => {
  assert.equal(localIpValue(''), AUTO_IP_VALUE);
  assert.equal(localIpValue('192.168.1.10'), '192.168.1.10');
  assert.equal(localIpFromValue(AUTO_IP_VALUE), '');
  assert.equal(localIpFromValue('192.168.1.10'), '192.168.1.10');
});

console.log(`\n全部通过：${passed} 项`);
