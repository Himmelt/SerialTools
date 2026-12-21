/**
 * 实例持久化往返测试：模拟「配置 → 落盘 JSON → 重启恢复」。
 *
 * 运行：node --experimental-strip-types tools/session-persist-test.mts
 */
import assert from 'node:assert/strict';
import {
  makeSession,
  snapshotSessions,
  restoreSessions,
} from '../ui-react/src/session.ts';

let passed = 0;
function check(name: string, fn: () => void) {
  fn();
  passed++;
  console.log(`  ok  ${name}`);
}

const P = (id: string, name: string, text: string, hex = false) => ({
  id,
  name,
  text,
  hex,
  eol: hex ? '' : '\\r\\n',
  checked: true,
});

const serialParams = (port: string, baud: string) => ({
  serial: { port, baud, dataBits: '8', parity: 'none', stopBits: '1', flow: 'none' },
  net: { mode: 'tcp-client' as const, host: '127.0.0.1', port: 502, localHost: '', localPort: 0, replyToSource: false },
});

const netParams = (mode: 'tcp-server' | 'tcp-client' | 'udp', port: number) => ({
  serial: { port: '', baud: '115200', dataBits: '8', parity: 'none', stopBits: '1', flow: 'none' },
  net: { mode, host: '0.0.0.0', port, localHost: '', localPort: 0, replyToSource: false },
});

/* 两个实例，配置刻意各不相同 */
const s1 = makeSession('COM1', 'serial', serialParams('COM3', '9600'), '我的串口', {
  recv: {
    hex: true,
    ts: false,
    encoding: 'gbk',
    wrap: false,
    paused: true,
    frameRules: {
      idle: { enabled: true, idleMs: 5000 },
      interval: { enabled: true, intervalMs: 120 },
      custom: { enabled: true, startHex: '02 C4', endHex: '', include: 'start' },
    },
  },
  send: { hex: true, eol: '', loopMs: 250, timer: true },
  draft: '01 03 00 00 00 02 C4 0B',
  presets: [P('a', '读状态', 'AT+STATUS?'), P('b', '读寄存器', '01 03 00 00 00 02 C4 0B', true)],
  history: [{ key: 'H:01 03|', text: '01 03', hex: true, eol: '', ts: 111 }],
});

const s2 = makeSession('接口 2', 'net', netParams('tcp-server', 9000), undefined, {
  draft: 'AT\r\n',
  presets: [P('c', '自定义', 'PING')],
  history: [],
});

const { snap, idx } = snapshotSessions([s1, s2], s2.id);

/* 模拟落盘再读回 */
const disk = JSON.parse(JSON.stringify({ sessions: snap, activeIndex: idx }));
const restored = restoreSessions(disk.sessions, [P('d', '默认', 'AT')]);

check('实例数量与激活索引', () => {
  assert.equal(restored.length, 2);
  assert.equal(disk.activeIndex, 1);
});

const [r1, r2] = restored;

check('接口参数各自保留', () => {
  assert.equal(r1.params.serial.port, 'COM3');
  assert.equal(r1.params.serial.baud, '9600');
  assert.equal(r1.customName, '我的串口');
  assert.equal(r2.params.net.mode, 'tcp-server');
  assert.equal(r2.params.net.port, 9000);
});

check('接收配置（含断帧规则）各自保留', () => {
  assert.equal(r1.recv.hex, true);
  assert.equal(r1.recv.ts, false);
  assert.equal(r1.recv.encoding, 'gbk');
  assert.equal(r1.recv.wrap, false);
  assert.equal(r1.recv.frameRules.idle.idleMs, 5000);
  assert.equal(r1.recv.frameRules.interval.intervalMs, 120);
  assert.equal(r1.recv.frameRules.interval.enabled, true);
  assert.equal(r1.recv.frameRules.custom.enabled, true);
  assert.equal(r1.recv.frameRules.custom.startHex, '02 C4');
  assert.equal(r1.recv.frameRules.custom.include, 'start');
  // 未配置的实例回到默认
  assert.equal(r2.recv.frameRules.idle.idleMs, 20);
  assert.equal(r2.recv.frameRules.idle.enabled, true);
  assert.equal(r2.recv.frameRules.interval.enabled, false);
  assert.equal(r2.recv.hex, false);
});

check('发送配置各自保留', () => {
  assert.equal(r1.send.hex, true);
  assert.equal(r1.send.loopMs, 250);
  assert.equal(r1.send.eol, '');
  assert.equal(r2.send.loopMs, 1000);
});

check('发送框草稿各自保留', () => {
  assert.equal(r1.draft, '01 03 00 00 00 02 C4 0B');
  assert.equal(r2.draft, 'AT\r\n');
});

check('预设与历史按实例隔离', () => {
  assert.deepEqual(r1.presets.map((p) => p.name), ['读状态', '读寄存器']);
  assert.deepEqual(r2.presets.map((p) => p.name), ['自定义']);
  assert.equal(r1.history.length, 1);
  assert.equal(r2.history.length, 0);
  // 两个实例的数组是独立引用，互不串改
  assert.notEqual(r1.presets, r2.presets);
  r1.presets.push(P('z', '临时', 'X'));
  assert.equal(r2.presets.length, 1);
});

check('运行时状态不恢复（暂停/定时发送重置）', () => {
  assert.equal(r1.recv.paused, false);
  assert.equal(r1.send.timer, false);
  assert.equal(r1.status, 'idle');
});

check('旧配置迁移：缺 per-session 预设时用全局默认补齐', () => {
  const legacy = [{ name: 'COM1', tab: 'serial' as const, params: serialParams('COM1', '115200') }];
  const migrated = restoreSessions(legacy, [P('x', 'A', 'A'), P('y', 'B', 'B'), P('z', 'C', 'C')]);
  assert.equal(migrated.length, 1);
  assert.equal(migrated[0].presets.length, 3);
  assert.equal(migrated[0].draft, '');
  assert.equal(migrated[0].recv.frameRules.idle.idleMs, 20);
  assert.equal(migrated[0].recv.frameRules.idle.enabled, true);
});

check('旧断帧配置迁移：gap/delimiter → idle/custom', () => {
  const legacy = [
    {
      name: 'COM1',
      tab: 'serial' as const,
      params: serialParams('COM1', '115200'),
      presets: [],
      recv: {
        frameRules: {
          gap: { kind: 'gap', enabled: true, gapMs: 35 },
          delimiter: { kind: 'delimiter', enabled: true, startHex: 'AA', endHex: '', include: 'start' },
        },
      },
    },
  ];
  const out = restoreSessions(legacy as never[], []);
  const rules = out[0].recv.frameRules;
  assert.equal(rules.idle.enabled, true);
  assert.equal(rules.idle.idleMs, 35);
  assert.equal(rules.custom.enabled, true);
  assert.equal(rules.custom.startHex, 'AA');
  assert.equal(rules.interval.enabled, false);
  assert.equal(rules.interval.intervalMs, 50);
});

check('显式空预设（[]）不被默认覆盖', () => {
  const saved = [{ name: 'X', tab: 'net' as const, params: netParams('udp', 8000), presets: [] }];
  const out = restoreSessions(saved, [P('d', '默认', 'AT')]);
  assert.equal(out[0].presets.length, 0);
});

check('完全没有快照时创建一个默认实例', () => {
  const out = restoreSessions([], [P('d', '默认', 'AT')]);
  assert.equal(out.length, 1);
  assert.equal(out[0].tab, 'serial');
  assert.equal(out[0].presets.length, 1);
});

check('条目自带的发送设置：旧配置缺字段时逐条补默认值', () => {
  const legacy = [
    {
      name: 'COM1',
      tab: 'serial' as const,
      params: serialParams('COM1', '115200'),
      /* 旧预设 / 旧历史都没有发送设置 */
      presets: [{ id: 'a', name: '旧预设', text: 'AT', hex: false, eol: '\\r\\n', checked: true }],
      history: [{ key: 'T:AT|\\r\\n', text: 'AT', hex: false, eol: '\\r\\n', ts: 1 }],
    },
  ];
  const out = restoreSessions(legacy as never[], []);
  const p = out[0].presets[0];
  const h = out[0].history[0];
  for (const it of [p, h]) {
    assert.equal(it.useRecvEncoding, true);
    assert.equal(it.encoding, 'utf-8');
    assert.equal(it.newline, '\\n');
    assert.equal(it.loopMs, 1000);
  }
});

check('条目自带的发送设置：已有的值原样保留', () => {
  const s = makeSession('COM1', 'serial', serialParams('COM1', '115200'), undefined, {
    presets: [
      {
        id: 'a',
        name: '带设置',
        text: 'AT',
        hex: false,
        eol: '',
        useRecvEncoding: false,
        encoding: 'gbk',
        newline: '\\r\\n',
        loopMs: 250,
        checked: true,
      },
    ],
    history: [],
  });
  assert.equal(s.presets[0].useRecvEncoding, false);
  assert.equal(s.presets[0].encoding, 'gbk');
  assert.equal(s.presets[0].newline, '\\r\\n');
  assert.equal(s.presets[0].loopMs, 250);
});

console.log(`\n全部通过：${passed} 项`);
