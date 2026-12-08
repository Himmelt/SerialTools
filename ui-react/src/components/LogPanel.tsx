import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { api } from '../ipc';
import { useStore } from '../store';
import { displayName } from './Sidebar';
import { PANE, type LogLine } from '../types';
import { fmtTs } from '../utils';

function body(line: LogLine, hex: boolean): string {
  if (line.dir === 'sys') return line.text;
  return hex ? line.hexText : line.text;
}

/** 不可见字符 → 可读标签（CR/LF/TAB/NUL/ESC/BEL/0xHH） */
function invisParts(text: string): Array<{ tag: boolean; text: string }> {
  const out: Array<{ tag: boolean; text: string }> = [];
  let buf = '';
  for (const ch of text) {
    const code = ch.codePointAt(0)!;
    let tag: string | null = null;
    if (ch === '\r') tag = 'CR';
    else if (ch === '\n') tag = 'LF';
    else if (ch === '\t') tag = 'TAB';
    else if (code === 0) tag = 'NUL';
    else if (code === 0x1b) tag = 'ESC';
    else if (code === 7) tag = 'BEL';
    else if (code < 0x20 || code === 0x7f) tag = `0x${code.toString(16).padStart(2, '0').toUpperCase()}`;
    if (tag) {
      if (buf) out.push({ tag: false, text: buf });
      buf = '';
      out.push({ tag: true, text: tag });
    } else {
      buf += ch;
    }
  }
  if (buf) out.push({ tag: false, text: buf });
  return out;
}

/** 用（可能带 g 标志的）正则高亮所有匹配段；re 为 null 时原样返回 */
function highlight(text: string, re: RegExp | null): ReactNode {
  if (!re) return text;
  const out: ReactNode[] = [];
  let last = 0;
  re.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index === re.lastIndex) re.lastIndex++;
    out.push(text.slice(last, m.index));
    out.push(<mark key={out.length}>{text.slice(m.index, m.index + m[0].length)}</mark>);
    last = m.index + m[0].length;
    if (!re.global) break;
  }
  out.push(text.slice(last));
  return out;
}

export function LogPanel() {
  const { active, settings, updateSettings, patchSession, sendDraft, clearLog, toast } = useStore();
  const invis = settings.invis;
  const [query, setQuery] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [useRegex, setUseRegex] = useState(false);
  const [filterOn, setFilterOn] = useState(false);
  const [height, setHeight] = useState(settings.sendHeight);
  const [ctx, setCtx] = useState<{ x: number; y: number; text: string } | null>(null);
  const logsRef = useRef<HTMLDivElement | null>(null);
  const ctxRef = useRef<HTMLDivElement | null>(null);
  const stick = useRef(true);

  useEffect(() => setHeight(settings.sendHeight), [settings.sendHeight]);

  /* 右键菜单：点击别处 / 滚动 / Esc 关闭 */
  useEffect(() => {
    if (!ctx) return;
    const close = () => setCtx(null);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') close();
    };
    window.addEventListener('pointerdown', close);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('pointerdown', close);
      window.removeEventListener('keydown', onKey);
    };
  }, [ctx]);

  const copySelection = async () => {
    const text = ctx?.text;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      toast('已复制选中内容');
    } catch {
      /* WebView 剪贴板 API 不可用时用 execCommand 兜底 */
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
      toast('已复制选中内容');
    }
    setCtx(null);
  };

  const lines = active?.lines ?? [];

  /* Ctrl+P 暂停 / 继续显示（数据不丢，恢复后一次性补齐） */
  const togglePause = () => {
    if (!active) return;
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, paused: !s.recv.paused } }));
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'p') {
        e.preventDefault();
        togglePause();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  /* 日志字号设置变化时应用（Ctrl+滚轮即时调整） */
  useEffect(() => {
    const el = logsRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      const next = Math.min(20, Math.max(10, settings.logFontSize + (e.deltaY < 0 ? 0.5 : -0.5)));
      if (next !== settings.logFontSize) updateSettings({ logFontSize: next });
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [settings.logFontSize, updateSettings]);

  /* 导出默认名：[端口] 日期_时间.txt，避免每次导出都撞名 */
  const exportDefaultName = () => {
    const label = active ? displayName(active) : 'log';
    const safe = label.replace(/[\\/:*?"<>|]/g, '_').slice(0, 24) || 'log';
    const d = new Date();
    const pad = (n: number) => String(n).padStart(2, '0');
    const ts = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}_${pad(d.getHours())}${pad(
      d.getMinutes()
    )}${pad(d.getSeconds())}`;
    return `[${safe}] ${ts}.log`;
  };
  const q = query.trim();

  /* 统一匹配器：普通文本转义、全字加 \b、正则原样；非法正则回退普通文本 */
  const searchRe = useMemo(() => {
    if (!q) return null;
    let src = useRegex ? q : q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    if (wholeWord) src = `\\b(?:${src})\\b`;
    try {
      return new RegExp(src, caseSensitive ? 'g' : 'gi');
    } catch {
      return undefined;
    }
  }, [q, caseSensitive, wholeWord, useRegex]);
  const regexBad = useRegex && !!q && searchRe === undefined;

  const matchLine = (text: string): boolean => {
    if (!searchRe) return true;
    searchRe.lastIndex = 0;
    return searchRe.test(text);
  };

  useEffect(() => {
    const el = logsRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [lines.length, active?.id]);

  const visible = useMemo(() => {
    const all = lines.map((line) => ({ line }));
    if (q && filterOn && searchRe) {
      return all.filter(({ line }) => matchLine(body(line, !!active?.recv.hex)));
    }
    return all;
  }, [lines, q, filterOn, searchRe, active?.recv.hex]);

  const toggleRecord = async () => {
    if (!active) return;
    try {
      if (active.recPath) {
        await api.logRecordStop(active.id);
        patchSession(active.id, { recPath: undefined });
        toast('录制已停止并保存');
      } else {
        const d = new Date();
        const pad = (n: number) => String(n).padStart(2, '0');
        const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(
          d.getMinutes()
        )}-${pad(d.getSeconds())}`;
        const path = await api.logRecordStart(active.id, stamp);
        patchSession(active.id, { recPath: path });
        toast(`录制中：${path}`);
      }
    } catch (e) {
      toast(`录制失败：${String(e)}`);
    }
  };

  /* 导出 = 复制该会话的自动记录文件（内容与界面同步落盘，不受缓冲行数限制） */
  const exportLog = async () => {
    if (!active) return;
    try {
      const path = await api.pickSavePath(exportDefaultName());
      if (!path) return;
      const n = await api.logExportCopy(active.id, path);
      toast(`已导出 ${(n / 1024).toFixed(1)} KB`);
    } catch (e) {
      toast(`导出失败：${String(e)}`);
    }
  };

  /* 用系统文件关联打开自动记录的日志文件 */
  const revealLog = async () => {
    if (!active) return;
    try {
      await api.logReveal(active.id);
    } catch (e) {
      toast(String(e).replace(/^Error:\s*/, ''));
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
        <div className={`searchbox ${regexBad ? 'bad' : ''}`}>
          <input
            className="input"
            placeholder="搜索当前会话内容…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          <div className="search-toggles">
            <button
              type="button"
              className={`sbtn ${caseSensitive ? 'on' : ''}`}
              title="区分大小写"
              onClick={() => setCaseSensitive((v) => !v)}
            >
              Aa
            </button>
            <button
              type="button"
              className={`sbtn ${wholeWord ? 'on' : ''}`}
              title="全字匹配"
              onClick={() => setWholeWord((v) => !v)}
            >
              ab
            </button>
            <button
              type="button"
              className={`sbtn ${useRegex ? 'on' : ''}`}
              title={regexBad ? '正则表达式无效，已按普通文本搜索' : '正则表达式'}
              onClick={() => setUseRegex((v) => !v)}
            >
              .*
            </button>
          </div>
        </div>
        <button
          type="button"
          className={`btn sm ${filterOn ? 'primary' : 'ghost'}`}
          title="筛选：开启后只显示匹配的行"
          disabled={!q}
          onClick={() => setFilterOn((v) => !v)}
        >
          筛选
        </button>

        {active.recv.paused && active.pendingCount > 0 && (
          <span className="pause-info">已暂停 · {active.pendingCount} 条待显示</span>
        )}
        <div className="spacer" />
        <button
          type="button"
          className={`btn sm ${active.recv.paused ? 'primary' : 'ghost'}`}
          title="暂停 / 继续显示（Ctrl+P）；数据仍会接收，恢复后补齐"
          onClick={togglePause}
        >
          {active.recv.paused ? '继续' : '暂停'}
        </button>
        <button
          type="button"
          className={`ibtn ${active.recv.paused ? 'on' : ''}`}
          title="清空日志（Ctrl+L）"
          onClick={() => clearLog(active.id)}
        >
          <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round">
            <path d="M4 6h9M4 11h5M4 16h6" />
            <path d="M13.5 12.5l6 6M19.5 12.5l-6 6" />
          </svg>
        </button>
        <button
          type="button"
          className={`ibtn ${active.recv.wrap ? 'on' : ''}`}
          title="自动换行：关闭时超长行水平滚动"
          onClick={() => patchSession(active.id, (s2) => ({ ...s2, recv: { ...s2.recv, wrap: !s2.recv.wrap } }))}
        >
          <span className="wrap-glyph">
            <span className="wrap-ab">ab</span>
            <svg viewBox="0 0 12 11" width="11" height="10" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
              <path d="M2.5 1v4.5a2 2 0 0 0 2 2h5" />
              <path d="M7.5 5.5l2.2 2-2.2 2" />
            </svg>
          </span>
        </button>
        <button
          type="button"
          className={`ibtn ${invis ? 'on' : ''}`}
          title="显示不可见字符（收发共用：CR/LF/TAB 等）"
          onClick={() => updateSettings({ invis: !invis })}
        >
          <span className="invis-glyph">¶</span>
        </button>
        <button
          type="button"
          className={`ibtn ${active.recv.ts ? 'on' : ''}`}
          title="显示时间戳"
          onClick={() => patchSession(active.id, (s2) => ({ ...s2, recv: { ...s2.recv, ts: !s2.recv.ts } }))}
        >
          <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="9" />
            <path d="M12 7v5l3.5 2" />
          </svg>
        </button>
        <button type="button" className="btn ghost sm" onClick={() => void exportLog()}>
          导出
        </button>
        <button
          type="button"
          className="btn ghost sm"
          title="用系统关联程序打开自动记录的日志文件"
          onClick={() => void revealLog()}
        >
          查看
        </button>
        <button
          type="button"
          className={`btn sm ${active.recPath ? 'primary' : 'ghost'}`}
          title={active.recPath ? `停止录制（${active.recPath}）` : '开始录制到独立文件'}
          onClick={() => void toggleRecord()}
        >
          {active.recPath ? '停止录制' : '录制'}
        </button>
      </div>

      <div
        className={`logs ${active.recv.wrap ? '' : 'nowrap'}`}
        ref={logsRef}
        style={{ fontSize: settings.logFontSize }}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          const sel = window.getSelection();
          const text = sel?.toString() ?? '';
          if (!text) return;
          setCtx({ x: e.clientX, y: e.clientY, text });
        }}
      >
        {visible.map(({ line: l }) => (
          <div key={l.id} className={`ln ${l.dir}`}>
            <span className="ts">{active.recv.ts ? fmtTs(l.ts) : ''}</span>
            <span className="tag">{l.dir.toUpperCase()}</span>
            <span className="txt">
              {invis
                ? [...invisParts(body(l, active.recv.hex)), ...invisParts(l.eol ?? '')].map((seg, i) =>
                    seg.tag ? (
                      <span
                        key={i}
                        className="invis-tag"
                        style={{ color: settings.invisTagFg, background: settings.invisTagBg }}
                      >
                        {seg.text}
                      </span>
                    ) : (
                      <span key={i}>{highlight(seg.text, searchRe ?? null)}</span>
                    )
                  )
                : highlight(body(l, active.recv.hex) + (l.eol ?? ''), searchRe ?? null)}
            </span>
          </div>
        ))}
      </div>

      {ctx && (
        <div
          ref={ctxRef}
          className="ctx-menu"
          style={{ left: ctx.x, top: ctx.y }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          <button type="button" onClick={() => void copySelection()}>
            复制
          </button>
        </div>
      )}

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
