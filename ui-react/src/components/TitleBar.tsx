import { useState } from 'react';
import { api } from '../ipc';
import { useStore } from '../store';
import { ShortcutsDialog, type ShortcutRow } from './ui';

/** 应用图标标记：字母 S 走数字方波折线（与 src-tauri/icons/icon.svg 同一造型） */
function LogoMark() {
  return (
    <svg className="logo-mark" viewBox="120 120 272 272" aria-hidden="true">
      <path
        d="M344 158 H176 V256 H336 V354 H168"
        fill="none"
        stroke="currentColor"
        strokeWidth={62}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

const SHORTCUT_ROWS: ShortcutRow[] = [
  { label: '新建接口会话', combos: [['Ctrl', 'N']] },
  { label: '暂停 / 继续显示', combos: [['Ctrl', 'P']] },
  { label: '聚焦搜索', combos: [['Ctrl', 'F']] },
  { label: '清空日志', combos: [['Ctrl', 'L']] },
  { label: '停止循环 / 定时发送', combos: [['Esc']] },
  { label: '发送内容', combos: [['Ctrl', 'Enter']] },
  { label: '打开 / 关闭配置页', combos: [['Ctrl', ',']] },
  { label: '切换侧边栏', combos: [['Ctrl', '\\']] },
  { label: '日志字号', combos: [['Ctrl', '滚轮']] },
  { label: '重命名选项卡', combos: [['双击']] },
];

export function TitleBar() {
  const { active, settings, updateSettings } = useStore();
  const [scOpen, setScOpen] = useState(false);
  const status = active?.status ?? 'idle';
  const text = !active || status === 'idle'
    ? '未连接'
    : status === 'waiting'
      ? `监听中 · ${active.label}`
      : `已连接 · ${active.label}`;

  return (
    <div className="titlebar" data-tauri-drag-region>
      <div className="tb-left" data-tauri-drag-region>
        <span className="logo">
          <LogoMark />
        </span>
        <span className="title">SerialTools</span>
        <span className="sub">串口 / 网络调试</span>
      </div>
      <div
        className={`pill ${status === 'connected' ? 'on' : status === 'waiting' ? 'busy' : ''}`}
        data-tauri-drag-region
      >
        <i />
        <span>{text}</span>
      </div>
      <div className="spacer" data-tauri-drag-region />
      <button type="button" className="tb-btn" title="快捷键指引" onClick={() => setScOpen(true)}>
        ⌨
      </button>
      <button
        type="button"
        className={`tb-btn ${settings.sideCollapsed ? 'on' : ''}`}
        title={settings.sideCollapsed ? '展开侧边栏' : '收起侧边栏（Ctrl+\）'}
        onClick={() => updateSettings({ sideCollapsed: !settings.sideCollapsed })}
      >
        ◧
      </button>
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
      <ShortcutsDialog open={scOpen} onClose={() => setScOpen(false)} rows={SHORTCUT_ROWS} />
    </div>
  );
}
