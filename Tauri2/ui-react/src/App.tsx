import { useEffect, useRef, useState } from 'react';
import { HistoryPage } from './components/HistoryPage';
import { ConnCard, ConfigPage, RecvCard, SendCard } from './components/LeftColumn';
import { LogPanel } from './components/LogPanel';
import { RightPanel } from './components/RightPanel';
import { Sidebar } from './components/Sidebar';
import { TitleBar } from './components/TitleBar';
import { EmptyDrawerIcon } from './components/icons';
import { ConfirmDialog } from './components/ui';
import { api } from './ipc';
import { StoreProvider, useStore } from './store';
import { PANE } from './types';
import { comboMatches } from './utils';

type ResizeKind = 'side' | 'left' | 'right';

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** 各栏拖动下限 */
const limit: Record<ResizeKind, number> = {
  side: PANE.sideMin,
  left: PANE.leftMin,
  right: PANE.rightMin,
};

function Shell() {
  const {
    page,
    settings,
    updateSettings,
    toastMsg,
    ready,
    active,
    addSession,
    clearLog,
    toggleRecord,
    setPage,
    stopLoops,
    flushPersist,
  } = useStore();
  const layoutRef = useRef<HTMLDivElement | null>(null);
  const [draft, setDraft] = useState<{ side: number; left: number; right: number } | null>(null);
  /* 关闭拦截：有接口在连接/监听时，后端拦下关闭请求并通知这里弹确认框 */
  const [closeAsk, setCloseAsk] = useState<number | null>(null);

  useEffect(() => {
    const p = api.onCloseConfirm((count) => setCloseAsk(count));
    return () => {
      void p.then((unlisten) => unlisten());
    };
  }, []);

  /* 全局快捷键（Ctrl+P 在 LogPanel 内处理，Ctrl+Enter 在发送框内处理） */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const sc = settings.shortcuts;
      if (comboMatches(e, sc.newSession)) {
        e.preventDefault();
        addSession();
      } else if (comboMatches(e, sc.focusSearch)) {
        e.preventDefault();
        document.querySelector<HTMLInputElement>('.col.mid .toolbar .input')?.focus();
      } else if (comboMatches(e, sc.clearLog)) {
        e.preventDefault();
        if (active) clearLog(active.id);
      } else if (comboMatches(e, sc.toggleRecord)) {
        e.preventDefault();
        if (active) void toggleRecord(active.id, settings.recordDirectShortcut);
      } else if (comboMatches(e, sc.toggleConfig)) {
        e.preventDefault();
        setPage(page === 'config' ? 'session' : 'config');
      } else if (comboMatches(e, sc.toggleRight)) {
        e.preventDefault();
        updateSettings({ rightCollapsed: !settings.rightCollapsed });
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [active, addSession, clearLog, page, setPage, settings.recordDirectShortcut, settings.rightCollapsed, settings.shortcuts, toggleRecord, updateSettings]);

  /* Esc：停止当前会话的循环 / 定时发送（输入框内不拦截，那里 Esc 有别的语义） */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!comboMatches(e, settings.shortcuts.stopLoops)) return;
      const el = document.activeElement;
      if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return;
      stopLoops();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [stopLoops, settings.shortcuts]);

  const sideW = settings.sideCollapsed ? PANE.sideCollapsed : draft?.side ?? settings.sideW;
  const leftW = draft?.left ?? settings.leftW;
  /* 右栏宽度始终按配置渲染，收起交给 CSS 过渡（不能在 JS 里直接变成 0） */
  const rightW = draft?.right ?? settings.rightW;

  /* 拖动分界线：过程中只改本地状态（逐帧改 CSS 变量），松手才写配置 */
  const startResize = (kind: ResizeKind) => (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const layout = layoutRef.current;
    if (!layout) return;
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('drag');
    /* 关掉侧栏/右栏的 flex-basis 过渡：否则拖动时宽度落后一帧，相邻分界线会跟着漂移 */
    layout.classList.add('dragging');

    const pick = (sel: string) => layout.querySelector<HTMLElement>(sel);
    /* 以实际渲染宽度为准：窄窗口下 flex 可能已经把某些栏压到最小宽度 */
    const start = {
      side: pick('.side')?.offsetWidth ?? 0,
      left: pick('.left')?.offsetWidth ?? 0,
      right: pick('.right')?.offsetWidth ?? 0,
    };
    const total = start.side + start.left + start.right;
    const hasLeft = !!pick('.left');
    /* 配置页只有侧栏 + 内容区，此时不必给日志栏留位 */
    const reserved = pick('.mid') ? PANE.midMin : 0;
    const gapPane = parseFloat(getComputedStyle(layout).getPropertyValue('--gap-pane')) || 8;
    /* 可分配总宽：扣掉左右外边距和三条分界线 */
    const avail = layout.clientWidth - gapPane * 5;
    const startX = e.clientX;
    let next = start;

    const onMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      if (kind === 'side' && hasLeft) {
        /* 侧栏与左栏此消彼长，中间栏和其它栏完全不动 */
        const d = Math.min(start.left - PANE.leftMin, Math.max(PANE.sideMin - start.side, dx));
        next = { ...start, side: start.side + d, left: start.left - d };
      } else {
        /* 只改被拖动的这一栏，差额由中间栏吸收 */
        const others = total - start[kind];
        const max = Math.max(limit[kind], avail - others - reserved);
        const raw = kind === 'right' ? start.right - dx : start[kind] + dx;
        next = { ...start, [kind]: clamp(raw, limit[kind], max) };
      }
      setDraft(next);
    };

    const onUp = (ev: PointerEvent) => {
      if (handle.hasPointerCapture(ev.pointerId)) handle.releasePointerCapture(ev.pointerId);
      handle.classList.remove('drag');
      layout.classList.remove('dragging');
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      setDraft(null);
      updateSettings({ sideW: next.side, leftW: next.left, rightW: next.right });
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
  };

  /* 配置是异步读取的：加载完成前不渲染主界面，避免先按默认值显示再动画切到配置值 */
  if (!ready) {
    return <div className="app" />;
  }

  return (
    <div className="app">
      <TitleBar />
      <div
        className="layout"
        ref={layoutRef}
        data-side={settings.sideCollapsed ? 'collapsed' : 'expanded'}
        data-right={settings.rightCollapsed ? 'collapsed' : 'expanded'}
        data-page={page}
        style={
          {
            '--side-w': `${sideW}px`,
            '--left-w': `${leftW}px`,
            '--right-w': `${rightW}px`,
          } as React.CSSProperties
        }
      >
        <Sidebar />
        <div
          className={`gutter ${settings.sideCollapsed ? 'disabled' : ''}`}
          title={settings.sideCollapsed ? undefined : '拖动调整侧栏宽度'}
          onPointerDown={startResize('side')}
        />

        {page === 'history' ? (
          <div className="page cfg-page">
            <HistoryPage />
          </div>
        ) : page === 'config' ? (
          <div className="page cfg-page">
            <ConfigPage />
          </div>
        ) : (
          <>
            <div className="col left">
              {active ? (
                <div className="page">
                  <ConnCard />
                  <RecvCard />
                  <SendCard />
                </div>
              ) : (
                <div className="card grow left-empty">
                  <EmptyDrawerIcon />
                  <div className="hint">请先添加一个接口</div>
                </div>
              )}
            </div>
            <div className="gutter" title="拖动调整左栏宽度" onPointerDown={startResize('left')} />
            <LogPanel />
            <div
              className={`gutter gutter-right ${settings.rightCollapsed ? 'disabled' : ''}`}
              title={settings.rightCollapsed ? undefined : '拖动调整右栏宽度'}
              onPointerDown={startResize('right')}
            />
            <RightPanel />
          </>
        )}
      </div>
      {!ready && <div className="toast">正在加载配置…</div>}
      {toastMsg && <div className="toast">{toastMsg}</div>}
      <ConfirmDialog
        open={closeAsk !== null}
        title={closeAsk === 1 ? '有 1 个接口仍在连接中' : `有 ${closeAsk ?? 0} 个接口仍在连接/监听中`}
        description={
          '退出会断开所有连接；正在录制的会话会停止，已写入的部分不会丢失。\n\n确定关闭并退出吗？'
        }
        confirmText="关闭并退出"
        cancelText="取消"
        danger
        onCancel={() => setCloseAsk(null)}
        onConfirm={() => {
          setCloseAsk(null);
          /* 先把各实例的最新状态落盘，再退出，避免最后的输入丢失 */
          flushPersist();
          void api.forceExit();
        }}
      />
    </div>
  );
}

export default function App() {
  return (
    <StoreProvider>
      <Shell />
    </StoreProvider>
  );
}
