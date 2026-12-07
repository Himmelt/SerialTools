import { useState } from 'react';
import { useStore } from '../store';
import type { Session, Tab } from '../types';
import { ConfirmDialog } from './ui';

export function displayName(s: Session): string {
  if (s.tab === 'serial') return s.params.serial.port || s.name;
  const p = s.params.net;
  if (p.mode === 'udp') return `UDP :${p.port}`;
  if (p.mode === 'tcp-server') return `监听 :${p.port}`;
  return `TCP :${p.port}`;
}

const ICON: Record<Tab, string> = { serial: '◈', net: '⇄' };

export function Sidebar() {
  const {
    sessions,
    activeId,
    page,
    setPage,
    setActive,
    addSession,
    closeSession,
    settings,
    updateSettings,
    toast,
  } = useStore();
  const [pending, setPending] = useState<Session | null>(null);

  const requestClose = (s: Session) => {
    if (sessions.length <= 1) {
      toast('至少保留一个选项卡');
      return;
    }
    if (s.status !== 'idle') {
      setPending(s);
      return;
    }
    void closeSession(s.id);
  };

  return (
    <aside className="side">
      <div className="side-top">
        <span className="cap">接口</span>
        <span className="spacer" />
        <button
          type="button"
          className="icon-btn"
          title={settings.sideCollapsed ? '展开侧栏' : '收起侧栏'}
          onClick={() => updateSettings({ sideCollapsed: !settings.sideCollapsed })}
        >
          ◧
        </button>
      </div>

      <div className="sess-list">
        {sessions.map((s) => (
          <button
            key={s.id}
            type="button"
            className={`sess ${s.id === activeId && page === 'session' ? 'on' : ''} ${
              s.status === 'connected' ? 'live' : s.status === 'waiting' ? 'wait' : ''
            }`}
            title={displayName(s)}
            onClick={() => setActive(s.id)}
          >
            <span className="ico">{ICON[s.tab]}</span>
            <span className="name">{displayName(s)}</span>
            <span className="dot" />
            <span
              className="x"
              title="关闭选项卡"
              onClick={(e) => {
                e.stopPropagation();
                requestClose(s);
              }}
            >
              ×
            </span>
          </button>
        ))}
        <button type="button" className="sess add" title="新建接口会话" onClick={addSession}>
          +
        </button>
      </div>

      <div className="side-bottom">
        <button
          type="button"
          className={`sess ${page === 'config' ? 'on' : ''}`}
          title="配置"
          onClick={() => setPage(page === 'config' ? 'session' : 'config')}
        >
          <span className="ico">⚙</span>
          <span className="name">配置</span>
        </button>
      </div>

      <ConfirmDialog
        open={!!pending}
        title="强制关闭选项卡？"
        description={`「${pending ? displayName(pending) : ''}」仍处于${
          pending?.status === 'waiting' ? '监听中' : '连接'
        }状态。关闭选项卡会先断开连接。`}
        confirmText="断开并关闭"
        cancelText="取消"
        danger
        onCancel={() => setPending(null)}
        onConfirm={() => {
          const id = pending?.id;
          setPending(null);
          if (id) void closeSession(id);
        }}
      />
    </aside>
  );
}
