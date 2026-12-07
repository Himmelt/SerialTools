import { api } from '../ipc';
import { useStore } from '../store';

export function TitleBar() {
  const { active, settings, updateSettings } = useStore();
  const status = active?.status ?? 'idle';
  const text = !active || status === 'idle'
    ? '未连接'
    : status === 'waiting'
      ? `监听中 · ${active.label}`
      : `已连接 · ${active.label}`;

  return (
    <div className="titlebar" data-tauri-drag-region>
      <div className="tb-left" data-tauri-drag-region>
        <span className="logo">◆</span>
        <span className="title">SerialTools</span>
        <span className="sub">串口 / 网络调试</span>
      </div>
      <div className={`pill ${status === 'connected' ? 'on' : status === 'waiting' ? 'busy' : ''}`}>
        <i />
        <span>{text}</span>
      </div>
      <div className="spacer" data-tauri-drag-region />
      <div className="stat">
        RX <b>{active?.rx ?? 0}</b>
      </div>
      <div className="stat">
        TX <b>{active?.tx ?? 0}</b>
      </div>
      <button
        type="button"
        className="tb-btn"
        title="切换浅色 / 暗色"
        onClick={() => updateSettings({ theme: settings.theme === 'light' ? 'dark' : 'light' })}
      >
        ◐
      </button>
      <span className="tb-sep" />
      <button type="button" className="tb-btn winbtn" title="最小化" onClick={() => void api.winMinimize()}>
        ─
      </button>
      <button
        type="button"
        className="tb-btn winbtn"
        title="最大化 / 还原"
        onClick={() => void api.winToggleMaximize()}
      >
        ▢
      </button>
      <button type="button" className="tb-btn winbtn close" title="关闭" onClick={() => void api.winClose()}>
        ✕
      </button>
    </div>
  );
}
