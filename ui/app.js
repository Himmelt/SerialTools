/* SerialTools 前端：串口 / 网络调试 + 扩展命令 */
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const MAX_LINES = 5000;

const state = {
  connected: false,
  tab: 'serial',
  rxBytes: 0,
  txBytes: 0,
  lastRxTs: 0,
  lineOpen: false,
  curTxt: null,
  decoder: null,
  enc: 'utf-8',
  commands: [],
  timer: null,
  search: '',
};

/* ------------------------------------------------------------ 工具 */

function fmtTs(ms) {
  const d = new Date(ms);
  const p = (n, w = 2) => String(n).padStart(w, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(d.getMilliseconds(), 3)}`;
}

function toHex(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i++) {
    if (i) s += ' ';
    s += bytes[i].toString(16).toUpperCase().padStart(2, '0');
  }
  return s;
}

function parseHex(text) {
  const clean = text.replace(/[^0-9a-fA-F]/g, '');
  if (clean.length === 0) throw new Error('HEX 内容为空');
  if (clean.length % 2 !== 0) throw new Error('HEX 字符数为奇数');
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(clean.substr(i * 2, 2), 16);
  return Array.from(out);
}

function getDecoder() {
  if (state.enc === 'ascii') return null;
  if (!state.decoder) {
    try {
      state.decoder = new TextDecoder(state.enc);
    } catch (e) {
      state.decoder = new TextDecoder('utf-8');
    }
  }
  return state.decoder;
}

function decodeBytes(bytes) {
  if (state.enc === 'ascii') {
    let s = '';
    for (const b of bytes) s += b < 0x80 ? String.fromCharCode(b) : '·';
    return s;
  }
  return getDecoder().decode(new Uint8Array(bytes), { stream: true });
}

function resetDecoder() {
  state.decoder = null;
}

function eolBytes(eol) {
  if (eol === '\\r\\n') return [13, 10];
  if (eol === '\\n') return [10];
  if (eol === '\\r') return [13];
  return [];
}

/* ------------------------------------------------------------ 日志 */

function atBottom() {
  const el = $('log');
  return el.scrollHeight - el.scrollTop - el.clientHeight < 30;
}

function newLine(dir, ts) {
  const el = document.createElement('span');
  el.className = 'ln ' + dir;
  if ($('optTs').checked) {
    const t = document.createElement('span');
    t.className = 'ts';
    t.textContent = fmtTs(ts);
    el.appendChild(t);
  }
  const d = document.createElement('span');
  d.className = 'dir';
  d.textContent = dir.toUpperCase();
  el.appendChild(d);
  const x = document.createElement('span');
  x.className = 'txt';
  el.appendChild(x);
  const log = $('log');
  log.appendChild(el);
  while (log.childElementCount > MAX_LINES) log.removeChild(log.firstChild);
  if (state.search) applySearchTo(el);
  return x;
}

function appendText(dir, text, ts) {
  const stick = atBottom();
  const parts = text.split(/\r\n|\r|\n/);
  let target = state.curTxt && state.lineOpen ? state.curTxt : (state.curTxt = newLine(dir, ts));
  parts.forEach((p, i) => {
    if (i > 0) target = state.curTxt = newLine(dir, ts);
    if (p) target.textContent += p;
  });
  state.lineOpen = true;
  if (stick) $('log').scrollTop = $('log').scrollHeight;
}

function sys(msg) {
  const stick = atBottom();
  const x = newLine('sys', Date.now());
  x.textContent = msg;
  state.lineOpen = false;
  state.curTxt = null;
  if (stick) $('log').scrollTop = $('log').scrollHeight;
}

function clearLog() {
  $('log').textContent = '';
  state.lineOpen = false;
  state.curTxt = null;
  state.lastRxTs = 0;
  resetDecoder();
}

function applySearchTo(el) {
  const hit = el.textContent.toLowerCase().includes(state.search);
  el.classList.toggle('hidden', !hit);
  el.classList.toggle('hit', hit);
}

function applySearch() {
  for (const el of $('log').children) applySearchTo(el);
}

/* ------------------------------------------------------------ 计数 / 状态 */

function updateCounters() {
  $('rxBytes').textContent = state.rxBytes;
  $('txBytes').textContent = state.txBytes;
}

function setStatus(text, cls) {
  const el = $('status');
  el.textContent = text;
  el.className = 'status ' + cls;
}

function setConnected(info) {
  state.connected = true;
  state.lineOpen = false;
  state.curTxt = null;
  setStatus('已连接 · ' + info.label, 'on');
  $('btnToggle').textContent = '关闭连接';
  sys('已连接：' + info.label);
}

function setDisconnected(msg) {
  state.connected = false;
  stopTimer();
  setStatus('未连接', 'off');
  $('btnToggle').textContent = '打开连接';
  if (msg) sys(msg);
}

/* ------------------------------------------------------------ 收发 */

function onRx(payload) {
  const bytes = payload.data;
  state.rxBytes += bytes.length;
  updateCounters();
  const text = $('optHex').checked ? toHex(bytes) : decodeBytes(bytes);
  const gap = payload.ts - state.lastRxTs;
  state.lastRxTs = payload.ts;
  if ($('optFrame').checked && gap > Number($('optGap').value || 30)) {
    state.lineOpen = false;
    state.curTxt = null;
  }
  appendText('rx', text, payload.ts);
}

async function doSend(text, hex, eol) {
  if (!state.connected) {
    sys('尚未建立连接');
    return false;
  }
  let bytes;
  try {
    bytes = hex ? parseHex(text) : await invoke('encode_text', { text, enc: state.enc });
  } catch (e) {
    sys('数据有误：' + e);
    return false;
  }
  bytes = bytes.concat(eolBytes(eol));
  if (bytes.length === 0) return false;
  try {
    await invoke('send_data', { data: bytes });
  } catch (e) {
    sys('发送失败：' + e);
    return false;
  }
  state.txBytes += bytes.length;
  updateCounters();
  state.lineOpen = false;
  state.curTxt = null;
  const shown = $('optHex').checked ? toHex(bytes) : decodeBytes(bytes);
  appendText('tx', shown, Date.now());
  return true;
}

function sendFromBox() {
  const text = $('sendText').value;
  if (!text.trim()) return;
  doSend(text, $('sendHex').checked, $('sendEol').value);
}

function startTimer() {
  stopTimer();
  const ms = Math.max(10, Number($('timerMs').value || 1000));
  state.timer = setInterval(sendFromBox, ms);
}

function stopTimer() {
  if (state.timer) clearInterval(state.timer);
  state.timer = null;
  $('timerOn').checked = false;
}

/* ------------------------------------------------------------ 连接 */

async function refreshPorts() {
  try {
    const ports = await invoke('list_ports');
    const sel = $('sPort');
    const prev = sel.value;
    sel.textContent = '';
    if (ports.length === 0) {
      const o = document.createElement('option');
      o.value = '';
      o.textContent = '（未发现串口）';
      sel.appendChild(o);
    }
    for (const p of ports) {
      const o = document.createElement('option');
      o.value = p.name;
      o.textContent = p.desc ? `${p.name}  ${p.desc}` : p.name;
      sel.appendChild(o);
    }
    if (prev && ports.some((p) => p.name === prev)) sel.value = prev;
  } catch (e) {
    sys('枚举串口失败：' + e);
  }
}

function serialCfg() {
  const baudSel = $('sBaud').value;
  const baud = baudSel === 'custom' ? Number($('sBaudCustom').value || 0) : Number(baudSel);
  if (!baud) throw new Error('请填写自定义波特率');
  const port = $('sPort').value;
  if (!port) throw new Error('请选择串口');
  return {
    port,
    baud,
    dataBits: Number($('sData').value),
    parity: $('sParity').value,
    stopBits: Number($('sStop').value),
    flow: $('sFlow').value,
  };
}

function netCfg() {
  const mode = $('nMode').value;
  const host = $('nHost').value.trim();
  const port = Number($('nPort').value || 0);
  if (!port) throw new Error('请填写端口');
  if (mode !== 'tcp-server' && !host) throw new Error('请填写主机地址');
  return { mode, host, port, localPort: Number($('nLocal').value || 0) };
}

async function toggleConn() {
  if (state.connected) {
    await invoke('close_conn');
    setDisconnected('已关闭连接');
    return;
  }
  let cfg;
  try {
    cfg = state.tab === 'serial' ? serialCfg() : netCfg();
  } catch (e) {
    sys(String(e.message || e));
    return;
  }
  setStatus('正在打开…', 'busy');
  try {
    const info = state.tab === 'serial'
      ? await invoke('open_serial', { cfg })
      : await invoke('open_net', { cfg });
    setConnected(info);
  } catch (e) {
    setStatus('未连接', 'off');
    sys('打开失败：' + e);
  }
}

/* ------------------------------------------------------------ 扩展命令 */

function groups() {
  return Array.from(new Set(state.commands.map((c) => c.group || '默认')));
}

function renderGroupFilter() {
  const sel = $('cmdGroupFilter');
  const prev = sel.value;
  sel.textContent = '';
  const all = document.createElement('option');
  all.value = '';
  all.textContent = '全部分组';
  sel.appendChild(all);
  for (const g of groups()) {
    const o = document.createElement('option');
    o.value = g;
    o.textContent = g;
    sel.appendChild(o);
  }
  if (prev && (prev === '' || groups().includes(prev))) sel.value = prev;
}

function renderCmdList() {
  const list = $('cmdList');
  const filter = $('cmdGroupFilter').value;
  list.textContent = '';
  const items = state.commands.filter((c) => !filter || (c.group || '默认') === filter);
  if (items.length === 0) {
    const e = document.createElement('div');
    e.className = 'empty';
    e.textContent = '暂无扩展命令，点“新增”添加';
    list.appendChild(e);
    return;
  }
  for (const c of items) {
    const row = document.createElement('div');
    row.className = 'cmd';

    const chk = document.createElement('input');
    chk.type = 'checkbox';
    chk.checked = c.checked !== false;
    chk.title = '参与“一键发送”';
    chk.onchange = () => {
      c.checked = chk.checked;
      saveConfig();
    };

    const name = document.createElement('span');
    name.className = 'name';
    name.textContent = c.name || '(未命名)';
    name.title = c.text;

    const grp = document.createElement('span');
    grp.className = 'grp';
    grp.textContent = c.group || '默认';

    const tag = document.createElement('span');
    tag.className = 'tag' + (c.hex ? ' hex' : '');
    tag.textContent = c.hex ? 'HEX' : 'TEXT';

    const bSend = document.createElement('button');
    bSend.textContent = '发送';
    bSend.onclick = () => doSend(c.text, !!c.hex, '');

    const bEdit = document.createElement('button');
    bEdit.textContent = '编辑';
    bEdit.onclick = () => editCommand(c);

    const bDel = document.createElement('button');
    bDel.className = 'danger';
    bDel.textContent = '删除';
    bDel.onclick = () => {
      state.commands = state.commands.filter((x) => x !== c);
      renderGroupFilter();
      renderCmdList();
      saveConfig();
    };

    row.append(chk, name, grp, tag, bSend, bEdit, bDel);
    list.appendChild(row);
  }
}

function editCommand(cmd) {
  const isNew = !cmd;
  const c = cmd || { id: '', group: '默认', name: '', text: '', hex: false, checked: true };
  openModal(isNew ? '新增扩展命令' : '编辑扩展命令', (body) => {
    body.innerHTML = `
      <label><span>分组</span><input id="mGroup" type="text" /></label>
      <label><span>名称</span><input id="mName" type="text" /></label>
      <label><span>内容</span><textarea id="mText" rows="4"></textarea></label>
      <label><span>HEX</span><input id="mHex" type="checkbox" /></label>`;
    $('mGroup').value = c.group || '默认';
    $('mName').value = c.name || '';
    $('mText').value = c.text || '';
    $('mHex').checked = !!c.hex;
  }, () => {
    const name = $('mName').value.trim();
    const text = $('mText').value;
    if (!text) {
      sys('命令内容不能为空');
      return false;
    }
    if (isNew) {
      state.commands.push({
        id: String(Date.now()) + Math.random().toString(36).slice(2, 6),
        group: $('mGroup').value.trim() || '默认',
        name: name || text.slice(0, 20),
        text,
        hex: $('mHex').checked,
        checked: true,
      });
    } else {
      c.group = $('mGroup').value.trim() || '默认';
      c.name = name || text.slice(0, 20);
      c.text = text;
      c.hex = $('mHex').checked;
    }
    renderGroupFilter();
    renderCmdList();
    saveConfig();
    return true;
  });
}

async function sendAllCommands() {
  const filter = $('cmdGroupFilter').value;
  const items = state.commands.filter(
    (c) => c.checked !== false && (!filter || (c.group || '默认') === filter)
  );
  if (items.length === 0) {
    sys('没有勾选的扩展命令');
    return;
  }
  for (const c of items) {
    const ok = await doSend(c.text, !!c.hex, '');
    if (!ok) break;
    await new Promise((r) => setTimeout(r, 30));
  }
}

/* ------------------------------------------------------------ 弹窗 */

let modalOkHandler = null;

function openModal(title, buildBody, onOk) {
  $('modalTitle').textContent = title;
  const body = $('modalBody');
  body.textContent = '';
  buildBody(body);
  modalOkHandler = onOk;
  $('modal').hidden = false;
}

function closeModal() {
  $('modal').hidden = true;
  modalOkHandler = null;
}

$('modalCancel').onclick = closeModal;
$('modalOk').onclick = () => {
  if (!modalOkHandler) return closeModal();
  if (modalOkHandler() !== false) closeModal();
};

/* ------------------------------------------------------------ 配置持久化 */

const SETTING_IDS = [
  'optHex', 'optTs', 'optFrame', 'optEnc', 'optGap',
  'sPort', 'sBaud', 'sBaudCustom', 'sData', 'sParity', 'sStop', 'sFlow',
  'nMode', 'nHost', 'nPort', 'nLocal',
  'sendHex', 'sendEol', 'timerMs',
];

function collectSettings() {
  const s = {};
  for (const id of SETTING_IDS) {
    const el = $(id);
    s[id] = el.type === 'checkbox' ? el.checked : el.value;
  }
  return s;
}

function applySettings(s) {
  if (!s) return;
  for (const id of SETTING_IDS) {
    const el = $(id);
    if (!(id in s)) continue;
    if (el.type === 'checkbox') el.checked = !!s[id];
    else el.value = s[id];
  }
}

let saveTimer = null;
function saveConfig() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    invoke('save_config', {
      config: { commands: state.commands, settings: collectSettings() },
    }).catch((e) => sys('保存配置失败：' + e));
  }, 300);
}

async function loadConfig() {
  try {
    const cfg = await invoke('get_config');
    state.commands = Array.isArray(cfg.commands) ? cfg.commands : [];
    applySettings(cfg.settings);
  } catch (e) {
    sys('读取配置失败：' + e);
  }
  renderGroupFilter();
  renderCmdList();
}

/* ------------------------------------------------------------ 保存日志 */

async function saveLog() {
  let def = 'serial-log.txt';
  try {
    def = await invoke('default_log_path');
  } catch (e) { /* 使用默认值 */ }
  openModal('保存日志', (body) => {
    body.innerHTML = `<label><span>路径</span><input id="mPath" type="text" /></label>`;
    $('mPath').value = def;
  }, () => {
    const path = $('mPath').value.trim();
    if (!path) return false;
    const content = Array.from($('log').children)
      .map((el) => el.textContent)
      .join('\n');
    invoke('save_log', { path, content })
      .then(() => sys('日志已保存：' + path))
      .catch((e) => sys('保存日志失败：' + e));
    return true;
  });
}

/* ------------------------------------------------------------ 事件绑定 */

function bind() {
  $('btnToggle').onclick = toggleConn;
  $('btnSend').onclick = sendFromBox;
  $('btnClear').onclick = clearLog;
  $('btnSaveLog').onclick = saveLog;
  $('btnRefresh').onclick = refreshPorts;
  $('btnCmdAdd').onclick = () => editCommand(null);
  $('btnCmdSendAll').onclick = sendAllCommands;
  $('cmdGroupFilter').onchange = renderCmdList;

  for (const t of document.querySelectorAll('.tab')) {
    t.onclick = () => {
      state.tab = t.dataset.tab;
      for (const o of document.querySelectorAll('.tab')) o.classList.toggle('active', o === t);
      $('tab-serial').hidden = state.tab !== 'serial';
      $('tab-net').hidden = state.tab !== 'net';
    };
  }

  $('sBaud').onchange = () => {
    $('sBaudCustom').hidden = $('sBaud').value !== 'custom';
  };

  $('nMode').onchange = () => {
    $('rowLocal').hidden = $('nMode').value !== 'udp';
  };

  $('optEnc').onchange = () => {
    state.enc = $('optEnc').value;
    resetDecoder();
    saveConfig();
  };

  $('optHex').onchange = () => {
    resetDecoder();
    saveConfig();
  };

  for (const id of SETTING_IDS) {
    const el = $(id);
    if (id === 'optEnc' || id === 'optHex') continue;
    el.addEventListener('change', saveConfig);
  }

  $('timerOn').onchange = () => {
    if ($('timerOn').checked) startTimer();
    else stopTimer();
  };

  $('search').oninput = () => {
    state.search = $('search').value.trim().toLowerCase();
    applySearch();
  };

  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      $('search').focus();
    } else if (e.key === 'Escape') {
      if (!$('modal').hidden) closeModal();
      else if (document.activeElement === $('search')) {
        $('search').value = '';
        state.search = '';
        applySearch();
        $('search').blur();
      }
    } else if (e.ctrlKey && e.key === 'Enter') {
      e.preventDefault();
      sendFromBox();
    }
  });
}

/* ------------------------------------------------------------ 启动 */

async function main() {
  bind();

  await listen('rx', (ev) => onRx(ev.payload));
  await listen('conn-closed', (ev) => setDisconnected('连接已断开：' + ev.payload));
  await listen('conn-opened', (ev) => setConnected(ev.payload));

  await refreshPorts();
  await loadConfig();

  state.enc = $('optEnc').value || 'utf-8';
  $('sBaudCustom').hidden = $('sBaud').value !== 'custom';
  $('rowLocal').hidden = $('nMode').value !== 'udp';

  try {
    const info = await invoke('get_status');
    if (info) setConnected(info);
  } catch (e) { /* 忽略 */ }

  sys('就绪。选择串口或网络参数后点击“打开连接”。');
}

main();
