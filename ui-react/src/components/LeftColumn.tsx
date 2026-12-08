import { useState } from 'react';
import { useStore } from '../store';
import { DENSITY_KEYS, STYLE_PRESETS, type NetMode, type Settings } from '../types';
import { Select, Stepper, Switch, type Option } from './ui';

const BAUDS = ['1200', '2400', '4800', '9600', '19200', '38400', '57600', '115200', '230400', '460800', '921600'];
const ENCODINGS = [
  { value: 'utf-8', label: 'UTF-8' },
  { value: 'gbk', label: 'GBK' },
  { value: 'ascii', label: 'ASCII' },
];

export function ConnCard() {
  const { active, patchSession, patchParams, ports, refreshPorts, connect, disconnect } = useStore();
  if (!active) return null;
  const { tab, params, status } = active;
  const serial = params.serial;
  const net = params.net;
  const isUdp = tab === 'net' && net.mode === 'udp';

  const portOptions = ports.map((p): Option => ({
    value: p.name,
    label: p.desc ? `${p.name} (${p.desc})` : p.name,
    title: p.detail,
  }));
  if (serial.port && !portOptions.some((o) => o.value === serial.port)) {
    portOptions.unshift({ value: serial.port, label: serial.port });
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
        <div className="pane">
          <div className="row">
            <span>端口</span>
            <div className="ctl-row">
              <Select
                value={serial.port}
                onChange={(v) => patchParams(active.id, 'serial', { port: v })}
                options={portOptions}
                placeholder="未检测到串口"
              />
              <button type="button" className="btn sm" onClick={refreshPorts}>
                刷新
              </button>
            </div>
          </div>
          <div className="row">
            <span>波特率</span>
            <Select
              value={serial.baud}
              onChange={(v) => patchParams(active.id, 'serial', { baud: v })}
              options={BAUDS.map((b) => ({ value: b, label: b }))}
            />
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
        <div className="pane">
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
                <input
                  className="input"
                  value={net.localHost}
                  placeholder="留空自动"
                  onChange={(e) => patchParams(active.id, 'net', { localHost: e.target.value })}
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
                <span className="unit">0 = 自动</span>
              </div>
            </>
          )}

          {isUdp && (
            <Switch
              checked={net.replyToSource}
              onChange={(v) => patchParams(active.id, 'net', { replyToSource: v })}
              label="回复最近来源"
            />
          )}
          {net.mode === 'tcp-server' && !net.host.trim() && (
            <div className="hint">未填主机时监听所有网卡（0.0.0.0）</div>
          )}
          {isUdp && (
            <div className="hint">本地 IP 留空按远端地址族自动选择，本地端口填 0 由系统分配。</div>
          )}
          {net.mode === 'tcp-client' && (
            <div className="hint">本地 IP / 端口用于指定出口地址，留空或 0 表示由系统自动选择。</div>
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
  const { active, patchSession, setPaused } = useStore();
  if (!active) return null;
  const r = active.recv;
  const set = (patch: Partial<typeof r>) =>
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, ...patch } }));

  return (
    <section className="card">
      <div className="card-h">
        <h4>接收</h4>
      </div>
      <div className="grid2">
        <Switch checked={r.hex} onChange={(v) => set({ hex: v })} label="HEX 显示" />
        <Switch checked={r.ts} onChange={(v) => set({ ts: v })} label="时间戳" />
        <Switch checked={r.frame} onChange={(v) => set({ frame: v })} label="自动断帧" />
        <Switch checked={r.paused} onChange={(v) => setPaused(active.id, v)} label="暂停显示" />
        <Switch checked={r.wrap} onChange={(v) => set({ wrap: v })} label="自动换行" />
      </div>
      <div className="row">
        <span>编码</span>
        <Select value={r.encoding} onChange={(v) => set({ encoding: v })} options={ENCODINGS} />
      </div>
      <div className="row">
        <span>断帧间隔</span>
        <Stepper value={r.gapMs} min={1} max={5000} onChange={(n) => set({ gapMs: n })} />
        <span className="unit">ms</span>
      </div>
    </section>
  );
}

export function SendCard() {
  const { active, patchSession } = useStore();
  if (!active) return null;
  const s = active.send;
  const set = (patch: Partial<typeof s>) =>
    patchSession(active.id, (x) => ({ ...x, send: { ...x.send, ...patch } }));

  return (
    <section className="card grow">
      <div className="card-h">
        <h4>发送</h4>
      </div>
      <div className="grid2">
        <Switch checked={s.hex} onChange={(v) => set({ hex: v })} label="HEX 发送" />
        <Switch checked={s.timer} onChange={(v) => set({ timer: v })} label="定时发送" />
      </div>
      <div className="row">
        <span>结尾</span>
        <Select
          value={s.eol}
          onChange={(v) => set({ eol: v })}
          options={[
            { value: '', label: '无' },
            { value: '\\r\\n', label: '\\r\\n' },
            { value: '\\n', label: '\\n' },
            { value: '\\r', label: '\\r' },
          ]}
        />
      </div>
      <div className="row">
        <span>循环间隔</span>
        <Stepper value={s.loopMs} min={10} max={60000} step={50} onChange={(n) => set({ loopMs: n })} />
        <span className="unit">ms</span>
      </div>
      <div className="hint">
        HEX 发送同样追加结尾字节（\r\n → 0D 0A）；循环间隔同时用于「定时发送」与右侧的「循环发送」。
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

/** 一个颜色选择项：色块 + 标签 */
function ColorField({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <label className="color-field">
      <input
        type="color"
        className="color-input"
        value={value}
        title={label}
        onChange={(e) => onChange(e.target.value)}
      />
      <span className="slider-lbl">{label}</span>
    </label>
  );
}

export function ConfigPage() {
  const { settings, updateSettings } = useStore();
  const [colorText, setColorText] = useState(settings.accent);

  /* 当前参数与哪个预设完全一致；改过任一项就是自定义 */
  const activePreset = STYLE_PRESETS.find((p) => DENSITY_KEYS.every((k) => settings[k] === p.values[k]))?.id;

  const set = (patch: Partial<Settings>) => updateSettings(patch);

  return (
    <section className="card cfg-card">
      <div className="card-h">
        <h4>配置</h4>
        <span className="card-sub">改动即时生效，并写入配置文件</span>
      </div>

      <div className="cfg">
        <div className="cfg-grid">
          <section className="cfg-sec wide">
            <h5>风格预设</h5>
            <div className="style-cards">
              {STYLE_PRESETS.map((st) => (
                <button
                  key={st.id}
                  type="button"
                  className={`style-card ${activePreset === st.id ? 'on' : ''}`}
                  onClick={() => updateSettings({ ...st.values })}
                >
                  <b>{st.name}</b>
                  <span>{st.desc}</span>
                </button>
              ))}
            </div>
            <div className="hint">
              预设只是把下面这批参数一次写好；手动调整任意一项后会显示为「自定义」。
              当前：{activePreset ? STYLE_PRESETS.find((p) => p.id === activePreset)?.name : '自定义'}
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
                  onClick={() => {
                    setColorText(c);
                    updateSettings({ accent: c });
                  }}
                />
              ))}
            </div>
            <div className="cfg-inline">
              <input
                type="color"
                className="color-input"
                value={settings.accent}
                onChange={(e) => {
                  setColorText(e.target.value);
                  updateSettings({ accent: e.target.value });
                }}
              />
              <span className="unit">{colorText}</span>
            </div>
          </section>

          <section className="cfg-sec">
            <h5>圆角</h5>
            <div className="radius-wrap">
              <input
                type="range"
                className="slider"
                min={0}
                max={RADIUS_MAX}
                step={1}
                value={settings.radius}
                aria-label="圆角半径"
                onChange={(e) => updateSettings({ radius: Number(e.target.value) })}
              />
              <span className="unit radius-val">{settings.radius}px</span>
            </div>
            <div className="chips">
              {RADII.map((r) => (
                <button
                  key={r}
                  type="button"
                  className={`chip ${settings.radius === r ? 'on' : ''}`}
                  onClick={() => updateSettings({ radius: r })}
                >
                  {r}px
                </button>
              ))}
            </div>
          </section>

          <section className="cfg-sec">
            <h5>外观</h5>
            <div className="seg">
              <button
                type="button"
                className={settings.theme === 'light' ? 'on' : ''}
                onClick={() => updateSettings({ theme: 'light' })}
              >
                浅色
              </button>
              <button
                type="button"
                className={settings.theme === 'dark' ? 'on' : ''}
                onClick={() => updateSettings({ theme: 'dark' })}
              >
                暗色
              </button>
            </div>
            <div className="hint">卡片、日志与弹窗的底色一并跟随。</div>
          </section>

          <section className="cfg-sec wide">
            <h5>日志标签配色</h5>
            <div className="sw-grid">
              <ColorField label="TX 标签" value={settings.tagTxFg} onChange={(v) => set({ tagTxFg: v })} />
              <ColorField label="RX 标签" value={settings.tagRxFg} onChange={(v) => set({ tagRxFg: v })} />
              <ColorField label="SYS 标签" value={settings.tagSysFg} onChange={(v) => set({ tagSysFg: v })} />
              <ColorField label="LF/CR 文字" value={settings.invisTagFg} onChange={(v) => set({ invisTagFg: v })} />
              <ColorField label="LF/CR 底色" value={settings.invisTagBg} onChange={(v) => set({ invisTagBg: v })} />
            </div>
            <div className="hint">
              TX/RX/SYS 控制方向标签文字色；LF/CR/TAB 等不可见字符标签使用「LF/CR 文字」与「LF/CR 底色」。
            </div>
          </section>

          <section className="cfg-sec wide">
            <h5>间距与密度</h5>
            <div className="cfg-grid dense">
              <SliderRow label="控件高度" value={settings.ctlH} min={24} max={40} unit="px" onChange={(n) => set({ ctlH: n })} />
              <SliderRow label="卡片间距" value={settings.gap} min={4} max={20} unit="px" onChange={(n) => set({ gap: n })} />
              <SliderRow label="分栏间距" value={settings.paneGap} min={4} max={14} unit="px" onChange={(n) => set({ paneGap: n })} />
              <SliderRow label="表单行距" value={settings.rowGap} min={4} max={18} unit="px" onChange={(n) => set({ rowGap: n })} />
              <SliderRow label="日志行圆角" value={settings.logRadius} min={0} max={12} unit="px" onChange={(n) => set({ logRadius: n })} />
              <SliderRow label="日志行内距" value={settings.logPadY} min={0} max={6} unit="px" onChange={(n) => set({ logPadY: n })} />
              <SliderRow
                label="日志字号"
                value={settings.logFontSize}
                min={10}
                max={20}
                step={0.5}
                unit="px"
                onChange={(n) => set({ logFontSize: n })}
              />
            </div>
          </section>

          <section className="cfg-sec wide">
            <h5>细节</h5>
            <div className="sw-grid">
              <Switch checked={settings.cardBorder} onChange={(v) => set({ cardBorder: v })} label="卡片描边" />
              <Switch checked={settings.cardShadow} onChange={(v) => set({ cardShadow: v })} label="卡片阴影" />
              <Switch checked={settings.logTint} onChange={(v) => set({ logTint: v })} label="日志整行淡色底" />
              <Switch checked={settings.tagSolid} onChange={(v) => set({ tagSolid: v })} label="方向标签实底" />
              <Switch checked={settings.pillButtons} onChange={(v) => set({ pillButtons: v })} label="胶囊按钮" />
            </div>
          </section>
        </div>

        <div className="cfg-actions">
          <button
            type="button"
            className="btn sm ghost"
            onClick={() => {
              setColorText('#5b4be0');
              updateSettings({ ...STYLE_PRESETS[2].values, accent: '#5b4be0', radius: 14, theme: 'light' });
            }}
          >
            恢复默认
          </button>
        </div>
      </div>
    </section>
  );
}
