import assert from 'node:assert/strict';
import {
  feedFrame,
  forceFlush,
  newFramerState,
  parseHexPattern,
  MAX_FRAME_BYTES,
} from '../ui-react/src/framing.ts';

const gapOnly = (gapMs: number) => ({
  gap: { kind: 'gap', enabled: true, gapMs },
  delimiter: { kind: 'delimiter', enabled: false, startHex: '', endHex: '', include: 'both' },
});

const delimOnly = (startHex: string, endHex: string, include = 'both') => ({
  gap: { kind: 'gap', enabled: false, gapMs: 30 },
  delimiter: { kind: 'delimiter', enabled: true, startHex, endHex, include },
});

const both = (gapMs: number, startHex: string, endHex: string) => ({
  gap: { kind: 'gap', enabled: true, gapMs },
  delimiter: { kind: 'delimiter', enabled: true, startHex, endHex, include: 'both' },
});

const hx = (bytes: Uint8Array | number[]) =>
  Array.from(bytes, (b) => b.toString(16).toUpperCase().padStart(2, '0')).join(' ');

let count = 0;
function test(name: string, fn: () => void) {
  fn();
  count++;
  console.log(`ok ${count} - ${name}`);
}

test('parseHexPattern 兼容多种写法并拒绝奇数长度', () => {
  assert.deepEqual(parseHexPattern('AA 55 0D 0A'), [0xaa, 0x55, 0x0d, 0x0a]);
  assert.deepEqual(parseHexPattern('aa550d0a'), [0xaa, 0x55, 0x0d, 0x0a]);
  assert.deepEqual(parseHexPattern('0xAA, 0x55'), [0xaa, 0x55]);
  assert.deepEqual(parseHexPattern(''), []);
  assert.deepEqual(parseHexPattern('A'), []);
});

test('间隔断帧：静默期前收一帧，残余由定时器收尾', () => {
  const st = newFramerState();
  const cfg = gapOnly(30);
  const a = feedFrame(st, Uint8Array.from([0x01, 0x02]), 1000, cfg);
  const b = feedFrame(st, Uint8Array.from([0x03]), 1010, cfg);
  assert.equal(a.frames.length + b.frames.length, 0);
  assert.equal(a.waitMs, 30);
  const c = feedFrame(st, Uint8Array.from([0x04]), 1100, cfg);
  assert.equal(c.frames.length, 1);
  assert.equal(c.frames[0].source, 'gap');
  assert.equal(hx(c.frames[0].bytes), '01 02 03');
  assert.equal(c.frames[0].ts, 1010);
  const last = forceFlush(st, 'timer');
  assert.equal(hx(last!.bytes), '04');
  assert.equal(last!.source, 'timer');
});

test('起止标记：一段里多帧，噪声在起始标记前被丢弃', () => {
  const st = newFramerState();
  const cfg = delimOnly('AA 55', '0D 0A');
  const r = feedFrame(
    st,
    Uint8Array.from([0x11, 0xaa, 0x55, 0x01, 0x02, 0x0d, 0x0a, 0x22, 0xaa, 0x55, 0x03, 0x0d, 0x0a]),
    1000,
    cfg
  );
  assert.equal(r.frames.length, 2);
  assert.equal(hx(r.frames[0].bytes), 'AA 55 01 02 0D 0A');
  assert.equal(hx(r.frames[1].bytes), 'AA 55 03 0D 0A');
  assert.equal(r.frames[0].source, 'delimiter');
  assert.equal(forceFlush(st), null);
});

test('边界字节可去掉头尾或只留其一', () => {
  const body = Uint8Array.from([0xaa, 0x55, 0x01, 0x0d, 0x0a]);
  for (const [include, expected] of [
    ['both', 'AA 55 01 0D 0A'],
    ['none', '01'],
    ['start', 'AA 55 01'],
    ['end', '01 0D 0A'],
  ] as const) {
    const st = newFramerState();
    const r = feedFrame(st, body, 1000, delimOnly('AA 55', '0D 0A', include));
    assert.equal(hx(r.frames[0].bytes), expected);
  }
});

test('两条规则同时启用：间隔先命中，再由结束标记切出后一帧', () => {
  const st = newFramerState();
  const cfg = both(30, 'AA 55', '0D 0A');
  feedFrame(st, Uint8Array.from([0xaa, 0x55, 0x01]), 1000, cfg);
  const r = feedFrame(st, Uint8Array.from([0xaa, 0x55, 0x02, 0x0d, 0x0a]), 1100, cfg);
  assert.equal(r.frames.length, 2);
  assert.equal(r.frames[0].source, 'gap');
  assert.equal(hx(r.frames[0].bytes), 'AA 55 01');
  assert.equal(r.frames[1].source, 'delimiter');
  assert.equal(hx(r.frames[1].bytes), 'AA 55 02 0D 0A');
});

test('帧头再次出现立即切帧，不等间隔超时（帧头前内容成帧）', () => {
  const st = newFramerState();
  const cfg = both(5000, '02 C4', '0D 0A');
  const r1 = feedFrame(st, Uint8Array.from([0x02, 0xc4, 0x0b, 0x01]), 1000, cfg);
  assert.equal(r1.frames.length, 0);
  const r2 = feedFrame(st, Uint8Array.from([0x02, 0xc4, 0x0b, 0x02]), 1010, cfg);
  assert.equal(r2.frames.length, 1);
  assert.equal(r2.frames[0].source, 'delimiter');
  assert.equal(hx(r2.frames[0].bytes), '02 C4 0B 01');
  const r3 = feedFrame(st, Uint8Array.from([0x02, 0xc4, 0x0b, 0x03]), 1020, cfg);
  assert.equal(hx(r3.frames[0].bytes), '02 C4 0B 02');
  assert.equal(hx(forceFlush(st, 'close')!.bytes), '02 C4 0B 03');
});

test('只有起始标记时按标记重新同步', () => {
  const st = newFramerState();
  const cfg = delimOnly('AA', '');
  feedFrame(st, Uint8Array.from([0x11, 0x22]), 1000, cfg);
  const r = feedFrame(st, Uint8Array.from([0xaa, 0x33]), 1010, cfg);
  assert.equal(r.frames.length, 0);
  assert.equal(hx(forceFlush(st, 'close')!.bytes), 'AA 33');
});

test('超长帧保护：超过上限立即切帧', () => {
  const st = newFramerState();
  const cfg = gapOnly(30);
  const big = new Uint8Array(MAX_FRAME_BYTES + 1);
  const r = feedFrame(st, big, 1000, cfg);
  assert.equal(r.frames.length, 1);
  assert.equal(r.frames[0].source, 'overflow');
  assert.equal(r.frames[0].bytes.length, MAX_FRAME_BYTES + 1);
});

test('重叠起始标记不产生空帧', () => {
  /* 起始标记 AA AA 在数据里重叠出现，且 include 不含起始字节：
     旧实现会因 from > to 切出一个零字节帧，界面上多出空行。 */
  const st = newFramerState();
  const cfg = delimOnly('AA AA', '', 'none');
  const r = feedFrame(st, Uint8Array.from([0xaa, 0xaa, 0xaa, 0x01]), 1000, cfg);
  assert.equal(r.frames.filter((f) => f.bytes.length === 0).length, 0);
  assert.equal(hx(forceFlush(st, 'close')!.bytes), 'AA AA 01');
});

console.log(`\n${count} tests passed`);
