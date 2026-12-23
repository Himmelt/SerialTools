import { useState, type ReactNode } from 'react';
import { useStore } from '../store';
import type { Session, Tab } from '../types';
import { AddIcon, DeleteIcon, GlobeIcon, HistoryIcon, PlugIcon, SettingsIcon } from './icons';
import { ConfirmDialog } from './ui';

export function displayName(s: Session): string {
  const custom = s.customName?.trim();
  if (custom) return custom;
  if (s.tab === 'serial') return s.params.serial.port || s.name;
  const p = s.params.net;
  if (p.mode === 'udp') return `UDP :${p.port}`;
  if (p.mode === 'tcp-server') return `监听 :${p.port}`;
  return `TCP :${p.port}`;
}

const ICON: Record<Tab, ReactNode> = { serial: <PlugIcon />, net: <GlobeIcon /> };

export function Sidebar() {
  const {
    sessions,
    activeId,
    page,
    setPage,
    setActive,
    addSession,
    closeSession,
    patchSession,
    settings,
  } = useStore();
  const [pending, setPending] = useState<Session | null>(null);
  const [editing, setEditing] = useState<{ id: string; value: string } | null>(null);

  const startRename = (s: Session) => {
    if (settings.sideCollapsed) return; // 收起态只显示图标，没有放输入框的地方
    setEditing({ id: s.id, value: displayName(s) });
  };

  const commitRename = () => {
    if (!editing) return;
    const v = editing.value.trim();
    /* 清空则回到按端口/模式自动生成的标签 */
    patchSession(editing.id, { customName: v || undefined });
    setEditing(null);
  };

  const requestClose = (s: Session, force = false) => {
    if (force) {
      void closeSession(s.id);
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
      <div className="card-h">
        <h4>接口</h4>
      </div>

      <div className="sess-list">
        {sessions.map((s) => {
          if (editing?.id === s.id) {
            return (
              <div key={s.id} className="sess editing">
                <span className="ico">{ICON[s.tab]}</span>
                <input
                  className="sess-input"
                  autoFocus
                  value={editing.value}
                  maxLength={24}
                  onChange={(e) => setEditing({ id: s.id, value: e.target.value })}
                  onFocus={(e) => e.currentTarget.select()}
                  onBlur={commitRename}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      commitRename();
                    } else if (e.key === 'Escape') {
                      e.preventDefault();
                      setEditing(null);
                    }
                  }}
                />
              </div>
            );
          }
          return (
            <button
              key={s.id}
              type="button"
              className={`sess ${s.id === activeId && page === 'session' ? 'on' : ''} ${
                s.status === 'connected' ? 'live' : s.status === 'waiting' ? 'wait' : ''
              }`}
              title={`${displayName(s)}（双击改名）`}
              onClick={() => setActive(s.id)}
              onDoubleClick={() => startRename(s)}
            >
              <span className="ico">{ICON[s.tab]}</span>
              <span className="name">{displayName(s)}</span>
              <span className="dot" />
              <span
                className="x"
                title="关闭选项卡（Ctrl+点击直接关闭）"
                onClick={(e) => {
                  e.stopPropagation();
                  requestClose(s, e.ctrlKey);
                }}
                onDoubleClick={(e) => e.stopPropagation()}
              >
                <DeleteIcon />
              </span>
            </button>
          );
        })}
        <button type="button" className="sess add" title="新建接口会话" onClick={addSession}>
          <span className="ico"><AddIcon /></span>
          <span className="name">新建接口会话</span>
        </button>
      </div>

      <div className="side-bottom">
        <button
          type="button"
          className={`sess ${page === 'history' ? 'on' : ''}`}
          title="历史日志与录制"
          onClick={() => setPage(page === 'history' ? 'session' : 'history')}
        >
          <span className="ico"><HistoryIcon /></span>
          <span className="name">历史</span>
        </button>
        <button
          type="button"
          className={`sess ${page === 'config' ? 'on' : ''}`}
          title="设置"
          onClick={() => setPage(page === 'config' ? 'session' : 'config')}
        >
          <span className="ico"><SettingsIcon /></span>
          <span className="name">设置</span>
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
