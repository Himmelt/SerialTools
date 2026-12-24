import { useEffect, useState, type CSSProperties } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { api } from '../ipc';
import { useStore } from '../store';
import {
  DEFAULT_SHORTCUTS,
  DENSITY_KEYS,
  SHORTCUT_LABELS,
  STYLE_PRESETS,
  type ConfigTab,
  type NetMode,
  type Settings,
  type ShortcutId,
} from '../types';
import { comboFromEvent, comboParts } from '../utils';
import { EditIcon, RefreshIcon } from './icons';
import { FormDialog, IconButton, NumberField, Select, Stepper, Switch, type Option } from './ui';
import { labelWidth, swLabelWidth } from '../layout';
import { localIpFromValue, localIpOptions, localIpValue } from '../net';

/* 各分组的标签列宽（按本组最长标签算，见 layout.ts）：
   同组共用一个宽度，控件左边才能对齐；短标签不再留大片空白。 */
const SERIAL_LBL = labelWidth(['端口', '波特率', '数据位', '停止位']);
const SERIAL_LBL2 = labelWidth(['校验', '流控']);
const NET_LBL = labelWidth(['模式', '监听地址', '远端 IP', '端口', '本地 IP', '本地端口']);
const SEND_LBL = labelWidth(['结尾', '间隔']);
/* 发送卡右半边的编码标签：两字，给下拉留出宽度 */
const SEND_ENC_LBL = labelWidth(['编码']);
/* 「换行符 / 结尾」各占一半，两个标签各自定宽 */
const SEND_EOL_LBL = labelWidth(['结尾']);
const SEND_NL_LBL = labelWidth(['换行符']);
/* 两个「间隔」（定时发送 / 自动重连）都在右半边，标签两字 */
const SEND_IV_LBL = labelWidth(['间隔']);
/* 接收卡右列的标签宽度：两字标签，给控件留出足够宽度 */
const RECV_RLBL = labelWidth(['编码', '超时', '间隔']);
/* 开关标签宽度（见 layout.ts 的 swLabelWidth）：定宽才能让同组的开关对齐。
   设置页这类窄栏的开关仍是「标签在左、开关紧跟其后」；
   连接 / 接收 / 发送三张卡的开关统一右对齐（align="end"），不占用这层定宽。 */
const DENSE_SW_LBL = swLabelWidth(['卡片描边', '卡片阴影', '日志整行淡色底', '胶囊按钮']);
const RECORD_SW_LBL = swLabelWidth(['手动录制直接保存', '快捷键录制直接保存']);

const BAUDS = ['1200', '2400', '4800', '9600', '19200', '38400', '57600', '115200', '230400', '460800', '921600'];
const ENCODINGS = [
  { value: 'ascii', label: 'ASCII' },
  { value: 'utf-8', label: 'UTF8' },
  { value: 'gbk', label: 'GBK' },
  { value: 'big5', label: 'BIG5' },
];
const EOLS = [
  { value: '', label: '无' },
  { value: '\\r', label: '\\r' },
  { value: '\\n', label: '\\n' },
  { value: '\\r\\n', label: '\\r\\n' },
];
const NEWLINES = [
  { value: '\\r', label: '\\r' },
  { value: '\\n', label: '\\n' },
  { value: '\\r\\n', label: '\\r\\n' },
];

export function ConnCard() {
  const { active, patchSession, patchParams, ports, refreshPorts, connect, disconnect } = useStore();
  /* 波特率是否走自定义输入（铅笔按钮）。切换会话时回到下拉选择。 */
  const [customBaud, setCustomBaud] = useState(false);
  /* 本机网卡地址：「本地 IP」下拉的候选，切到网络页时取一次。 */
  const [localIps, setLocalIps] = useState<string[]>([]);
  const sessionId = active?.id;
  const tab = active?.tab;
  useEffect(() => setCustomBaud(false), [sessionId]);
  useEffect(() => {
    if (tab !== 'net') return;
    let alive = true;
    void api
      .listLocalIps()
      .then((ips) => {
        if (alive) setLocalIps(ips);
      })
      .catch(() => {
        /* 取不到就只留「自动」 */
      });
    return () => {
      alive = false;
    };
  }, [tab]);
  if (!active) return null;
  const { params, status } = active;
  const serial = params.serial;
  const net = params.net;
  const isUdp = tab === 'net' && net.mode === 'udp';

  /* 口名当主文本，设备友好名作为灰色说明跟在后面：
     列表里是「COM1  HHD Software Bridged Serial Port」，选中后触发框里只有「COM1」。 */
  const portOptions = ports.map((p): Option => ({
    value: p.name,
    label: p.name,
    desc: p.desc || undefined,
    title: p.detail,
  }));
  /* 标准波特率之外的自定义值也要出现在下拉里，否则切回下拉模式会显示成空 */
  const baudOptions: Option[] = BAUDS.map((b) => ({ value: b, label: b }));
  if (serial.baud && !BAUDS.includes(serial.baud)) {
    baudOptions.push({ value: serial.baud, label: serial.baud });
  }

  return (
    <section className="card">
      <div className="card-h">
        <h4>连接</h4>
      </div>
      <div className="seg">
        <button type="button" className={tab === 'serial' ? 'on' : ''} onClick={() => patchSession(active.id, { tab: 'serial' })}>
          串口
        </button>
        <button type="button" className={tab === 'net' ? 'on' : ''} onClick={() => patchSession(active.id, { tab: 'net' })}>
          网络
        </button>
      </div>

      {tab === 'serial' ? (
        <div className="pane" style={{ '--lbl-w': SERIAL_LBL, '--lbl-w2': SERIAL_LBL2 } as CSSProperties}>
          <div className="row">
            <span>端口</span>
            <div className="ctl-row">
              <Select
                value={serial.port}
                onChange={(v) => patchParams(active.id, 'serial', { port: v })}
                options={portOptions}
                missingText=" (无效)"
              />
              <IconButton icon={<RefreshIcon />} title="刷新串口列表" onClick={refreshPorts} />
            </div>
          </div>
          <div className="row">
            <span>波特率</span>
            <div className="ctl-row">
              {customBaud ? (
                <input
                  className="input"
                  value={serial.baud}
                  inputMode="numeric"
                  placeholder="自定义波特率"
                  onChange={(e) => patchParams(active.id, 'serial', { baud: e.target.value })}
                />
              ) : (
                <Select
                  value={serial.baud}
                  onChange={(v) => patchParams(active.id, 'serial', { baud: v })}
                  options={baudOptions}
                />
              )}
              <IconButton
                icon={<EditIcon />}
                title={customBaud ? '改用下拉选择' : '自定义波特率'}
                active={customBaud}
                onClick={() => setCustomBaud((v) => !v)}
              />
            </div>
          </div>
          <div className="row two">
            <span>数据位</span>
            <Select
              value={serial.dataBits}
              onChange={(v) => patchParams(active.id, 'serial', { dataBits: v })}
              options={['8', '7', '6', '5'].map((v) => ({ value: v, label: v }))}
            />
            <span>校验</span>
            <Select
              value={serial.parity}
              onChange={(v) => patchParams(active.id, 'serial', { parity: v })}
              options={[
                { value: 'none', label: '无' },
                { value: 'odd', label: '奇' },
                { value: 'even', label: '偶' },
              ]}
            />
          </div>
          <div className="row two">
            <span>停止位</span>
            <Select
              value={serial.stopBits}
              onChange={(v) => patchParams(active.id, 'serial', { stopBits: v })}
              options={[
                { value: '1', label: '1' },
                { value: '2', label: '2' },
              ]}
            />
            <span>流控</span>
            <Select
              value={serial.flow}
              onChange={(v) => patchParams(active.id, 'serial', { flow: v })}
              options={[
                { value: 'none', label: '无' },
                { value: 'hardware', label: 'RTS/CTS' },
                { value: 'software', label: 'XON/XOFF' },
              ]}
            />
          </div>
        </div>
      ) : (
        <div className="pane" style={{ '--lbl-w': NET_LBL } as CSSProperties}>
          <div className="row">
            <span>模式</span>
            <Select
              value={net.mode}
              onChange={(v) => patchParams(active.id, 'net', { mode: v as NetMode })}
              options={[
                { value: 'tcp-client', label: 'TCP 客户端' },
                { value: 'tcp-server', label: 'TCP 服务端' },
                { value: 'udp', label: 'UDP' },
              ]}
            />
          </div>
          <div className="row">
            <span>{net.mode === 'tcp-server' ? '监听地址' : '远端 IP'}</span>
            <input
              className="input"
              value={net.host}
              placeholder={net.mode === 'tcp-server' ? '留空监听所有网卡' : '127.0.0.1'}
              onChange={(e) => patchParams(active.id, 'net', { host: e.target.value })}
            />
          </div>
          <div className="row">
            <span>端口</span>
            <Stepper
              value={net.port}
              min={1}
              max={65535}
              onChange={(n) => patchParams(active.id, 'net', { port: n })}
            />
          </div>

          {net.mode !== 'tcp-server' && (
            <>
              <div className="row">
                <span>本地 IP</span>
                <Select
                  value={localIpValue(net.localHost)}
                  onChange={(v) => patchParams(active.id, 'net', { localHost: localIpFromValue(v) })}
                  options={localIpOptions(net.localHost, localIps)}
                />
              </div>
              <div className="row">
                <span>本地端口</span>
                <Stepper
                  value={net.localPort}
                  min={0}
                  max={65535}
                  onChange={(n) => patchParams(active.id, 'net', { localPort: n })}
                />
              </div>
            </>
          )}

          {isUdp && (
            <Switch
              checked={net.replyToSource}
              onChange={(v) => patchParams(active.id, 'net', { replyToSource: v })}
              label="UDP发送到最近来源"
              align="end"
            />
          )}
          {net.mode === 'tcp-server' && !net.host.trim() && (
            <div className="hint">未填主机时监听所有网卡（0.0.0.0）</div>
          )}
        </div>
      )}

      {status === 'idle' ? (
        <button type="button" className="btn primary wide" onClick={() => void connect(active.id)}>
          打开连接
        </button>
      ) : (
        <button type="button" className="btn wide" onClick={() => void disconnect(active.id)}>
          关闭连接
        </button>
      )}
    </section>
  );
}

export function RecvCard() {
  const { active, patchSession } = useStore();
  /* 自定义断帧的配置（起始 / 结束标记、边界字节）收在弹窗里：
     接收卡里只留一个铅笔按钮。 */
  const [framingOpen, setFramingOpen] = useState(false);
  if (!active) return null;
  const r = active.recv;
  const set = (patch: Partial<typeof r>) =>
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, ...patch } }));
  const setFrame = (patch: Partial<typeof r.frameRules>) =>
    patchSession(active.id, (s) => ({
      ...s,
      recv: { ...s.recv, frameRules: { ...s.recv.frameRules, ...patch } },
    }));
  const setIdle = (patch: Partial<typeof r.frameRules.idle>) =>
    setFrame({ idle: { ...r.frameRules.idle, ...patch } });
  const setInterval = (patch: Partial<typeof r.frameRules.interval>) =>
    setFrame({ interval: { ...r.frameRules.interval, ...patch } });
  const setCustom = (patch: Partial<typeof r.frameRules.custom>) =>
    setFrame({ custom: { ...r.frameRules.custom, ...patch } });

  return (
    <section className="card">
      <div className="card-h">
        <h4>接收</h4>
      </div>
      {/* 四行：前三行「开关 + 字段」左右成对（各占一半），第四行「自定义断帧」
          独占整行，开关靠整行右端对齐。 */}
      <div className="recv-rows">
        <div className="recv-row">
          <div className="recv-cell">
            <Switch
              checked={r.hex}
              onChange={(v) => set({ hex: v })}
              label="HEX 显示"
              title="以十六进制显示收到的数据"
              align="end"
            />
          </div>
          <div className="recv-cell" style={{ '--lbl-w': RECV_RLBL } as CSSProperties}>
            <div className="row">
              <span title="接收数据的解码方式（UTF8 / GBK / ASCII）">编码</span>
              <Select value={r.encoding} onChange={(v) => set({ encoding: v })} options={ENCODINGS} />
            </div>
          </div>
        </div>
        <div className="recv-row">
          <div className="recv-cell">
            <Switch
              checked={r.frameRules.idle.enabled}
              onChange={(v) => setIdle({ enabled: v })}
              label="空闲断帧"
              title={`静默超过 ${r.frameRules.idle.idleMs} ms 收一帧；持续数据流不会切帧。三条规则都关闭时，数据会一直续写同一行。`}
              align="end"
            />
          </div>
          <div className="recv-cell" style={{ '--lbl-w': RECV_RLBL } as CSSProperties}>
            <div className="row">
              <span title={`空闲断帧：静默超过 ${r.frameRules.idle.idleMs} ms 收一帧；持续数据流不会切帧`}>
                超时
              </span>
              <NumberField
                value={r.frameRules.idle.idleMs}
                min={1}
                max={5000}
                unit="ms"
                onChange={(n) => setIdle({ idleMs: n })}
              />
            </div>
          </div>
        </div>
        <div className="recv-row">
          <div className="recv-cell">
            <Switch
              checked={r.frameRules.interval.enabled}
              onChange={(v) => setInterval({ enabled: v })}
              label="间隔断帧"
              title={`从帧首字节起每 ${r.frameRules.interval.intervalMs} ms 强制收一帧（持续流也会切）`}
              align="end"
            />
          </div>
          <div className="recv-cell" style={{ '--lbl-w': RECV_RLBL } as CSSProperties}>
            <div className="row">
              <span title={`间隔断帧：从帧首字节起每 ${r.frameRules.interval.intervalMs} ms 强制收一帧（持续流也会切）`}>
                间隔
              </span>
              <NumberField
                value={r.frameRules.interval.intervalMs}
                min={1}
                max={5000}
                unit="ms"
                onChange={(n) => setInterval({ intervalMs: n })}
              />
            </div>
          </div>
        </div>
        {/* 第四行：自定义断帧没有配对的字段，独占整行，开关靠整行右端对齐；
            开关前面的铅笔按钮打开它的配置弹窗。 */}
        <div className="recv-row full">
          <Switch
            checked={r.frameRules.custom.enabled}
            onChange={(v) => setCustom({ enabled: v })}
            label="自定义断帧"
            title="按起始 / 结束标记切帧；再次遇到帧头即切帧。三条规则同时启用时先命中者生效"
            align="end"
            extra={
              <IconButton
                icon={<EditIcon />}
                title="编辑自定义断帧配置"
                onClick={() => setFramingOpen(true)}
              />
            }
          />
        </div>
      </div>
      <CustomFramingDialog
        open={framingOpen}
        onClose={() => setFramingOpen(false)}
        custom={r.frameRules.custom}
        onStart={(v) => setCustom({ startHex: v })}
        onEnd={(v) => setCustom({ endHex: v })}
        onInclude={(v) => setCustom({ include: v })}
      />
    </section>
  );
}

/* 自定义断帧的标签宽度（起始标记 / 结束标记 / 边界字节）。 */
const FRAMING_LBL = labelWidth(['起始标记', '结束标记', '边界字节']);

/** 自定义断帧的配置弹窗：起始 / 结束标记与边界字节。 */
function CustomFramingDialog({
  open,
  onClose,
  custom,
  onStart,
  onEnd,
  onInclude,
}: {
  open: boolean;
  onClose: () => void;
  custom: { startHex: string; endHex: string; include: 'both' | 'none' | 'start' | 'end' };
  onStart: (v: string) => void;
  onEnd: (v: string) => void;
  onInclude: (v: 'both' | 'none' | 'start' | 'end') => void;
}) {
  return (
    <FormDialog
      open={open}
      onClose={onClose}
      title="自定义断帧"
      description="按起始 / 结束标记切帧；再次遇到帧头即切帧。三条规则同时启用时先命中者生效。"
      wide
    >
      <div className="row" style={{ '--lbl-w': FRAMING_LBL } as CSSProperties}>
        <span title="十六进制字节标记，匹配到即认为是一帧的开始">起始标记</span>
        <input
          className="input"
          value={custom.startHex}
          placeholder="如 AA 55，留空从缓冲开头成帧"
          onChange={(e) => onStart(e.target.value)}
        />
      </div>
      <div className="row" style={{ '--lbl-w': FRAMING_LBL } as CSSProperties}>
        <span title="十六进制字节标记，匹配到即认为是一帧结束">结束标记</span>
        <input
          className="input"
          value={custom.endHex}
          placeholder="如 0D 0A"
          onChange={(e) => onEnd(e.target.value)}
        />
      </div>
      <div className="row" style={{ '--lbl-w': FRAMING_LBL } as CSSProperties}>
        <span title="帧头帧尾的字节是否保留在日志里">边界字节</span>
        <div className="chips">
          {(['both', 'none', 'start', 'end'] as const).map((v) => (
            <button
              key={v}
              type="button"
              className={`chip ${custom.include === v ? 'on' : ''}`}
              onClick={() => onInclude(v)}
            >
              {v === 'both' ? '都保留' : v === 'none' ? '都去掉' : v === 'start' ? '留头' : '留尾'}
            </button>
          ))}
        </div>
      </div>
    </FormDialog>
  );
}

export function SendCard() {
  const { active, patchSession } = useStore();
  if (!active) return null;
  const s = active.send;
  const set = (patch: Partial<typeof s>) =>
    patchSession(active.id, (x) => ({ ...x, send: { ...x.send, ...patch } }));

  return (
    <section className="card grow" style={{ '--lbl-w': SEND_LBL } as CSSProperties}>
      <div className="card-h">
        <h4>发送</h4>
      </div>
      {/* 行一：左半「HEX 发送」，右半暂时留空 */}
      <div className="recv-row">
        <div className="recv-cell">
          <Switch
            checked={s.hex}
            onChange={(v) => set({ hex: v })}
            label="HEX 发送"
            title="发送内容按十六进制解析（如 AA 55 01 02）；HEX 发送同样在末尾追加结尾字节（\r\n → 0D 0A）"
            align="end"
          />
        </div>
        <div className="recv-cell" />
      </div>
      {/* 发送编码：左边开关（默认沿用接收编码），右边编码下拉（关闭开关后才生效） */}
      <div className="recv-row">
        <div className="recv-cell">
          <Switch
            checked={s.useRecvEncoding}
            onChange={(v) => set({ useRecvEncoding: v })}
            label="使用接收编码"
            title="开启时发送沿用接收卡的编码；关闭后改用右侧的发送编码"
            align="end"
          />
        </div>
        <div className="recv-cell" style={{ '--lbl-w': SEND_ENC_LBL } as CSSProperties}>
          <div className="row">
            <span title="发送内容的编码（关闭「使用接收编码」后生效）">编码</span>
            <Select
              value={s.encoding}
              onChange={(v) => set({ encoding: v })}
              options={ENCODINGS}
              disabled={s.useRecvEncoding}
            />
          </div>
        </div>
      </div>
      {/* 换行符与结尾各占一半：左边「换行符」，右边「结尾」 */}
      <div className="recv-row">
        <div className="recv-cell" style={{ '--lbl-w': SEND_NL_LBL } as CSSProperties}>
          <div className="row">
            <span title="把发送框里的换行统一成所选字节">换行符</span>
            <Select value={s.newline} onChange={(v) => set({ newline: v })} options={NEWLINES} />
          </div>
        </div>
        <div className="recv-cell" style={{ '--lbl-w': SEND_EOL_LBL } as CSSProperties}>
          <div className="row">
            <span title="发送时在内容末尾追加的字节">结尾</span>
            <Select value={s.eol} onChange={(v) => set({ eol: v })} options={EOLS} />
          </div>
        </div>
      </div>
      {/* 「定时发送」与它的间隔同一行：左边开关、右边间隔（秒，可带小数） */}
      <div className="recv-row">
        <div className="recv-cell">
          <Switch
            checked={s.timer}
            onChange={(v) => set({ timer: v })}
            label="定时发送"
            title="按右侧「间隔」重复发送发送框里的内容"
            align="end"
          />
        </div>
        <div className="recv-cell" style={{ '--lbl-w': SEND_IV_LBL } as CSSProperties}>
          <div className="row">
            <span title="定时发送与右侧面板「循环发送」共用的间隔（秒，可带小数）">间隔</span>
            <NumberField
              value={s.loopMs / 1000}
              min={0.01}
              max={60}
              step={0.1}
              decimals={3}
              unit="s"
              onChange={(sec) => set({ loopMs: Math.round(sec * 1000) })}
            />
          </div>
        </div>
      </div>
      {/* 最后一行：左「自动重连」开关，右「间隔」（秒，可带小数） */}
      <div className="recv-row">
        <div className="recv-cell">
          <Switch
            checked={s.autoReconnect}
            onChange={(v) => set({ autoReconnect: v })}
            label="自动重连"
            title="端口被动断开后按右侧「间隔」持续尝试重新连接（串口与 TCP 客户端；无人值守日志记录用）"
            align="end"
          />
        </div>
        <div className="recv-cell" style={{ '--lbl-w': SEND_IV_LBL } as CSSProperties}>
          <div className="row">
            <span title="自动重连的尝试间隔（秒，可带小数）">间隔</span>
            <NumberField
              value={s.reconnectMs / 1000}
              min={0.1}
              max={60}
              step={0.1}
              decimals={3}
              unit="s"
              onChange={(sec) => set({ reconnectMs: Math.round(sec * 1000) })}
            />
          </div>
        </div>
      </div>
    </section>
  );
}

const ACCENTS = ['#2563eb', '#5b4be0', '#0f766e', '#e11d74', '#ea580c', '#334155'];
const RADII = [0, 6, 10, 14, 20];
const RADIUS_MAX = 24;

/** 一行「标签 + 滑块 + 数值」，密度参数共用 */
function SliderRow({
  label,
  value,
  min,
  max,
  step = 1,
  unit = '',
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  unit?: string;
  onChange: (n: number) => void;
}) {
  return (
    <label className="slider-row">
      <span className="slider-lbl">{label}</span>
      <input
        type="range"
        className="slider"
        min={min}
        max={max}
        step={step}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
      />
      <span className="unit slider-val">
        {value}
        {unit}
      </span>
    </label>
  );
}

/** 单个日志标签的配色：预览 + 前景 / 背景 */
function TagColorRow({
  label,
  fg,
  bg,
  onFg,
  onBg,
}: {
  label: string;
  fg: string;
  bg: string;
  onFg: (v: string) => void;
  onBg: (v: string) => void;
}) {
  return (
    <div className="tag-color-row">
      <span className="tag-preview" style={{ color: fg, background: bg }}>{label}</span>
      <label className="color-field" title={`${label}前景色`}>
        <input type="color" className="color-input" value={fg} onChange={(e) => onFg(e.target.value)} />
        <span className="slider-lbl">前景色</span>
      </label>
      <label className="color-field" title={`${label}背景色`}>
        <input type="color" className="color-input" value={bg} onChange={(e) => onBg(e.target.value)} />
        <span className="slider-lbl">背景色</span>
      </label>
    </div>
  );
}

/** 目录选择行：留空表示使用内置默认目录 */
function DirField({
  label,
  value,
  defaultPath,
  onChange,
}: {
  label: string;
  value: string;
  defaultPath?: string;
  onChange: (v: string) => void;
}) {
  const browse = async () => {
    try {
      const picked = await api.pickDir();
      if (picked) onChange(picked);
    } catch {
      /* 取消选择或对话框不可用时保留原值 */
    }
  };
  const openDir = async () => {
    const target = value || defaultPath;
    if (!target) return;
    try {
      await api.openFolder(target);
    } catch {
      /* 目录不可用时忽略 */
    }
  };
  return (
    <div className="cfg-row">
      <div className="cfg-row-main">
        <b>{label}</b>
        <span className="hint">{value ? '自定义目录' : '默认目录（自动计算）'}</span>
      </div>
      <div className="cfg-inline">
        <input
          className="input"
          readOnly
          value={value || defaultPath || ''}
          placeholder="默认目录"
          title={value || defaultPath || undefined}
        />
        <button type="button" className="btn sm" onClick={() => void browse()}>选择</button>
        <button type="button" className="btn sm ghost" disabled={!value && !defaultPath} onClick={() => void openDir()}>打开</button>
        {value && (
          <button type="button" className="btn sm ghost" onClick={() => onChange('')}>重置</button>
        )}
      </div>
    </div>
  );
}

/** 快捷键卡片：整块可选中，选中后按键即录入 */
function ShortcutCard({
  label,
  combo,
  selected,
  onSelect,
  onClear,
  onReset,
}: {
  label: string;
  combo: string;
  selected: boolean;
  onSelect: () => void;
  onClear: () => void;
  onReset: () => void;
}) {
  return (
    <div className={`shortcut-card ${selected ? 'on' : ''}`} onClick={onSelect}>
      <div className="sc-main">
        <b>{label}</b>
        <div className="sc-keys">
          {selected ? (
            <span className="hint">按下组合键…</span>
          ) : combo ? (
            comboParts(combo).map((k, i) => <span key={i} className="kbd">{k}</span>)
          ) : (
            <span className="hint">未设置</span>
          )}
        </div>
      </div>
      {selected && (
        <div className="sc-actions" onClick={(e) => e.stopPropagation()}>
          <button type="button" className="btn sm ghost" onClick={onClear}>删除</button>
          <button type="button" className="btn sm" onClick={onReset}>重置</button>
        </div>
      )}
    </div>
  );
}

const CONFIG_TABS: Array<{ id: ConfigTab; label: string }> = [
  { id: 'appearance', label: '软件外观' },
  { id: 'storage', label: '数据与存储' },
  { id: 'log', label: '日志外观' },
  { id: 'shortcuts', label: '快捷键' },
  { id: 'about', label: '关于' },
];

export function ConfigPage() {
  const { settings, updateSettings, configTab: tab, setConfigTab: setTab } = useStore();
  const [colorText, setColorText] = useState(settings.accent);
  const [selectedShortcut, setSelectedShortcut] = useState<ShortcutId | null>(null);
  const [defaults, setDefaults] = useState<{ logDir: string; recordDir: string } | null>(null);
  const [appVersion, setAppVersion] = useState('');

  useEffect(() => {
    void api.defaultDirs().then(setDefaults).catch(() => undefined);
    void getVersion().then(setAppVersion).catch(() => undefined);
  }, []);

  /* 选中某个快捷键后，捕获下一次按键并写入配置 */
  useEffect(() => {
    if (!selectedShortcut) return;
    const onKey = (e: KeyboardEvent) => {
      const next = comboFromEvent(e);
      if (!next) return;
      e.preventDefault();
      e.stopPropagation();
      updateSettings({ shortcuts: { ...settings.shortcuts, [selectedShortcut]: next } });
      setSelectedShortcut(null);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [selectedShortcut, settings.shortcuts, updateSettings]);

  /* 当前参数与哪个预设完全一致；改过密度、主题、主题色或圆角任一项就是自定义 */
  const activePreset = STYLE_PRESETS.find(
    (p) =>
      DENSITY_KEYS.every((k) => settings[k] === p.values[k]) &&
      settings.theme === p.values.theme &&
      settings.accent.toLowerCase() === p.values.accent.toLowerCase() &&
      settings.radius === p.values.radius
  )?.id;
  const set = (patch: Partial<Settings>) => updateSettings(patch);
  const setShortcut = (id: ShortcutId, combo: string) =>
    updateSettings({ shortcuts: { ...settings.shortcuts, [id]: combo } });

  return (
    <section className="card cfg-card">
      <div className="card-h">
        <h4>设置</h4>
        <span className="card-sub">改动即时生效，并写入配置文件</span>
      </div>

      <div className="cfg-shell">
        <nav className="cfg-nav">
          {CONFIG_TABS.map((t) => (
            <button
              key={t.id}
              type="button"
              className={tab === t.id ? 'on' : ''}
              onClick={() => setTab(t.id)}
            >
              <i />
              {t.label}
            </button>
          ))}
        </nav>

        <div className="cfg-content">
          {tab === 'appearance' && (
            <div className="cfg">
              <section className="cfg-sec">
                <h5>风格预设</h5>
                <div className="style-cards">
                  {STYLE_PRESETS.map((st) => (
                    <button
                      key={st.id}
                      type="button"
                      className={`style-card ${activePreset === st.id ? 'on' : ''}`}
                      onClick={() => {
                        setColorText(st.values.accent);
                        updateSettings({ ...st.values });
                      }}
                    >
                      <b>{st.name}</b>
                      <span>{st.desc}</span>
                    </button>
                  ))}
                </div>
                <div className="hint">
                  当前：{activePreset ? STYLE_PRESETS.find((p) => p.id === activePreset)?.name : '自定义'}
                </div>
              </section>

              <section className="cfg-sec">
                <h5>主题</h5>
                <div className="seg">
                  <button type="button" className={settings.theme === 'light' ? 'on' : ''} onClick={() => set({ theme: 'light' })}>浅色</button>
                  <button type="button" className={settings.theme === 'dark' ? 'on' : ''} onClick={() => set({ theme: 'dark' })}>暗色</button>
                  <button type="button" className={settings.theme === 'auto' ? 'on' : ''} title="跟随系统浅色 / 暗色" onClick={() => set({ theme: 'auto' })}>自动</button>
                </div>
              </section>

              <section className="cfg-sec">
                <h5>主题色</h5>
                <div className="swatches">
                  {ACCENTS.map((c) => (
                    <button
                      key={c}
                      type="button"
                      className={`swatch ${settings.accent.toLowerCase() === c ? 'on' : ''}`}
                      style={{ background: c }}
                      title={c}
                      onClick={() => { setColorText(c); set({ accent: c }); }}
                    />
                  ))}
                </div>
                <div className="cfg-inline">
                  <input
                    type="color"
                    className="color-input"
                    value={settings.accent}
                    onChange={(e) => { setColorText(e.target.value); set({ accent: e.target.value }); }}
                  />
                  <span className="unit">{colorText}</span>
                </div>
              </section>

              <section className="cfg-sec">
                <h5>圆角</h5>
                <div className="radius-wrap">
                  <input type="range" className="slider" min={0} max={RADIUS_MAX} step={1} value={settings.radius}
                    aria-label="圆角半径" onChange={(e) => set({ radius: Number(e.target.value) })} />
                  <span className="unit radius-val">{settings.radius}px</span>
                </div>
                <div className="chips">
                  {RADII.map((r) => (
                    <button key={r} type="button" className={`chip ${settings.radius === r ? 'on' : ''}`} onClick={() => set({ radius: r })}>{r}px</button>
                  ))}
                </div>
              </section>

              <section className="cfg-sec">
                <h5>间距与密度</h5>
                <div className="cfg-grid dense">
                  <SliderRow label="控件高度" value={settings.ctlH} min={24} max={40} unit="px" onChange={(n) => set({ ctlH: n })} />
                  <SliderRow label="卡片间距" value={settings.gap} min={4} max={20} unit="px" onChange={(n) => set({ gap: n })} />
                  <SliderRow label="分栏间距" value={settings.paneGap} min={4} max={14} unit="px" onChange={(n) => set({ paneGap: n })} />
                  <SliderRow label="表单行距" value={settings.rowGap} min={4} max={18} unit="px" onChange={(n) => set({ rowGap: n })} />
                  <SliderRow label="日志行圆角" value={settings.logRadius} min={0} max={12} unit="px" onChange={(n) => set({ logRadius: n })} />
                  <SliderRow label="日志行内距" value={settings.logPadY} min={0} max={6} unit="px" onChange={(n) => set({ logPadY: n })} />
                </div>
              </section>

              <section className="cfg-sec">
                <h5>细节</h5>
                <div className="sw-grid" style={{ '--sw-lbl': DENSE_SW_LBL } as CSSProperties}>
                  <Switch checked={settings.cardBorder} onChange={(v) => set({ cardBorder: v })} label="卡片描边" />
                  <Switch checked={settings.cardShadow} onChange={(v) => set({ cardShadow: v })} label="卡片阴影" />
                  <Switch checked={settings.logTint} onChange={(v) => set({ logTint: v })} label="日志整行淡色底" />
                  <Switch checked={settings.pillButtons} onChange={(v) => set({ pillButtons: v })} label="胶囊按钮" />
                </div>
              </section>

              <div className="cfg-actions">
                <button
                  type="button"
                  className="btn sm ghost"
                  onClick={() => {
                    setColorText(STYLE_PRESETS[2].values.accent);
                    updateSettings({ ...STYLE_PRESETS[2].values });
                  }}
                >
                  恢复默认外观
                </button>
              </div>
            </div>
          )}

          {tab === 'storage' && (
            <div className="cfg">
              <section className="cfg-sec">
                <h5>文件路径</h5>
                <DirField label="自动存盘日志目录" value={settings.logDir} defaultPath={defaults?.logDir} onChange={(v) => set({ logDir: v })} />
                <DirField label="录制文件目录" value={settings.recordDir} defaultPath={defaults?.recordDir} onChange={(v) => set({ recordDir: v })} />
                <div className="hint">
                  留空时使用上面显示的默认路径；设置后只影响新写入的文件，已有日志不会自动迁移。
                </div>
              </section>
              <section className="cfg-sec">
                <h5>录制行为</h5>
                <div className="sw-grid" style={{ '--sw-lbl': RECORD_SW_LBL } as CSSProperties}>
                  <Switch
                    checked={settings.recordDirectManual}
                    onChange={(v) => set({ recordDirectManual: v })}
                    label="手动录制直接保存"
                  />
                  <Switch
                    checked={settings.recordDirectShortcut}
                    onChange={(v) => set({ recordDirectShortcut: v })}
                    label="快捷键录制直接保存"
                  />
                </div>
                <div className="hint">
                  开启时直接写入录制目录并使用默认文件名；关闭时弹出另存为对话框，由你选择位置和文件名。
                </div>
              </section>
              <section className="cfg-sec">
                <h5>UI 日志缓冲</h5>
                <SliderRow label="缓冲行数" value={settings.logMaxLines} min={100} max={10000} step={100} onChange={(n) => set({ logMaxLines: n })} />
                <div className="hint">仅影响界面保留的日志行数；超出后丢弃最早的行，落盘文件不受影响。</div>
              </section>
            </div>
          )}

          {tab === 'log' && (
            <div className="cfg">
              <section className="cfg-sec">
                <h5>显示</h5>
                <SliderRow label="日志字号" value={settings.logFontSize} min={10} max={20} step={0.5} unit="px" onChange={(n) => set({ logFontSize: n })} />
              </section>
              <section className="cfg-sec">
                <h5>标签配色</h5>
                <div className="tag-color-grid">
                  <TagColorRow
                    label="TX"
                    fg={settings.tagTxFg}
                    bg={settings.tagTxBg}
                    onFg={(v) => set({ tagTxFg: v })}
                    onBg={(v) => set({ tagTxBg: v })}
                  />
                  <TagColorRow
                    label="RX"
                    fg={settings.tagRxFg}
                    bg={settings.tagRxBg}
                    onFg={(v) => set({ tagRxFg: v })}
                    onBg={(v) => set({ tagRxBg: v })}
                  />
                  <TagColorRow
                    label="SYS"
                    fg={settings.tagSysFg}
                    bg={settings.tagSysBg}
                    onFg={(v) => set({ tagSysFg: v })}
                    onBg={(v) => set({ tagSysBg: v })}
                  />
                  <TagColorRow
                    label="LF"
                    fg={settings.lfFg}
                    bg={settings.lfBg}
                    onFg={(v) => set({ lfFg: v })}
                    onBg={(v) => set({ lfBg: v })}
                  />
                  <TagColorRow
                    label="CR"
                    fg={settings.crFg}
                    bg={settings.crBg}
                    onFg={(v) => set({ crFg: v })}
                    onBg={(v) => set({ crBg: v })}
                  />
                </div>
                <div className="hint">修改后日志里的标签会即时变化；LF 与 CR 已拆分为独立配色。</div>
              </section>
            </div>
          )}

          {tab === 'shortcuts' && (
            <div className="cfg">
              <section className="cfg-sec">
                <h5>键盘快捷键</h5>
                <div className="shortcut-grid">
                  {(Object.keys(SHORTCUT_LABELS) as ShortcutId[]).map((id) => (
                    <ShortcutCard
                      key={id}
                      label={SHORTCUT_LABELS[id]}
                      combo={settings.shortcuts[id]}
                      selected={selectedShortcut === id}
                      onSelect={() => setSelectedShortcut(id)}
                      onClear={() => { setShortcut(id, ''); setSelectedShortcut(null); }}
                      onReset={() => { setShortcut(id, DEFAULT_SHORTCUTS[id]); setSelectedShortcut(null); }}
                    />
                  ))}
                </div>
                <div className="hint">点击任一快捷键卡片，然后直接按下组合键；选中后可用右侧「删除 / 重置」。</div>
              </section>
              <section className="cfg-sec">
                <h5>鼠标操作（固定）</h5>
                <div className="shortcut-grid">
                  <div className="shortcut-card static">
                    <div className="sc-main"><b>日志字号</b><div className="sc-keys"><span className="kbd">Ctrl</span><span className="kbd">滚轮</span></div></div>
                  </div>
                  <div className="shortcut-card static">
                    <div className="sc-main"><b>重命名选项卡</b><div className="sc-keys"><span className="kbd">双击</span></div></div>
                  </div>
                </div>
              </section>
              <div className="cfg-actions">
                <button type="button" className="btn sm ghost" onClick={() => updateSettings({ shortcuts: { ...DEFAULT_SHORTCUTS } })}>
                  恢复默认快捷键
                </button>
              </div>
            </div>
          )}
          {tab === 'about' && (
            <div className="cfg">
              <section className="cfg-sec">
                <h5>关于</h5>
                <div className="about-info">
                  <div className="about-name">SerialTools</div>
                  <div className="about-version">版本 {appVersion || '—'}</div>
                  <div className="hint">串口 / TCP / UDP 调试与日志记录工具。</div>
                </div>
              </section>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
