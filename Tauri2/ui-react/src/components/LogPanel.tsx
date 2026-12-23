import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { api } from '../ipc';
import { useStore } from '../store';
import { displayName } from './Sidebar';
import { PANE, type LogLine } from '../types';
import { comboMatches, errText, fmtTs } from '../utils';
import { computeVirtualWindow } from '../virtual';
import { ExportDialog, defaultExportOptions, formToExportOptions, type ExportForm } from './ExportDialog';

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

/** 工具栏图标：微软官方 Fluent / Office 365 SVG 原路径 */
function OfficeIcon({ children }: { children: ReactNode }) {
  return (
    <svg viewBox="0 0 20 20" width="18" height="18" fill="currentColor" aria-hidden="true">
      {children}
    </svg>
  );
}
/* Office 365 / Segoe MDL2 Filter（@fluentui/react-icons-mdl2 FilterIcon），漏斗形筛选 */
const FilterIcon = () => (
  <svg viewBox="0 0 2048 2048" width="18" height="18" fill="currentColor" aria-hidden="true">
    <path d="M2048 128v219l-768 768v805H768v-805L0 347V128h2048zm-128 128H128v37l768 768v731h256v-731l768-768v-37z" />
  </svg>
);
/* text_wrap_20_regular */
const WrapIcon = () => (
  <OfficeIcon><path d="M2 4.5c0-.28.22-.5.5-.5h15a.5.5 0 0 1 0 1h-15a.5.5 0 0 1-.5-.5m0 5c0-.28.22-.5.5-.5H16a3 3 0 1 1 0 6h-4.3l.65.65a.5.5 0 0 1-.7.7l-1.5-1.5a.5.5 0 0 1 0-.7l1.5-1.5a.5.5 0 0 1 .7.7l-.64.65H16a2 2 0 1 0 0-4H2.5a.5.5 0 0 1-.5-.5m0 5c0-.28.22-.5.5-.5h5a.5.5 0 0 1 0 1h-5a.5.5 0 0 1-.5-.5" /></OfficeIcon>
);
/* eye_20_regular */
const InvisIcon = () => (
  <OfficeIcon><path d="M3.26 11.6A7 7 0 0 1 10 6c3.2 0 6.06 2.33 6.74 5.6a.5.5 0 0 0 .98-.2A8 8 0 0 0 10 5a8 8 0 0 0-7.72 6.4.5.5 0 0 0 .98.2M10 8a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7m-2.5 3.5a2.5 2.5 0 1 1 5 0 2.5 2.5 0 0 1-5 0" /></OfficeIcon>
);
/* clock_20_regular */
const ClockIcon = () => (
  <OfficeIcon><path d="M10 2a8 8 0 1 1 0 16 8 8 0 0 1 0-16m0 1a7 7 0 1 0 0 14 7 7 0 0 0 0-14m-.5 2a.5.5 0 0 1 .5.41V10h2.5a.5.5 0 0 1 .09 1H9.5a.5.5 0 0 1-.5-.41V5.5c0-.28.22-.5.5-.5" /></OfficeIcon>
);
/* pause_20_regular */
const PauseIcon = () => (
  <OfficeIcon><path d="M5 2a2 2 0 0 0-2 2v12c0 1.1.9 2 2 2h2a2 2 0 0 0 2-2V4a2 2 0 0 0-2-2zM4 4a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1zm9-2a2 2 0 0 0-2 2v12c0 1.1.9 2 2 2h2a2 2 0 0 0 2-2V4a2 2 0 0 0-2-2zm-1 2a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-2a1 1 0 0 1-1-1z" /></OfficeIcon>
);
/* play_20_regular */
const PlayIcon = () => (
  <OfficeIcon><path d="M17.22 8.69a1.5 1.5 0 0 1 0 2.62l-10 5.5A1.5 1.5 0 0 1 5 15.5v-11A1.5 1.5 0 0 1 7.22 3.2zm-.48 1.75a.5.5 0 0 0 0-.88l-10-5.5A.5.5 0 0 0 6 4.5v11c0 .38.4.62.74.44z" /></OfficeIcon>
);
/* broom_20_regular */
const ClearIcon = () => (
  <OfficeIcon><path d="M17.91 2.18c.2.2.2.51 0 .7l-5.32 5.33a4.5 4.5 0 0 1-.34 6l-.66.66-2.09 3.48a.5.5 0 0 1-.78.1l-7.07-7.08a.5.5 0 0 1 .1-.78L5.22 8.5l.66-.66a4.5 4.5 0 0 1 5.99-.34l5.32-5.32c.2-.2.51-.2.71 0M6.24 8.9l4.95 4.95.36-.35A3.5 3.5 0 1 0 6.6 8.55zm-.78.63L2.8 11.12l6.16 6.17 1.6-2.66z" /></OfficeIcon>
);
/* open_20_regular */
const ViewIcon = () => (
  <OfficeIcon><path d="M6 4a2 2 0 0 0-2 2v8c0 1.1.9 2 2 2h8a2 2 0 0 0 2-2v-2.5a.5.5 0 0 1 1 0V14a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3h2.5a.5.5 0 0 1 0 1zm5-.5c0-.28.22-.5.5-.5h5c.28 0 .5.22.5.5v5a.5.5 0 0 1-1 0V4.7l-4.15 4.15a.5.5 0 0 1-.7-.7L15.29 4H11.5a.5.5 0 0 1-.5-.5" /></OfficeIcon>
);
/* arrow_download_20_regular */
const ExportIcon = () => (
  <OfficeIcon><path d="M15.5 17a.5.5 0 0 1 .09 1H4.5a.5.5 0 0 1-.09-1H15.5M10 2a.5.5 0 0 1 .5.41V14.3l3.64-3.65a.5.5 0 0 1 .64-.06l.07.06c.17.17.2.44.06.63l-.06.07-4.5 4.5a.5.5 0 0 1-.25.14L10 16a.5.5 0 0 1-.4-.2l-4.46-4.45a.5.5 0 0 1 .64-.76l.07.06 3.65 3.64V2.5c0-.27.22-.5.5-.5" /></OfficeIcon>
);
/* record_20_regular */
const RecordIcon = () => (
  <OfficeIcon><path d="M10 14.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9M10 2a8 8 0 1 0 0 16 8 8 0 0 0 0-16m-7 8a7 7 0 1 1 14 0 7 7 0 0 1-14 0" /></OfficeIcon>
);
/* stop_20_filled */
const StopIcon = () => (
  <OfficeIcon><path d="M4.5 3C3.67 3 3 3.67 3 4.5v11c0 .83.67 1.5 1.5 1.5h11c.83 0 1.5-.67 1.5-1.5v-11c0-.83-.67-1.5-1.5-1.5z" /></OfficeIcon>
);

/** 超过该行数才启用虚拟滚动：少量日志全量渲染，避免行高估算带来的滚动偏差 */
const VIRTUAL_THRESHOLD = 200;
/** 可视区上下额外渲染的行数，减少快速滚动时的白屏 */
const OVERSCAN = 16;

export function LogPanel() {
  const {
    active,
    settings,
    updateSettings,
    patchSession,
    sendDraft,
    clearLog,
    toggleRecord,
    recPausedIds,
    toggleRecordPause,
    setPaused,
    toast,
  } = useStore();
  const recv = active?.recv;
  const wrap = recv?.wrap ?? true;
  const ts = recv?.ts ?? true;
  const invis = recv?.invis ?? false;
  const paused = recv?.paused ?? false;
  const recPaused = active ? recPausedIds.includes(active.id) : false;
  const draft = active?.draft ?? '';
  const recPath = active?.recPath;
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
  /* 虚拟滚动：只渲染可视窗口附近的行，避免几千行全量 DOM 拖慢渲染 */
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const scrollRaf = useRef(0);

  useEffect(() => setHeight(settings.sendHeight), [settings.sendHeight]);

  /* 切换 / 新增 / 关闭会话时，搜索与筛选回到默认值（工具栏配置随会话） */
  useEffect(() => {
    setQuery('');
    setCaseSensitive(false);
    setWholeWord(false);
    setUseRegex(false);
    setFilterOn(false);
    stick.current = true;
  }, [active?.id]);

  /* 视口高度随窗口/分栏拖动变化，用 ResizeObserver 跟踪 */
  useEffect(() => {
    const el = logsRef.current;
    if (!el) return;
    const update = () => setViewportH(el.clientHeight);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [active?.id]);

  useEffect(
    () => () => {
      if (scrollRaf.current) cancelAnimationFrame(scrollRaf.current);
    },
    []
  );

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

  /* Ctrl+P 暂停 / 继续显示（暂停期间不显示、不补发；原始数据仍落盘） */
  const togglePause = () => {
    if (!active) return;
    setPaused(active.id, !paused);
  };
  const toggleWrap = () => {
    if (!active) return;
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, wrap: !s.recv.wrap } }));
  };
  const toggleInvis = () => {
    if (!active) return;
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, invis: !s.recv.invis } }));
  };
  const toggleTs = () => {
    if (!active) return;
    patchSession(active.id, (s) => ({ ...s, recv: { ...s.recv, ts: !s.recv.ts } }));
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (comboMatches(e, settings.shortcuts.togglePause)) {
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
    if (el && stick.current) {
      /* 贴底取整：小数 scrollTop 会让整块文字在每次重绘时按新的亚像素相位重栅格化，
         表现为日志行高频上下抖动（见 docs/repro/log-flicker） */
      el.scrollTop = Math.round(el.scrollHeight - el.clientHeight);
      /* 同步窗口起点，避免新行到达时可视窗口还停在旧位置 */
      setScrollTop(el.scrollTop);
    }
  }, [lines.length, active?.id]);

  const visible = useMemo(() => {
    const all = lines.map((line) => ({ line }));
    if (q && filterOn && searchRe) {
      return all.filter(({ line }) => matchLine(body(line, !!recv?.hex)));
    }
    return all;
  }, [lines, q, filterOn, searchRe, recv?.hex]);

  /* 搜索过滤变化时回到顶部，避免停在过滤后已不存在的位置 */
  useEffect(() => {
    const el = logsRef.current;
    if (el) el.scrollTop = 0;
    setScrollTop(0);
  }, [q, filterOn]);

  /* 行高取整：CSS 的 --ln-lh 与虚拟窗口的估算行高必须同源，任一处改了另一处也要改 */
  const lineH = Math.round(settings.logFontSize * 1.55);
  const vlist = useMemo(
    () =>
      computeVirtualWindow(visible.length, scrollTop, viewportH, lineH, {
        threshold: VIRTUAL_THRESHOLD,
        overscan: OVERSCAN,
      }),
    [visible.length, scrollTop, viewportH, lineH]
  );

  const [exportOpen, setExportOpen] = useState(false);

  /* 导出当前会话的自动原始日志库（按对话框选项文本化） */
  const exportLog = async (form: ExportForm, dest: string) => {
    if (!active) return;
    try {
      const out = await api.exportSessionLog(active.id, dest, formToExportOptions(form));
      toast(`已导出 ${(out.bytes / 1024).toFixed(1)} KB（${out.records} 条）`);
    } catch (e) {
      toast(`导出失败：${errText(e)}`);
    }
  };

  /* 用系统文件关联打开自动记录的日志文件（原始库文本化到临时文件） */
  const revealLog = async () => {
    if (!active) return;
    try {
      await api.logReveal(active.id, defaultExportOptions(recv?.encoding ?? 'utf-8'));
    } catch (e) {
      toast(errText(e));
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

  return (
    <div className="col mid">
      <div className="toolbar">
        <div className="toolbar-row">
          <div className={`searchbox ${regexBad ? 'bad' : ''}`}>
            <input
              className="input"
              placeholder="搜索..."
              value={query}
              disabled={!active}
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
            className={`ibtn ${filterOn ? 'on' : ''}`}
            title="筛选：开启后只显示匹配的行"
            disabled={!active || !q}
            onClick={() => setFilterOn((v) => !v)}
          >
            <FilterIcon />
          </button>
          <button
            type="button"
            className={`ibtn ${wrap ? 'on' : ''}`}
            title="自动换行：关闭时超长行水平滚动"
            disabled={!active}
            onClick={toggleWrap}
          >
            <WrapIcon />
          </button>
          <button
            type="button"
            className={`ibtn ${invis ? 'on' : ''}`}
            title="显示不可见字符（收发共用：CR/LF/TAB 等）"
            disabled={!active}
            onClick={toggleInvis}
          >
            <InvisIcon />
          </button>
          <button
            type="button"
            className={`ibtn ${ts ? 'on' : ''}`}
            title="显示时间戳"
            disabled={!active}
            onClick={toggleTs}
          >
            <ClockIcon />
          </button>
          {paused && <span className="pause-info">已暂停显示（原始数据继续记录）</span>}
        </div>
        <div className="toolbar-row actions">
          <button
            type="button"
            className={`ibtn ${paused ? 'on' : ''}`}
            title="暂停 / 继续显示（Ctrl+P）；数据仍会接收并落盘，暂停期间不补显示"
            disabled={!active}
            onClick={togglePause}
          >
            {paused ? <PlayIcon /> : <PauseIcon />}
          </button>
          <button
            type="button"
            className="ibtn"
            title="用系统关联程序打开自动记录的日志文件"
            disabled={!active}
            onClick={() => void revealLog()}
          >
            <ViewIcon />
          </button>
          <button
            type="button"
            className="ibtn"
            title="导出日志到文件"
            disabled={!active}
            onClick={() => setExportOpen(true)}
          >
            <ExportIcon />
          </button>
          <button
            type="button"
            className={`ibtn ${recPath ? 'on' : ''}`}
            title={recPath ? `停止录制（${recPath}）` : '开始录制到独立文件'}
            disabled={!active}
            onClick={() => {
              if (active) void toggleRecord(active.id, settings.recordDirectManual);
            }}
          >
            {recPath ? <StopIcon /> : <RecordIcon />}
          </button>
          {recPath && (
            <button
              type="button"
              className={`ibtn ${recPaused ? 'on' : ''}`}
              title={recPaused ? '继续录制' : '暂停录制'}
              disabled={!active}
              onClick={() => {
                if (active) void toggleRecordPause(active.id);
              }}
            >
              {recPaused ? <PlayIcon /> : <PauseIcon />}
            </button>
          )}
          <button
            type="button"
            className="ibtn"
            title="清空日志（Ctrl+L）"
            disabled={!active}
            onClick={() => {
              if (active) clearLog(active.id);
            }}
          >
            <ClearIcon />
          </button>
        </div>
      </div>

      <div
        className={`logs ${wrap ? '' : 'nowrap'}`}
        ref={logsRef}
        style={{ fontSize: settings.logFontSize, '--ln-lh': `${lineH}px` } as React.CSSProperties}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 60;
          /* rAF 节流：滚动事件高频，合并到每帧更新一次窗口起点 */
          if (!scrollRaf.current) {
            scrollRaf.current = requestAnimationFrame(() => {
              scrollRaf.current = 0;
              const node = logsRef.current;
              if (node) setScrollTop(node.scrollTop);
            });
          }
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          const sel = window.getSelection();
          const text = sel?.toString() ?? '';
          if (!text) return;
          setCtx({ x: e.clientX, y: e.clientY, text });
        }}
      >
        {vlist.topPad > 0 && <div style={{ height: vlist.topPad }} aria-hidden />}
        {visible.slice(vlist.start, vlist.end).map(({ line: l }) => (
          <div key={l.id} className={`ln ${l.dir}`}>
            <span className="ts">{ts ? fmtTs(l.ts) : ''}</span>
            <span
              className="tag"
              style={
                l.dir === 'tx'
                  ? { color: settings.tagTxFg, background: settings.tagTxBg }
                  : l.dir === 'rx'
                    ? { color: settings.tagRxFg, background: settings.tagRxBg }
                    : { color: settings.tagSysFg, background: settings.tagSysBg }
              }
            >
              {l.dir.toUpperCase()}
            </span>
            <span className="txt">
              {invis
                ? [...invisParts(body(l, !!recv?.hex)), ...invisParts(l.eol ?? '')].map((seg, i) =>
                    seg.tag ? (
                      <span
                        key={i}
                        className="invis-tag"
                        style={{
                          color:
                            seg.text === 'LF'
                              ? settings.lfFg
                              : seg.text === 'CR'
                                ? settings.crFg
                                : settings.invisTagFg,
                          background:
                            seg.text === 'LF'
                              ? settings.lfBg
                              : seg.text === 'CR'
                                ? settings.crBg
                                : settings.invisTagBg,
                        }}
                      >
                        {seg.text}
                      </span>
                    ) : (
                      <span key={i}>{highlight(seg.text, searchRe ?? null)}</span>
                    )
                  )
                : highlight(body(l, !!recv?.hex) + (l.eol ?? ''), searchRe ?? null)}
            </span>
          </div>
        ))}
        {vlist.botPad > 0 && <div style={{ height: vlist.botPad }} aria-hidden />}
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
          value={draft}
          disabled={!active}
          placeholder="输入要发送的内容；HEX 发送时用空格分隔，如 AA 55 01 02"
          onChange={(e) => {
            if (active) patchSession(active.id, { draft: e.target.value });
          }}
          onKeyDown={(e) => {
            if (active && comboMatches(e, settings.shortcuts.send)) {
              e.preventDefault();
              void sendDraft(active.id);
            }
          }}
        />
        <div className="sendopts">
          <span className="io-stats" title={active ? `${active.name} 收发字节数` : '暂无接口'}>
            RX <b>{active?.rx ?? 0}</b>
            <i>·</i>
            TX <b>{active?.tx ?? 0}</b>
          </span>
          <div className="spacer" />
          <span>Ctrl+Enter 发送</span>
          <button
            type="button"
            className="btn primary"
            disabled={!active}
            onClick={() => {
              if (active) void sendDraft(active.id);
            }}
          >
            发送
          </button>
        </div>
      </div>

      <ExportDialog
        open={exportOpen}
        onClose={() => setExportOpen(false)}
        defaultName={exportDefaultName()}
        initialEncoding={recv?.encoding ?? 'utf-8'}
        onConfirm={exportLog}
      />
    </div>
  );
}
