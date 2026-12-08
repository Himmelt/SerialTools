import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { api } from '../ipc';
import { useStore } from '../store';
import { PANE, type LogLine } from '../types';
import { fmtTs } from '../utils';

function body(line: LogLine, hex: boolean): string {
  if (line.dir === 'sys') return line.text;
  return hex ? line.hexText : line.text;
}

function highlight(text: string, q: string): ReactNode {
  if (!q) return text;
  const idx = text.toLowerCase().indexOf(q);
  if (idx < 0) return text;
  return (
    <>
      {text.slice(0, idx)}
      <mark>{text.slice(idx, idx + q.length)}</mark>
      {highlight(text.slice(idx + q.length), q)}
    </>
  );
}

export function LogPanel() {
  const { active, settings, updateSettings, patchSession, sendDraft, clearLog, toast } = useStore();
  const [query, setQuery] = useState('');
  const [height, setHeight] = useState(settings.sendHeight);
  const logsRef = useRef<HTMLDivElement | null>(null);
  const stick = useRef(true);

  useEffect(() => setHeight(settings.sendHeight), [settings.sendHeight]);

  const lines = active?.lines ?? [];
  const q = query.trim().toLowerCase();

  useEffect(() => {
    const el = logsRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [lines.length, active?.id]);

  const visible = useMemo(
    () => (q ? lines.filter((l) => body(l, !!active?.recv.hex).toLowerCase().includes(q)) : lines),
    [lines, q, active?.recv.hex]
  );

  const exportLog = async () => {
    if (!active) return;
    const content = lines
      .map((l) => `${active.recv.ts ? fmtTs(l.ts) : ''}\t${l.dir.toUpperCase()}\t${body(l, active.recv.hex)}`)
      .join('\n');
    try {
      const path = await api.pickSavePath('serial-log.txt');
      if (!path) return;
      await api.saveLog(path, content);
      toast(`已导出 ${lines.length} 行`);
    } catch (e) {
      toast(`导出失败：${String(e)}`);
    }
  };

  const startDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const logs = logsRef.current;
    if (!logs) return;
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('drag');

    const startY = e.clientY;
    const startH = height;
    /* 日志区 + 发送框的可分配总高，夹紧后两边都留得住最小高度 */
    const total = logs.offsetHeight + height;
    const max = Math.max(PANE.sendMinH, total - PANE.logMinH);
    let next = startH;

    const onMove = (ev: PointerEvent) => {
      next = Math.round(Math.min(max, Math.max(PANE.sendMinH, startH - (ev.clientY - startY))));
      setHeight(next);
    };
    const onUp = (ev: PointerEvent) => {
      handle.releasePointerCapture(ev.pointerId);
      handle.classList.remove('drag');
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      updateSettings({ sendHeight: next });
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  };

  if (!active) return null;

  return (
    <div className="col mid">
      <div className="toolbar">
        <input
          className="input"
          placeholder="搜索当前会话内容…"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {active.recv.paused && active.pendingCount > 0 && (
          <span className="pause-info">已暂停 · {active.pendingCount} 条待显示</span>
        )}
        <div className="spacer" />
        <button type="button" className="btn ghost sm" onClick={() => clearLog(active.id)}>
          清空
        </button>
        <button type="button" className="btn ghost sm" onClick={() => void exportLog()}>
          导出日志
        </button>
      </div>

      <div
        className="logs"
        ref={logsRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
        }}
      >
        {visible.map((l) => (
          <div key={l.id} className={`ln ${l.dir}`}>
            <span className="ts">{active.recv.ts ? fmtTs(l.ts) : ''}</span>
            <span className="tag">{l.dir.toUpperCase()}</span>
            <span className="txt">{highlight(body(l, active.recv.hex), q)}</span>
          </div>
        ))}
      </div>

      <div
        className="splitter"
        title="上下拖动调节发送框高度；双击恢复默认"
        onPointerDown={startDrag}
        onDoubleClick={() => updateSettings({ sendHeight: 170 })}
      />

      <div className="sendbar" style={{ height }}>
        <textarea
          className="input"
          value={active.draft}
          placeholder="输入要发送的内容；HEX 发送时用空格分隔，如 AA 55 01 02"
          onChange={(e) => patchSession(active.id, { draft: e.target.value })}
          onKeyDown={(e) => {
            if (e.ctrlKey && e.key === 'Enter') {
              e.preventDefault();
              void sendDraft(active.id);
            }
          }}
        />
        <div className="sendopts">
          <span className="io-stats" title={`${active.name} 收发字节数`}>
            RX <b>{active.rx}</b>
            <i>·</i>
            TX <b>{active.tx}</b>
          </span>
          <div className="spacer" />
          <span>Ctrl+Enter 发送</span>
          <button type="button" className="btn primary" onClick={() => void sendDraft(active.id)}>
            发送
          </button>
        </div>
      </div>
    </div>
  );
}
