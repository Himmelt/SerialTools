import { useState } from 'react';
import { useStore } from '../store';
import type { NetMode, StyleId } from '../types';
import { Select, Stepper, Switch } from './ui';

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

  const portOptions = ports.map((p) => ({ value: p.name, label: p.desc ? `${p.name} · ${p.desc}` : p.name }));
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
            <Select
              value={serial.port}
              onChange={(v) => patchParams(active.id, 'serial', { port: v })}
              options={portOptions}
              placeholder="未检测到串口"
            />
            <button type="button" className="btn sm ghost" onClick={refreshPorts}>
              刷新
            </button>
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
            <span>主机</span>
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
          {isUdp && (
            <>
              <div className="row">
                <span>本地端口</span>
                <Stepper
                  value={net.localPort}
                  min={0}
                  max={65535}
                  onChange={(n) => patchParams(active.id, 'net', { localPort: n })}
                />
              </div>
              <Switch
                checked={net.replyToSource}
                onChange={(v) => patchParams(active.id, 'net', { replyToSource: v })}
                label="回复最近来源"
              />
            </>
          )}
          {net.mode === 'tcp-server' && !net.host.trim() && (
            <div className="hint">未填主机时监听所有网卡（0.0.0.0）</div>
          )}
          {isUdp && <div className="hint">本地端口填 0 由系统分配，连接后会显示实际端口</div>}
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
      <div className="hint">循环间隔同时用于「定时发送」与右侧的「循环发送」。</div>
    </section>
  );
}

const ACCENTS = ['#2563eb', '#5b4be0', '#0f766e', '#e11d74', '#ea580c', '#334155'];
const RADII = [0, 6, 10, 14, 18];
const STYLES: Array<{ id: StyleId; name: string; desc: string }> = [
  { id: 'v1', name: '极简白', desc: '无描边、阴影分层，日志用文字色区分方向' },
  { id: 'v2', name: '柔和靛紫', desc: '圆润留白，日志整行淡色底，胶囊按钮' },
  { id: 'v3', name: '石墨高对比', desc: '细描边、紧凑，方向标签为实底方块' },
];

export function ConfigPage() {
  const { settings, updateSettings } = useStore();
  const [colorText, setColorText] = useState(settings.accent);

  return (
    <section className="card grow">
      <div className="card-h">
        <h4>配置</h4>
      </div>
      <div className="cfg">
        <div className="cfg-row">
          <span>风格</span>
          <div className="style-cards">
            {STYLES.map((st) => (
              <button
                key={st.id}
                type="button"
                className={`style-card ${settings.style === st.id ? 'on' : ''}`}
                onClick={() => updateSettings({ style: st.id })}
              >
                <b>{st.name}</b>
                <span>{st.desc}</span>
              </button>
            ))}
          </div>
        </div>

        <div className="cfg-row">
          <span>主题色</span>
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
          <input
            type="color"
            className="color-input"
            value={settings.accent}
            onChange={(e) => {
              setColorText(e.target.value);
              updateSettings({ accent: e.target.value });
            }}
          />
        </div>
        <div className="hint">当前主题色 {colorText}</div>

        <div className="cfg-row">
          <span>圆角</span>
          <Stepper value={settings.radius} min={0} max={24} onChange={(n) => updateSettings({ radius: n })} />
          <span className="unit">px</span>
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

        <div className="cfg-row">
          <span>外观</span>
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
        </div>

        <div className="cfg-actions">
          <button
            type="button"
            className="btn sm ghost"
            onClick={() => {
              setColorText('#5b4be0');
              updateSettings({ style: 'v2', accent: '#5b4be0', radius: 14, theme: 'light' });
            }}
          >
            恢复默认
          </button>
        </div>
      </div>
    </section>
  );
}
