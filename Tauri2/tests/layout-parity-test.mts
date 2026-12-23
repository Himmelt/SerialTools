/**
 * 两端布局一致性检查：逐项比对 Tauri2 的 CSS 与 GPUI 的 Rust 常量。
 *
 * 背景：卡片统一之后，两端必须给出同样的尺寸，否则同一份设计稿在两个实现里
 * 长得不一样。关键尺寸都写成「令牌 / 常量」，这里用测试守住它们的一致性。
 *
 * 运行：node --experimental-strip-types tests/layout-parity-test.mts
 */
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { applyNewline, inlineText } from '../ui-react/src/utils.ts';

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '..', '..');
const read = (p: string) => readFileSync(join(repo, p), 'utf8');

const css = read('Tauri2/ui-react/src/styles/app.css');
const tokens = read('Tauri2/ui-react/src/styles/tokens.css');
const store = read('Tauri2/ui-react/src/store.tsx');
const leftColTsx = read('Tauri2/ui-react/src/components/LeftColumn.tsx');
const cardRs = read('GPUI/crates/app-gpui/src/components/card.rs');
const switchRs = read('GPUI/crates/app-gpui/src/components/switch.rs');
const selectRs = read('GPUI/crates/app-gpui/src/components/select.rs');
const sidebarRs = read('GPUI/crates/app-gpui/src/views/sidebar.rs');
const leftColRs = read('GPUI/crates/app-gpui/src/views/left_column.rs');
const settingsRs = read('GPUI/crates/app-gpui/src/views/settings_page.rs');
const inputsRs = read('GPUI/crates/app-gpui/src/views/inputs.rs');
const paneRs = read('Core/src/types.rs');
const typesTs = read('Tauri2/ui-react/src/types.ts');

/** 取某个选择器规则块的内容（只认真正是规则头的那个匹配）。 */
function block(text: string, selector: string): string {
  let idx = -1;
  let from = 0;
  while (idx < 0) {
    const i = text.indexOf(selector, from);
    if (i < 0) break;
    // 后面紧跟「{」才是规则头，避免 `.sess` 命中 `.sess-list`
    if (text.slice(i + selector.length).trimStart().startsWith('{')) {
      idx = i;
      break;
    }
    from = i + selector.length;
  }
  assert.ok(idx >= 0, `找不到规则：${selector}`);
  const open = text.indexOf('{', idx);
  const close = text.indexOf('}', open);
  assert.ok(open > 0 && close > open, `规则不完整：${selector}`);
  return text.slice(open + 1, close);
}

/** 取规则块里的某个属性值。 */
function decl(text: string, prop: string): string {
  const m = text.match(new RegExp(`(?:^|;)\\s*${prop}\\s*:\\s*([^;]+)`));
  assert.ok(m, `找不到属性：${prop}`);
  return m[1].trim();
}

/** 取 CSS 变量的值。 */
function cssVar(text: string, name: string): string {
  const m = text.match(new RegExp(`${name}\\s*:\\s*([^;]+);`));
  assert.ok(m, `找不到变量：${name}`);
  return m[1].trim();
}

/** 取 Rust 常量的数值。 */
function rustConst(text: string, name: string): number {
  const m = text.match(new RegExp(`const\\s+${name}\\s*:\\s*f32\\s*=\\s*([0-9.]+)`));
  assert.ok(m, `找不到常量：${name}`);
  return Number(m[1]);
}

/** 把 "8px" / "8" 变成 8。 */
const px = (v: string) => Number.parseFloat(v);

/** 截取两段标记之间的源码（只看某一个组件 / 函数内部）。 */
function between(text: string, from: string, to: string): string {
  const a = text.indexOf(from);
  assert.ok(a >= 0, `找不到起点：${from}`);
  const b = text.indexOf(to, a);
  assert.ok(b > a, `找不到终点：${to}`);
  return text.slice(a, b);
}

let passed = 0;
function check(name: string, fn: () => void) {
  fn();
  passed++;
  console.log(`  ok  ${name}`);
}

check('卡片内边距：两端都是 8px', () => {
  assert.equal(cssVar(tokens, '--card-pad'), '8px');
  assert.equal(rustConst(cardRs, 'CARD_PADDING'), 8);
});

check('卡片内边距：两端都走自己的令牌', () => {
  assert.equal(decl(block(css, '.card, .side'), 'padding'), 'var(--card-pad)');
  assert.ok(cardRs.includes('px(CARD_PADDING)'), 'GPUI 卡片没用 CARD_PADDING');
});

check('卡片行距：两端都跟随 row-gap', () => {
  assert.equal(decl(block(css, '.card, .side'), 'gap'), 'var(--row-gap)');
  assert.ok(cardRs.includes('theme.metrics.row_gap'), 'GPUI 卡片没用 metrics.row_gap');
});

check('同区卡片间距：两端都跟随分栏间距', () => {
  assert.equal(
    decl(block(css, '.layout > .left > .page'), 'gap'),
    'var(--gap-pane)',
  );
  assert.ok(
    leftColRs.includes('metrics.pane_gap'),
    'GPUI 左栏卡片间距没跟随 pane_gap',
  );
});

check('会话行高：两端都是 30px', () => {
  assert.equal(decl(block(css, '.sess'), 'height'), '30px');
  assert.equal(rustConst(sidebarRs, 'ROW_H'), 30);
});

check('列表行距：两端都是 2px', () => {
  assert.equal(decl(block(css, '.sess-list'), 'gap'), '2px');
  assert.equal(rustConst(sidebarRs, 'LIST_GAP'), 2);
});

check('侧栏列表不带内边距；底部与分隔线之间留 8px 上边距', () => {
  assert.equal(decl(block(css, '.sess-list'), 'padding'), '0');
  assert.equal(decl(block(css, '.side-bottom'), 'padding'), '8px 0 0');
  assert.equal(decl(block(css, '.side-bottom'), 'gap'), '2px');
});

check('右栏卡片：内容区不再自带内边距', () => {
  assert.equal(decl(block(css, '.rbody'), 'padding'), '0');
  // 头部并入标准卡片头后，旧的 .rhead 规则应整条消失
  assert.ok(!css.includes('.rhead {'), '右栏仍在用 .rhead 的独立内边距');
});

check('卡片描边：关闭时两端都保留 1px 占位', () => {
  assert.ok(store.includes('1px solid transparent'), 'Tauri2 描边关闭时没保留 1px');
  assert.ok(cardRs.includes('border_1()'), 'GPUI 卡片没固定 1px 描边');
  assert.ok(
    cardRs.includes('Hsla::transparent_black()'),
    'GPUI 描边关闭时不是透明边框',
  );
});

check('左栏发送卡：两端都撑满剩余高度', () => {
  assert.ok(css.includes('.card.grow { flex: 1; }'), 'Tauri2 缺 .card.grow 规则');
  assert.ok(leftColTsx.includes('className="card grow"'), 'Tauri2 发送卡没走 .grow');
  const sendCard = leftColRs.slice(leftColRs.indexOf('fn send_card'));
  // 先去掉行注释，免得注释行挡在 Card::new() 与 .grow() 之间
  const sendCode = sendCard.replace(/^\s*\/\/.*$/gm, '');
  assert.ok(
    /Card::new\(\)\s*\.grow\(\)/.test(sendCode),
    'GPUI 发送卡没有 .grow()',
  );
});

check('面板与卡片分清：日志区不是卡片', () => {
  // .logs 有卡片外观但不参与卡片内边距，两端一致（GPUI 的日志本体同样自带外观）
  assert.equal(decl(block(css, '.logs'), 'padding'), '8px');
  assert.ok(css.includes('.card, .side {'), '卡片规则应同时覆盖 .card 与 .side');
});

check('开关右对齐：CSS 用两端对齐把开关推到行尾', () => {
  assert.equal(decl(block(css, '.sw.end'), 'justify-content'), 'space-between');
  // 标签回到自然宽度，否则定宽标签会把开关顶偏
  assert.equal(decl(block(css, '.sw.end .lbl'), 'width'), 'auto');
});

check('开关右对齐：GPUI 用 w_full + justify_between', () => {
  assert.ok(switchRs.includes('pub fn switch_row_cfg_end('), 'GPUI 缺 switch_row_cfg_end');
  assert.ok(
    /w_full\(\)\s*\.justify_between\(\)/.test(switchRs),
    'GPUI 的右对齐变体不是「占满整行 + 两端对齐」',
  );
});

check('左栏三张卡：两端的开关都右对齐到所在栏的右边缘', () => {
  const cards: Array<[string, string, string]> = [
    [
      '连接卡',
      between(leftColTsx, 'export function ConnCard()', 'export function RecvCard()'),
      between(leftColRs, 'fn conn_card(', 'fn recv_card('),
    ],
    [
      '接收卡',
      between(leftColTsx, 'export function RecvCard()', 'export function SendCard()'),
      between(leftColRs, 'fn recv_card(', 'fn send_card('),
    ],
    [
      '发送卡',
      between(leftColTsx, 'export function SendCard()', 'const ACCENTS'),
      between(leftColRs, 'fn send_card(', '/// 端口数字校验'),
    ],
  ];
  for (const [name, tsx, rs] of cards) {
    const total = (tsx.match(/<Switch\b/g) ?? []).length;
    const aligned = (tsx.match(/align="end"/g) ?? []).length;
    assert.ok(total > 0, `Tauri2 ${name}里没有开关`);
    assert.equal(aligned, total, `Tauri2 ${name}里有开关没右对齐`);
    // 右对齐变体有两个：普通版与带前置附加按钮的版（自定义断帧那行）
    const rsTotal = (rs.match(/switch_row_cfg_end(_extra)?\(/g) ?? []).length;

    assert.ok(rsTotal > 0, `GPUI ${name}里没有开关`);
    assert.equal(
      rsTotal,
      total,
      `GPUI ${name}的开关数量与 Tauri2 不一致（或没用右对齐变体）`,
    );
    assert.ok(
      !/switch_row_cfg\(/.test(rs),
      `GPUI ${name}里还有没右对齐的开关（switch_row_cfg）`,
    );
  }
});

check('左栏三张卡：开关不再靠标签定宽排布', () => {
  // 定宽标签会把开关顶偏，右对齐后不再需要
  assert.ok(!/\bSW_LBL\b/.test(leftColTsx), 'Tauri2 左栏还留着开关标签定宽');
  assert.ok(!/\bSEND_SW_LBL\b/.test(leftColTsx), 'Tauri2 发送卡还留着开关标签定宽');
  assert.ok(!leftColRs.includes('switch_label_width'), 'GPUI 左栏还留着开关标签定宽');
});

check('设置页的开关：仍是「标签在左、开关紧跟其后」', () => {
  assert.ok(settingsRs.includes('switch_row_cfg('), 'GPUI 设置页的开关不见了');
  assert.ok(
    !settingsRs.includes('switch_row_cfg_end('),
    'GPUI 设置页的开关被误改成右对齐',
  );
  assert.ok(css.includes('.sw-grid {'), 'Tauri2 设置页的开关组规则不见了');
});

check('各栏最小宽度：TS 常量 / CSS 变量 / Rust 常量三者一致', () => {
  const pairs: Array<[string, string, string]> = [
    ['侧栏', 'sideMin', 'SIDE_MIN'],
    ['配置栏', 'leftMin', 'LEFT_MIN'],
    ['中间栏', 'midMin', 'MID_MIN'],
    ['右栏', 'rightMin', 'RIGHT_MIN'],
  ];
  for (const [name, tsKey, rsKey] of pairs) {
    const m = typesTs.match(new RegExp(`${tsKey}:\\s*(\\d+)`));
    assert.ok(m, `Tauri2 找不到 ${tsKey}`);
    const tsVal = Number(m[1]);
    const r = paneRs.match(new RegExp(`pub const ${rsKey}: f32 = ([0-9.]+)`));
    assert.ok(r, `GPUI 找不到 ${rsKey}`);
    assert.equal(Number(r[1]), tsVal, `两端 ${name} 最小宽度不一致`);
    // CSS 里的 --xxx-min 也要跟上（拖动之外还有一道布局兜底）
    const varName = `--${tsKey.replace('Min', '-min').toLowerCase()}`;
    assert.equal(cssVar(tokens, varName), `${tsVal}px`, `${varName} 与常量不一致`);
  }
});

check('配置栏最小宽度：两端都是 270px', () => {
  assert.ok(typesTs.includes('leftMin: 270'), 'Tauri2 配置栏最小宽度不是 270');
  assert.ok(paneRs.includes('LEFT_MIN: f32 = 270.0'), 'GPUI 配置栏最小宽度不是 270');
  assert.equal(cssVar(tokens, '--left-min'), '270px');
});

check('编码下拉：两端的显示名与顺序一致（ASCII / UTF8 / GBK / BIG5）', () => {
  // 显示名是 UTF8，但存进配置的仍然是 utf-8（这条断言同时盯住两者）
  assert.ok(
    leftColTsx.includes("{ value: 'utf-8', label: 'UTF8' }"),
    'Tauri2 编码下拉没有用 UTF8',
  );
  assert.ok(
    inputsRs.includes('SelectOption::new("utf-8", "UTF8")'),
    'GPUI 编码下拉没有用 UTF8',
  );
  assert.ok(
    leftColTsx.includes("{ value: 'big5', label: 'BIG5' }"),
    'Tauri2 编码下拉没有 BIG5',
  );
  assert.ok(
    inputsRs.includes('SelectOption::new("big5", "BIG5")'),
    'GPUI 编码下拉没有 BIG5',
  );
  // 顺序：ASCII → UTF8 → GBK → BIG5
  const tsxOrder = ['ascii', 'utf-8', 'gbk', 'big5'].map((v) =>
    leftColTsx.indexOf(`{ value: '${v}'`),
  );
  const rsOrder = ['ascii', 'utf-8', 'gbk', 'big5'].map((v) =>
    inputsRs.indexOf(`SelectOption::new("${v}"`),
  );
  assert.ok(
    tsxOrder.every((v, i) => v >= 0 && (i === 0 || v > tsxOrder[i - 1])),
    'Tauri2 编码下拉顺序不是 ASCII / UTF8 / GBK / BIG5',
  );
  assert.ok(
    rsOrder.every((v, i) => v >= 0 && (i === 0 || v > rsOrder[i - 1])),
    'GPUI 编码下拉顺序不是 ASCII / UTF8 / GBK / BIG5',
  );
});

check('发送卡：换行符（\\r / \\n / \\r\\n）在左、结尾（无 / \\r / \\n / \\r\\n）在右，两端一致', () => {
  const tsx = between(leftColTsx, 'export function SendCard()', 'const ACCENTS');
  const rs = between(leftColRs, 'fn send_card(', '/// 端口数字校验');
  assert.ok(tsx.includes('>结尾<'), 'Tauri2 发送卡没有「结尾」');
  assert.ok(rs.includes('field_row("结尾"'), 'GPUI 发送卡没有「结尾」');
  assert.ok(!tsx.includes('>追加结尾<'), 'Tauri2 发送卡还留着「追加结尾」');
  assert.ok(!rs.includes('field_row("追加结尾"'), 'GPUI 发送卡还留着「追加结尾」');
  assert.ok(tsx.includes('>换行符<'), 'Tauri2 发送卡没有「换行符」');
  assert.ok(rs.includes('field_row("换行符"'), 'GPUI 发送卡没有「换行符」');
  // 左右顺序：换行符在左、结尾在右
  assert.ok(tsx.indexOf('>换行符<') < tsx.indexOf('>结尾<'), 'Tauri2 不是换行符在左、结尾在右');
  assert.ok(
    rs.indexOf('field_row("换行符"') < rs.indexOf('field_row("结尾"'),
    'GPUI 不是换行符在左、结尾在右',
  );
  assert.ok(tsx.includes('set({ newline: v })'), 'Tauri2 没有写回 newline');
  assert.ok(rs.includes('inputs.newline'), 'GPUI 没有接上换行符下拉');
  // 候选顺序：结尾 无 → \r → \n → \r\n；换行符 \r → \n → \r\n
  const eolTsx = ['{ value: \'\', label: \'无\' }', "{ value: '\\\\r', label: '\\\\r' }", "{ value: '\\\\n', label: '\\\\n' }", "{ value: '\\\\r\\\\n', label: '\\\\r\\\\n' }"].map((s) => leftColTsx.indexOf(s));
  assert.ok(
    eolTsx.every((v, i) => v >= 0 && (i === 0 || v > eolTsx[i - 1])),
    'Tauri2 结尾候选顺序不对',
  );
  const eolRs = ['SelectOption::new("", "无")', 'SelectOption::new("\\\\r", "\\\\r")', 'SelectOption::new("\\\\n", "\\\\n")', 'SelectOption::new("\\\\r\\\\n", "\\\\r\\\\n")'].map((s) => inputsRs.indexOf(s));
  assert.ok(
    eolRs.every((v, i) => v >= 0 && (i === 0 || v > eolRs[i - 1])),
    'GPUI 结尾候选顺序不对',
  );
  // 发送时按换行符转换文本里的换行：换行符随条目走（Tauri2 与 GPUI 都在共享 core 的 hex 工具上完成）
  const tauriConn = read('Tauri2/src-tauri/src/conn.rs');
  assert.ok(
    tauriConn.includes('hex::apply_newline(&item.text, &item.newline)'),
    'Tauri2 发送没有按条目自己的换行符转换',
  );
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');
  assert.ok(
    modelRs.includes('util::apply_newline(&item.text, &item.newline)'),
    'GPUI 发送没有按条目自己的换行符转换',
  );
});

check('发送卡：独立发送编码（使用接收编码开关 + 编码下拉）两端一致', () => {
  const tsx = between(leftColTsx, 'export function SendCard()', 'const ACCENTS');
  const rs = between(leftColRs, 'fn send_card(', '/// 端口数字校验');
  assert.ok(tsx.includes('label="使用接收编码"'), 'Tauri2 发送卡没有「使用接收编码」开关');
  assert.ok(rs.includes('"使用接收编码"'), 'GPUI 发送卡没有「使用接收编码」开关');
  assert.ok(tsx.includes('useRecvEncoding'), 'Tauri2 发送卡没有写回 useRecvEncoding');
  assert.ok(rs.includes('use_recv_encoding'), 'GPUI 发送卡没有写回 use_recv_encoding');
  // 开关开启时发送编码不生效：两端都要把下拉置灰
  assert.ok(
    tsx.includes('disabled={s.useRecvEncoding}'),
    'Tauri2 发送编码下拉没有随开关置灰',
  );
  assert.ok(
    rs.includes('send_enc_locked'),
    'GPUI 发送编码下拉没有随开关置灰',
  );
  // 发送时按开关选择编码：编码随条目走（Tauri2 与 GPUI 共用同样的判断顺序）
  const tauriConn = read('Tauri2/src-tauri/src/conn.rs');
  assert.ok(
    tauriConn.includes('if item.use_recv_encoding {'),
    'Tauri2 发送没有用条目自己的编码开关',
  );
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');
  assert.ok(
    modelRs.includes('if item.use_recv_encoding {'),
    'GPUI 发送没有用条目自己的编码开关',
  );
  assert.ok(modelRs.includes('&item.encoding'), 'GPUI 发送没有用条目自己的编码');
  // 草稿仍按发送卡的设置构造条目
  assert.ok(
    modelRs.includes('use_recv_encoding: s.send.use_recv_encoding'),
    'GPUI 草稿没有沿用发送卡设置',
  );
});

check('发送卡：定时发送与间隔同行、自动重连在最后一行，间隔单位为秒且可小数，两端一致', () => {
  const tsx = between(leftColTsx, 'export function SendCard()', 'const ACCENTS');
  const rs = between(leftColRs, 'fn send_card(', '/// 端口数字校验');
  assert.ok(tsx.includes('label="自动重连"'), 'Tauri2 发送卡没有「自动重连」开关');
  assert.ok(rs.includes('"自动重连"'), 'GPUI 发送卡没有「自动重连」开关');
  assert.ok(tsx.includes('set({ autoReconnect: v })'), 'Tauri2 没有写回 autoReconnect');
  assert.ok(rs.includes('s.auto_reconnect = v'), 'GPUI 没有写回 auto_reconnect');
  // 两个间隔标签都叫「间隔」，单位是秒
  assert.ok(!tsx.includes('>循环间隔<'), 'Tauri2 还留着「循环间隔」标签');
  assert.ok(!rs.includes('"循环间隔"'), 'GPUI 还留着「循环间隔」标签');
  assert.ok(!tsx.includes('>重连间隔<'), 'Tauri2 还留着「重连间隔」标签');
  assert.ok(!rs.includes('"重连间隔"'), 'GPUI 还留着「重连间隔」标签');
  assert.ok(tsx.includes('>间隔<'), 'Tauri2 发送卡没有「间隔」标签');
  assert.ok(rs.includes('"间隔"'), 'GPUI 发送卡没有「间隔」标签');
  assert.ok(tsx.includes('unit="s"'), 'Tauri2 间隔单位不是秒');
  assert.ok(rs.includes('Some("s")'), 'GPUI 间隔单位不是秒');
  // 允许小数：Tauri2 走 decimals，GPUI 走秒数输入状态
  assert.ok(tsx.includes('decimals={3}'), 'Tauri2 间隔不允许小数');
  assert.ok(inputsRs.includes('fn seconds_state'), 'GPUI 没有秒数输入状态');
  // 定时发送与它的间隔同一行：开关排在它的间隔之前，自动重连排在后面
  assert.ok(
    rs.indexOf('"send-timer"') < rs.indexOf('number_field("间隔"'),
    'GPUI 定时发送没有和间隔放在同一行',
  );
  assert.ok(
    tsx.indexOf('label="定时发送"') < tsx.indexOf('>间隔<'),
    'Tauri2 定时发送没有和间隔放在同一行',
  );
  // 自动重连在最后一行：排在定时发送之后
  assert.ok(
    tsx.indexOf('label="自动重连"') > tsx.indexOf('label="定时发送"'),
    'Tauri2 自动重连不在定时发送之后',
  );
  assert.ok(rs.indexOf('"自动重连"') > rs.indexOf('"定时发送"'), 'GPUI 自动重连不在定时发送之后');
  // 说明文字全部进 tooltip：发送卡里不再有灰色说明行
  assert.ok(!tsx.includes('className="hint"'), 'Tauri2 发送卡还留着灰色说明文字');
  assert.ok(!rs.includes('.child(hint('), 'GPUI 发送卡还留着灰色说明文字');
  // 断开后按间隔重连：两端都要有重连同步入口
  assert.ok(store.includes('syncReconnects'), 'Tauri2 没有重连同步');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');
  assert.ok(modelRs.includes('sync_reconnects'), 'GPUI 没有重连同步');
});

check('串口描述：两端共用 Core 的友好名称查询实现', () => {
  const corePorts = read('Core/src/win_ports.rs');
  // 友好名称里带口名，显示前要去掉尾部「 (COMx)」，否则会重复
  assert.ok(
    corePorts.includes('fn strip_port_suffix'),
    '缺少去掉尾部「 (COMx)」的处理',
  );
  // 两端不再各存一份：Tauri 壳直接依赖 Core，不应再保留 win_ports.rs
  assert.ok(
    !existsSync('Tauri2/src-tauri/src/win_ports.rs'),
    'Tauri2 还留着重复的 win_ports.rs',
  );
});

check('串口下拉：口名单独显示，友好名作为灰色说明跟在后面', () => {
  const uiTsx = read('Tauri2/ui-react/src/components/ui.tsx');
  // Tauri2：主文本放在 ItemText 里（Radix 只把它复制进触发框），灰色说明放在外面
  assert.ok(
    uiTsx.includes('<SelectPrimitive.ItemText>{o.label}</SelectPrimitive.ItemText>'),
    'Tauri2 下拉项的主文本不在 ItemText 里',
  );
  assert.ok(uiTsx.includes('opt-sub'), 'Tauri2 下拉项没有灰色说明');
  assert.ok(css.includes('.select-item .opt-sub'), 'Tauri2 的灰色说明没有样式');
  // GPUI：选项带 desc，触发框只显示 label
  assert.ok(
    selectRs.includes('pub desc: Option<SharedString>'),
    'GPUI 的下拉选项没有灰色说明字段',
  );
  assert.ok(
    inputsRs.includes('SelectOption::new(p.name.clone(), p.name.clone()).desc('),
    'GPUI 的串口选项没有用「口名 + 灰色说明」',
  );
});

check('接收卡：四行排布，前三行左右成对，自定义断帧独占整行', () => {
  // Tauri2：三行成对 + 一行整行（只看接收卡，发送卡也复用了 .recv-row）
  const recvCard = between(leftColTsx, 'export function RecvCard()', 'export function SendCard()');
  const paired = (recvCard.match(/className="recv-row"/g) ?? []).length;
  const wide = (recvCard.match(/className="recv-row full"/g) ?? []).length;
  assert.equal(paired, 3, 'Tauri2 接收卡不是三行左右成对');
  assert.equal(wide, 1, 'Tauri2 接收卡没有「自定义断帧独占整行」');
  assert.ok(css.includes('.recv-rows'), 'Tauri2 缺 .recv-rows 规则');
  assert.ok(css.includes('.recv-row.full'), 'Tauri2 缺「独占整行」的规则');
  assert.ok(!css.includes('.recv-grid'), 'Tauri2 仍在用旧的 .recv-grid 两栏布局');
  // GPUI：同样的四行
  assert.ok(leftColRs.includes('recv_pair_row'), 'GPUI 缺「左右成对」的行');
  assert.ok(leftColRs.includes('recv_wide_row'), 'GPUI 缺「独占整行」的行');
});

check('自定义断帧：开关前有铅笔按钮，配置收在弹窗里', () => {
  const uiTsx = read('Tauri2/ui-react/src/components/ui.tsx');
  const windowRs = read('GPUI/crates/app-gpui/src/window.rs');
  // Tauri2：Switch 支持前置附加按钮，配置用通用表单弹窗
  assert.ok(uiTsx.includes('extra?: ReactNode'), 'Tauri2 的 Switch 不支持前置附加按钮');
  assert.ok(uiTsx.includes('sw-extra'), 'Tauri2 的 Switch 没有 sw-extra 插槽');
  assert.ok(css.includes('.sw.end .sw-extra'), 'Tauri2 的附加按钮没有跟开关一起靠行右端');
  assert.ok(uiTsx.includes('export function FormDialog'), 'Tauri2 缺通用表单弹窗');
  assert.ok(leftColTsx.includes('<CustomFramingDialog'), 'Tauri2 接收卡没有挂自定义断帧弹窗');
  assert.ok(leftColTsx.includes('title="编辑自定义断帧配置"'), 'Tauri2 自定义断帧那行没有铅笔按钮');
  // 三项配置不再留在接收卡正文里
  const cardBody = leftColTsx.slice(leftColTsx.indexOf('export function RecvCard'));
  const dialogStart = cardBody.indexOf('function CustomFramingDialog');
  assert.ok(dialogStart > 0, 'Tauri2 缺自定义断帧弹窗组件');
  const inline = cardBody.slice(0, dialogStart);
  assert.ok(
    !inline.includes('r.frameRules.custom.startHex') &&
      !inline.includes('r.frameRules.custom.endHex') &&
      !inline.includes('r.frameRules.custom.include'),
    'Tauri2 接收卡正文里还留着自定义断帧的配置项',
  );
  // GPUI：同样的按钮与弹窗
  assert.ok(switchRs.includes('switch_row_cfg_end_extra'), 'GPUI 缺「带附加按钮的右对齐开关」');

  assert.ok(leftColRs.includes('recv-custom-edit'), 'GPUI 自定义断帧那行没有铅笔按钮');
  assert.ok(leftColRs.includes('icons::pencil'), 'GPUI 的铅笔按钮没有用铅笔图标');
  assert.ok(windowRs.includes('render_custom_framing_dialog'), 'GPUI 缺自定义断帧弹窗');
  assert.ok(windowRs.includes('framing-include'), 'GPUI 的弹窗里没有边界字节选项');
  const gpuiCard = leftColRs.slice(leftColRs.indexOf('fn recv_card'));
  assert.ok(
    !gpuiCard.includes('inputs.custom_start') &&
      !gpuiCard.includes('inputs.custom_end') &&
      !gpuiCard.includes('include_chips'),
    'GPUI 接收卡正文里还留着自定义断帧的配置项',
  );
});

check('右栏：发送预设 / 历史发送两张卡各自填满所在格的高度', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const layoutRs = read('GPUI/crates/app-gpui/src/layout.rs');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');

  // Tauri2：两张卡都是右栏的 flex 项（按比例分高度），内容区再吃掉卡内剩余高度
  assert.ok(rightTsx.includes('style={{ flex: ratio, minHeight: PANE.presetMinH }}'), 'Tauri2 预设卡没有按比例占高');
  assert.ok(rightTsx.includes('style={{ flex: 1 - ratio, minHeight: PANE.presetMinH }}'), 'Tauri2 历史卡没有按比例占高');
  assert.ok(css.includes('.rbody { padding: 0; display: flex; flex-direction: column; gap: 8px; min-height: 0; flex: 1; }'), 'Tauri2 卡内内容区没有填满');

  // GPUI：外层格子必须是 flex 列（div 默认 block，卡片的 flex_1 在块布局下不生效）
  for (const id of ['pane-preset', 'pane-history']) {
    const start = layoutRs.indexOf(`"${id}"`);
    const wrapper = layoutRs.slice(start, layoutRs.indexOf('.child(', start));
    assert.ok(wrapper.includes('.flex()') && wrapper.includes('.flex_col()'), `GPUI ${id} 不是 flex 列，卡片填不满`);
  }
  assert.ok(rightRs.includes('Card::new()'), 'GPUI 右栏没有用 Card');
  const presets = rightRs.slice(rightRs.indexOf('pub fn render_presets'));
  const history = rightRs.slice(rightRs.indexOf('fn render_history'));
  assert.ok(/Card::new\(\)\s*\.grow\(\)/.test(presets), 'GPUI 预设卡没有 .grow()');
  assert.ok(/Card::new\(\)\s*\.grow\(\)/.test(history), 'GPUI 历史卡没有 .grow()');
});

check('右栏预设卡：新增预设收进弹窗，卡片右上角只留「新增」图标按钮，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const shellRs = read('GPUI/crates/app-gpui/src/window.rs');

  // Tauri2：图标按钮 + 弹窗表单
  assert.ok(
    rightTsx.includes('<IconButton icon={<AddIcon />} title="新增预设"'),
    'Tauri2 预设卡右上角不是「新增」图标按钮',
  );
  assert.ok(!rightTsx.includes('＋ 新增预设'), 'Tauri2 还留着「＋ 新增预设」文字按钮');
  assert.ok(rightTsx.includes('<FormDialog'), 'Tauri2 新增预设没有收进弹窗');
  assert.ok(!rightTsx.includes('{formOpen && ('), 'Tauri2 预设卡正文还留着内联表单');

  // GPUI：图标按钮 + 弹窗表单
  assert.ok(rightRs.includes('widgets::icon_button('), 'GPUI 预设卡没有图标按钮');
  assert.ok(rightRs.includes('crate::icons::add('), 'GPUI 新增按钮没有用「新增」图标');
  assert.ok(rightRs.includes('.hint("新增预设")'), 'GPUI 新增按钮没有悬浮提示');
  assert.ok(!rightRs.includes('＋ 新增预设'), 'GPUI 还留着「＋ 新增预设」文字按钮');
  assert.ok(rightRs.includes('pub fn preset_dialog'), 'GPUI 新增预设没有收进弹窗');
  // 预设卡头包了一层 flex 行容器，标题行必须 flex_1 撑满，否则按钮会紧挨标题而不是靠右
  assert.ok(
    /let header = div\(\)\s*\.flex\(\)\s*\.flex_1\(\)\s*\.items_center\(\)\s*\.justify_between\(\)/.test(rightRs),
    'GPUI 预设卡标题行没有撑满卡片宽度，「新增预设」按钮没有靠右对齐',
  );
  assert.ok(
    shellRs.includes('right_panel::preset_dialog'),
    'GPUI 外壳没有渲染新增预设弹窗',
  );
});

check('预设条目：左勾选框 + 两行（HEX/TEXT + 一行内容 / 一排图标按钮），铅笔进编辑弹窗，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const iconsTsx = read('Tauri2/ui-react/src/components/icons.tsx');
  const iconsRs = read('GPUI/crates/app-gpui/src/icons.rs');

  // Tauri2：两行结构 + 图标按钮 + 编辑弹窗
  assert.ok(rightTsx.includes('className="preset-body"'), 'Tauri2 预设条目没有两行结构');
  assert.ok(rightTsx.includes('className="preset-line"'), 'Tauri2 预设条目没有第一行');
  assert.ok(rightTsx.includes('className="preset-actions"'), 'Tauri2 预设条目没有按钮行');
  for (const icon of ['FillIcon', 'SendIcon', 'RepeatIcon', 'EditIcon', 'DeleteIcon']) {
    assert.ok(rightTsx.includes(`<${icon} />`), `Tauri2 预设条目没有 ${icon}`);
    assert.ok(iconsTsx.includes(`export function ${icon}`), `Tauri2 图标库缺 ${icon}`);
  }
  assert.ok(rightTsx.includes('onEdit={() => openEdit(p)}'), 'Tauri2 预设条目没有接上编辑');
  assert.ok(rightTsx.includes('updatePreset(editing.id, value)'), 'Tauri2 编辑没有保存');
  assert.ok(rightTsx.includes("title={editing ? '编辑' : '新增预设'}"), 'Tauri2 弹窗标题没有区分新增/编辑');
  assert.ok(css.includes('.preset-text {'), 'Tauri2 缺 .preset-text 样式');
  assert.ok(
    /text-overflow:\s*ellipsis/.test(block(css, '.preset-text')),
    'Tauri2 预设内容没有超出省略',
  );

  // GPUI：同样的两行结构 + 图标按钮 + 编辑弹窗
  for (const icon of ['fill', 'send', 'repeat', 'pencil', 'delete']) {
    assert.ok(rightRs.includes(`crate::icons::${icon}(`), `GPUI 预设条目没有 icons::${icon}`);
    assert.ok(iconsRs.includes(`pub fn ${icon}(`), `GPUI 图标库缺 ${icon}`);
  }
  assert.ok(rightRs.includes('{row_key}-text'), 'GPUI 预设条目没有内容行');
  assert.ok(rightRs.includes('open_preset_edit'), 'GPUI 预设条目没有接上编辑');
  assert.ok(rightRs.includes('m.save_preset('), 'GPUI 编辑没有保存');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');
  assert.ok(modelRs.includes('pub fn open_preset_edit'), 'GPUI 模型缺 open_preset_edit');
  assert.ok(modelRs.includes('pub fn save_preset'), 'GPUI 模型缺 save_preset');
  assert.ok(rightRs.includes('.text_ellipsis()'), 'GPUI 预设内容没有超出省略');
});

check('预设 / 历史条目共用同一套两行图标布局，历史带编辑与删除，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');

  // Tauri2：历史也走 ItemRow，勾选框只在预设里出现
  assert.ok(rightTsx.includes('function ItemRow('), 'Tauri2 没有共用的条目行组件');
  assert.ok(rightTsx.includes('kind="history"'), 'Tauri2 历史条目没有走共用行组件');
  assert.ok(rightTsx.includes("{kind === 'preset' && ("), 'Tauri2 勾选框没有限定在预设里');
  assert.ok(rightTsx.includes('onEdit={() => openEdit(h)}'), 'Tauri2 历史条目没有接上编辑');
  assert.ok(
    rightTsx.includes("onDelete={() => setDeleting({ kind: 'history'"),
    'Tauri2 历史条目没有接上删除',
  );
  assert.ok(rightTsx.includes('updateHistory(editing.key, value)'), 'Tauri2 历史编辑没有保存');
  assert.ok(
    rightTsx.includes("title={deleting?.kind === 'history' ? '删除历史？' : '删除预设？'}"),
    'Tauri2 删除确认没有区分预设 / 历史',
  );

  // GPUI：同一套行渲染函数 + 两种行种类
  assert.ok(rightRs.includes('fn item_row('), 'GPUI 没有共用的条目行渲染');
  assert.ok(rightRs.includes('enum RowKind'), 'GPUI 没有条目种类');
  assert.ok(rightRs.includes('RowKind::History {'), 'GPUI 历史条目没有走共用行渲染');
  assert.ok(rightRs.includes('m.open_history_edit(key, cx)'), 'GPUI 历史条目没有接上编辑');
  assert.ok(
    rightRs.includes('m.request_remove_history(key, cx)'),
    'GPUI 历史条目没有接上删除',
  );
  assert.ok(modelRs.includes('pub fn open_history_edit'), 'GPUI 模型缺 open_history_edit');
  assert.ok(modelRs.includes('pub fn request_remove_history'), 'GPUI 模型缺 request_remove_history');
  assert.ok(modelRs.includes('pub fn remove_history_item'), 'GPUI 模型缺 remove_history_item');
  assert.ok(
    modelRs.includes('Self::DeleteHistoryItem { .. } => "删除历史？".into()'),
    'GPUI 删除历史确认标题与 Tauri2 不一致',
  );
  assert.ok(
    modelRs.includes('Self::DeleteHistoryItem { name, .. } => format!("确定删除历史「{name}」吗？")'),
    'GPUI 删除历史确认文案与 Tauri2 不一致',
  );
});

check('条目自带发送设置：字段、默认值迁移、发送与循环都以条目为准，两端一致', () => {
  const sessionTs = read('Tauri2/ui-react/src/session.ts');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');

  // 字段：两端条目都有这四项
  for (const f of ['useRecvEncoding', 'encoding', 'newline', 'loopMs']) {
    assert.ok(typesTs.includes(`${f}:`), `Tauri2 SendItem 缺 ${f}`);
  }
  for (const f of ['use_recv_encoding', 'encoding', 'newline', 'loop_ms']) {
    assert.ok(paneRs.includes(`pub ${f}:`), `GPUI SendItem 缺 ${f}`);
  }

  // 默认值：沿用接收编码 / utf-8 / \n / 1000ms
  const dts = sessionTs.slice(
    sessionTs.indexOf('export const DEFAULT_ITEM_SEND'),
    sessionTs.indexOf('export function normalizeSendItem'),
  );
  assert.ok(dts.includes('useRecvEncoding: true'), 'Tauri2 条目默认没有沿用接收编码');
  assert.ok(dts.includes("encoding: 'utf-8'"), 'Tauri2 条目默认编码不是 utf-8');
  assert.ok(dts.includes("newline: '\\\\n'"), 'Tauri2 条目默认换行符不是 \\n');
  assert.ok(dts.includes('loopMs: 1000'), 'Tauri2 条目默认间隔不是 1000ms');

  const drs = paneRs.slice(
    paneRs.indexOf('pub fn default_item_send_options'),
    paneRs.indexOf('impl Default for SendItem'),
  );
  assert.ok(drs.includes('true'), 'GPUI 条目默认没有沿用接收编码');
  assert.ok(drs.includes('"utf-8"'), 'GPUI 条目默认编码不是 utf-8');
  assert.ok(drs.includes('"\\\\n"'), 'GPUI 条目默认换行符不是 \\n');
  assert.ok(drs.includes('1000'), 'GPUI 条目默认间隔不是 1000ms');

  // 旧配置迁移：两端都要给缺失字段补默认值
  assert.ok(sessionTs.includes('normalizeSendItem'), 'Tauri2 缺旧配置迁移');
  assert.ok(
    sessionTs.includes('presets: (saved?.presets ?? []).map((p) => ({ ...normalizeSendItem(p) }))'),
    'Tauri2 预设没有走迁移',
  );
  assert.ok(
    sessionTs.includes(
      'history: (saved?.history ?? []).slice(0, HIST_LIMIT).map((h) => ({ ...normalizeSendItem(h) }))',
    ),
    'Tauri2 历史没有走迁移',
  );
  assert.ok(paneRs.includes('#[serde(rename_all = "camelCase", default)]'), 'GPUI 条目没有 serde default');

  // 循环用条目自己的间隔（下限 10ms）
  assert.ok(store.includes('Math.max(10, item.loopMs'), 'Tauri2 循环没有用条目间隔');
  assert.ok(modelRs.includes('item.loop_ms.max(10)'), 'GPUI 循环没有用条目间隔');

  // 写进历史时把条目的发送设置一起带上
  assert.ok(store.includes('useRecvEncoding: item.useRecvEncoding'), 'Tauri2 历史没有记录条目设置');
  assert.ok(
    modelRs.includes('use_recv_encoding: item.use_recv_encoding'),
    'GPUI 历史没有记录条目设置',
  );
});

check('条目弹窗：HEX / 使用接收编码 + 编码 / 换行符 + 结尾 / 间隔，不含定时发送，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const dlgTsx = between(rightTsx, '<FormDialog', '</FormDialog>');
  const dlgRs = between(rightRs, 'pub fn preset_dialog', 'pub fn submit_preset_form');

  for (const label of ['HEX 发送', '使用接收编码', '编码', '换行符', '结尾', '间隔']) {
    assert.ok(dlgTsx.includes(label), `Tauri2 条目弹窗没有「${label}」`);
    assert.ok(dlgRs.includes(`"${label}"`), `GPUI 条目弹窗没有「${label}」`);
  }
  assert.ok(!dlgTsx.includes('定时发送'), 'Tauri2 条目弹窗不该有「定时发送」');
  assert.ok(!dlgRs.includes('定时发送'), 'GPUI 条目弹窗不该有「定时发送」');

  // 「使用接收编码」开启时编码下拉置灰
  assert.ok(dlgTsx.includes('disabled={useRecvEncoding}'), 'Tauri2 条目编码下拉没有随开关置灰');
  assert.ok(dlgRs.includes('inputs.preset_enc_locked'), 'GPUI 条目编码下拉没有随开关置灰');

  // 弹窗标题：编辑态与新增态区分（历史条目也用同一个弹窗）
  assert.ok(rightTsx.includes("title={editing ? '编辑' : '新增预设'}"), 'Tauri2 弹窗标题不对');
  assert.ok(dlgRs.includes('"编辑"') && dlgRs.includes('"新增预设"'), 'GPUI 弹窗标题不对');
});

check('条目拖动：预设按落点实时换位，历史拖进预设卡是「移动」（新增预设并从历史删除），两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');
  const shellRs = read('GPUI/crates/app-gpui/src/window.rs');

  // Tauri2：指针拖动 + 4px 阈值 + 实时换位 + 历史移动
  assert.ok(rightTsx.includes('startRowDrag'), 'Tauri2 没有条目拖动入口');
  assert.ok(rightTsx.includes('< 4'), 'Tauri2 拖动阈值不是 4px');
  assert.ok(rightTsx.includes('reorderPresets(st.index, to)'), 'Tauri2 预设没有按落点实时换位');
  assert.ok(rightTsx.includes('moveHistoryToPreset(st.ref)'), 'Tauri2 历史没有拖进预设');
  assert.ok(
    store.includes('history: s.history.filter((h) => h.key !== key)'),
    'Tauri2 历史移动没有从历史删除',
  );
  assert.ok(rightTsx.includes("toast('已移动到发送预设')"), 'Tauri2 历史移动提示不对');
  assert.ok(store.includes('useRecvEncoding: src.useRecvEncoding'), 'Tauri2 历史移动没带上发送设置');

  // GPUI：模型入口 + 窗口级事件 + 按行 bounds 换算落点
  assert.ok(rightRs.includes('m.begin_item_drag('), 'GPUI 条目没有拖动起点');
  assert.ok(shellRs.includes('fn item_drag_events_canvas'), 'GPUI 没有条目拖动的窗口级事件');
  assert.ok(shellRs.includes('m.drag_item_to('), 'GPUI 拖动没有更新落点');
  assert.ok(shellRs.includes('m.end_item_drag('), 'GPUI 拖动没有结束入口');
  assert.ok(shellRs.includes('preset_row_bounds'), 'GPUI 没有按行 bounds 换算落点');
  assert.ok(shellRs.includes('preset_card_bounds'), 'GPUI 没有判断是否悬在预设卡上');
  assert.ok(modelRs.includes('pub fn reorder_presets'), 'GPUI 模型缺预设排序');
  assert.ok(modelRs.includes('pub fn move_history_to_preset'), 'GPUI 模型缺历史移动');
  assert.ok(
    modelRs.includes('s.history.retain(|x| x.key != key)'),
    'GPUI 历史移动没有从历史删除',
  );
  assert.ok(modelRs.includes('"已移动到发送预设"'), 'GPUI 历史移动提示不对');
  assert.ok(
    modelRs.includes('const SESSION_DRAG_THRESHOLD: f32 = 4.0'),
    'GPUI 拖动阈值不是 4px',
  );
  assert.ok(
    modelRs.includes('use_recv_encoding: h.use_recv_encoding'),
    'GPUI 历史移动没带上发送设置',
  );
});

check('条目首行：名称非空显示名称，否则显示内容；名称留空不再伪造，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const modelRs = read('GPUI/crates/app-gpui/src/model.rs');

  assert.ok(rightTsx.includes('function itemLabel('), 'Tauri2 没有首行文本规则');
  assert.ok(
    rightTsx.includes('name ||'),
    'Tauri2 没有「名称非空显示名称，否则显示内容」',
  );
  assert.ok(
    rightRs.includes('Some(n) if !n.is_empty() => n.to_string()'),
    'GPUI 名称非空时没有显示名称',
  );

  // 名称留空就留空：两端都不再用「内容前 16 个字符」伪造
  assert.ok(rightTsx.includes('name: name.trim() || undefined'), 'Tauri2 名称留空没有保持为空');
  assert.ok(!rightTsx.includes('text.trim().slice(0, 16)'), 'Tauri2 名称留空时还在伪造');
  assert.ok(
    modelRs.includes('let name = (!name.trim().is_empty()).then(|| name.trim().to_string());'),
    'GPUI 名称留空没有保持为空',
  );
  assert.ok(!modelRs.includes('text.chars().take(16)'), 'GPUI 名称留空时还在伪造');

  // 弹窗说明一致
  assert.ok(rightTsx.includes('名称留空时条目首行显示内容'), 'Tauri2 弹窗说明不对');
  assert.ok(rightRs.includes('名称留空时条目首行显示内容'), 'GPUI 弹窗说明不对');
});

check('右栏底部提示：只留计数，不再写「双击填充到发送窗口」，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');

  assert.ok(
    !rightTsx.includes('· 双击填充到发送窗口'),
    'Tauri2 右栏底部还留着双击提示（行上悬浮气泡不算）',
  );
  assert.ok(!rightRs.includes('· 双击填充到发送窗口'), 'GPUI 右栏底部还留着双击提示');
  assert.ok(
    rightTsx.includes('已勾选 {checkedCount} / {presets.length} 条'),
    'Tauri2 预设卡没有计数提示',
  );
  assert.ok(rightRs.includes('已勾选 {checked_count} / {total} 条'), 'GPUI 预设卡没有计数提示');
  assert.ok(rightTsx.includes('最近 {history.length} / 20 条'), 'Tauri2 历史卡没有计数提示');
  assert.ok(rightRs.includes('最近 {count} / 20 条'), 'GPUI 历史卡没有计数提示');
});

check('条目拖动：两端都有跟随指针的半透明悬浮卡片（原行淡化），两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const shellRs = read('GPUI/crates/app-gpui/src/window.rs');

  // Tauri2：固定定位的幽灵卡片 + 指针驱动
  assert.ok(rightTsx.includes('className="item-drag-ghost"'), 'Tauri2 没有拖动悬浮卡片');
  assert.ok(rightTsx.includes('setGhost('), 'Tauri2 悬浮卡片没有跟随指针');
  const ghostCss = block(css, '.item-drag-ghost');
  assert.equal(decl(ghostCss, 'position'), 'fixed', 'Tauri2 悬浮卡片不是固定定位');
  assert.equal(decl(ghostCss, 'pointer-events'), 'none', 'Tauri2 悬浮卡片会挡住指针');
  assert.equal(decl(ghostCss, 'opacity'), '0.92', 'Tauri2 悬浮卡片不是半透明');
  assert.equal(decl(ghostCss, 'height'), '30px', 'Tauri2 悬浮卡片高度与 GPUI 不一致');

  // GPUI：窗口级悬浮卡片 + 原行淡化
  assert.ok(shellRs.includes('fn render_item_drag_card'), 'GPUI 没有拖动悬浮卡片');
  assert.ok(shellRs.includes('.when_some(item_drag_card'), 'GPUI 外壳没有渲染拖动悬浮卡片');
  assert.ok(shellRs.includes('.opacity(0.92)'), 'GPUI 悬浮卡片不是半透明');
  assert.ok(shellRs.includes('.h(px(30.))'), 'GPUI 悬浮卡片高度不对');
  assert.ok(rightRs.includes('.opacity(0.45)'), 'GPUI 拖动中的原行没有淡化');
  // 悬浮卡片与行内共用同一条首行文本规则
  assert.ok(
    shellRs.includes('right_panel::item_first_line('),
    'GPUI 悬浮卡片没有复用首行文本规则',
  );
  assert.ok(rightRs.includes('pub fn item_first_line'), 'GPUI 缺共用的首行文本规则');
});

check('条目弹窗：配置三行都是左右两半（与左栏发送卡同一套分栏），HEX 发送与间隔同行，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const dlgTsx = between(rightTsx, '<FormDialog', '</FormDialog>');
  const dlgRs = between(rightRs, 'pub fn preset_dialog', 'pub fn submit_preset_form');

  // Tauri2：外层发送卡同款 .recv-row / .recv-cell，开关右对齐到本半
  assert.equal(
    dlgTsx.split('className="recv-row"').length - 1,
    3,
    'Tauri2 条目弹窗不是三行两半分栏',
  );
  assert.equal(dlgTsx.split('align="end"').length - 1, 2, 'Tauri2 条目弹窗的两个开关没有右对齐');
  const firstTsx = dlgTsx.indexOf('className="recv-row"');
  const secondTsx = dlgTsx.indexOf('className="recv-row"', firstTsx + 1);
  const firstRowTsx = dlgTsx.slice(firstTsx, secondTsx);
  assert.ok(
    firstRowTsx.includes('HEX 发送') && firstRowTsx.includes('间隔'),
    'Tauri2 第一行不是「HEX 发送 + 间隔」',
  );

  // GPUI：复用左栏发送卡的两半分栏，开关右对齐到本半
  assert.ok(
    rightRs.includes('use crate::views::left_column::recv_pair_row;'),
    'GPUI 条目弹窗没有复用发送卡的两半分栏',
  );
  assert.equal(dlgRs.split('recv_pair_row(').length - 1, 3, 'GPUI 条目弹窗不是三行两半分栏');
  assert.equal(
    dlgRs.split('switch_row_cfg_end(').length - 1,
    2,
    'GPUI 条目弹窗的两个开关没有右对齐',
  );
  const firstRs = dlgRs.indexOf('recv_pair_row(');
  const secondRs = dlgRs.indexOf('recv_pair_row(', firstRs + 1);
  const firstRowRs = dlgRs.slice(firstRs, secondRs);
  assert.ok(
    firstRowRs.includes('HEX 发送') && firstRowRs.includes('"间隔"'),
    'GPUI 第一行不是「HEX 发送 + 间隔」',
  );
});

check('条目弹窗：内容框在配置项下方、多行软换行、加高，Enter 只换行不提交，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const inputsRs = read('GPUI/crates/app-gpui/src/views/inputs.rs');
  const shellRs = read('GPUI/crates/app-gpui/src/window.rs');
  const dlgTsx = between(rightTsx, '<FormDialog', '</FormDialog>');
  const dlgRs = between(rightRs, 'pub fn preset_dialog', 'pub fn submit_preset_form');

  // Tauri2：多行文本框（默认软换行）+ 固定高度 + 排在三行配置之后
  assert.ok(dlgTsx.includes('<textarea'), 'Tauri2 内容框不是多行文本框');
  assert.ok(dlgTsx.includes('className="input preset-content"'), 'Tauri2 内容框没有自己的样式类');
  assert.ok(
    dlgTsx.indexOf('className="input preset-content"') > dlgTsx.lastIndexOf('className="recv-row"'),
    'Tauri2 内容框没有排在配置项下方',
  );
  assert.equal(
    decl(block(css, '.input.preset-content'), 'height'),
    '120px',
    'Tauri2 内容框高度不对',
  );
  assert.ok(!dlgTsx.includes('onKeyDown'), 'Tauri2 内容框还留着 Enter 提交');

  // GPUI：多行状态（默认软换行）+ 固定高度 + 排在三行配置之后
  assert.ok(
    inputsRs.includes('pub preset_text: Entity<TextareaState>'),
    'GPUI 内容框不是多行状态',
  );
  assert.ok(dlgRs.includes('mono_textarea(&inputs.preset_text'), 'GPUI 内容框没有用多行文本框');
  assert.ok(dlgRs.includes('div().h(px(120.))'), 'GPUI 内容框高度不对');
  assert.ok(
    dlgRs.indexOf('mono_textarea(&inputs.preset_text') > dlgRs.lastIndexOf('recv_pair_row('),
    'GPUI 内容框没有排在配置项下方',
  );
  assert.ok(
    !shellRs.includes('right_panel::submit_preset_form'),
    'GPUI 还留着内容框 Enter 提交（窗口层不该再订阅内容框）',
  );
});

check('条目首行：按这条的换行符转换后写成转义形式，卡片保持一行、超出省略，两端一致', () => {
  const rightTsx = read('Tauri2/ui-react/src/components/RightPanel.tsx');
  const rightRs = read('GPUI/crates/app-gpui/src/views/right_panel.rs');
  const utilsTs = read('Tauri2/ui-react/src/utils.ts');
  const utilRs = read('GPUI/crates/app-gpui/src/views/util.rs');

  // Tauri2：先按条目的换行符转换，再转义显示（行为直接验证）
  assert.ok(utilsTs.includes('export function inlineText'), 'Tauri2 缺转义函数');
  assert.ok(rightTsx.includes('return inlineText(raw);'), 'Tauri2 首行没有走转义');
  assert.ok(
    rightTsx.includes('applyNewline(item.text, item.newline)'),
    'Tauri2 预览没有按条目的换行符转换',
  );
  assert.equal(
    inlineText(applyNewline('dd\nh', '\\r')),
    'dd\\rh',
    'Tauri2 预览没有显示这条实际发送的换行',
  );
  assert.equal(inlineText('dd\nh\r\n'), 'dd\\nh\\r\\n', 'Tauri2 换行没有写成转义形式');
  assert.equal(inlineText('a\tb'), 'a\\tb', 'Tauri2 制表符没有写成转义形式');
  assert.equal(inlineText('dd\\r\\n'), 'dd\\r\\n', 'Tauri2 把已经写成转义的结尾二次转义了');
  assert.ok(!inlineText('a\nb').includes('\n'), 'Tauri2 转义后还留着真实换行');
  const presetText = block(css, '.preset-text');
  assert.equal(decl(presetText, 'white-space'), 'nowrap', 'Tauri2 条目文本没有强制单行');
  assert.ok(/text-overflow:\s*ellipsis/.test(presetText), 'Tauri2 条目文本没有省略');

  // GPUI：同样的转换 + 转义 + 单行 + 省略
  assert.ok(utilRs.includes('pub fn inline_escape'), 'GPUI 缺转义函数');
  assert.ok(
    utilRs.includes('fn inline_escape_keeps_the_label_on_one_line'),
    'GPUI 缺转义函数的单测',
  );
  assert.ok(rightRs.includes('util::inline_escape(&raw)'), 'GPUI 首行没有走转义');
  assert.ok(
    rightRs.includes('util::apply_newline(&item.text, &item.newline)'),
    'GPUI 预览没有按条目的换行符转换',
  );
  assert.ok(
    rightRs.includes('fn first_line_shows_the_effective_newline_and_escapes_it'),
    'GPUI 缺首行预览的单测',
  );
  assert.ok(rightRs.includes('.whitespace_nowrap()'), 'GPUI 条目文本没有强制单行');
  assert.ok(rightRs.includes('.text_ellipsis()'), 'GPUI 条目文本没有省略');
});

console.log(`\n全部通过：${passed} 项`);
