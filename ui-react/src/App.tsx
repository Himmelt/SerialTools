import { useRef, useState } from 'react';
import { ConnCard, ConfigPage, RecvCard, SendCard } from './components/LeftColumn';
import { LogPanel } from './components/LogPanel';
import { RightPanel } from './components/RightPanel';
import { Sidebar } from './components/Sidebar';
import { TitleBar } from './components/TitleBar';
import { StoreProvider, useStore } from './store';
import { PANE } from './types';

type ResizeKind = 'side' | 'left' | 'right';

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** 各栏拖动下限 */
const limit: Record<ResizeKind, number> = {
  side: PANE.sideMin,
  left: PANE.leftMin,
  right: PANE.rightMin,
};

function Shell() {
  const { page, settings, updateSettings, toastMsg, ready } = useStore();
  const layoutRef = useRef<HTMLDivElement | null>(null);
  const [draft, setDraft] = useState<{ side: number; left: number; right: number } | null>(null);

  const sideW = settings.sideCollapsed ? PANE.sideCollapsed : draft?.side ?? settings.sideW;
  const leftW = draft?.left ?? settings.leftW;
  const rightW = settings.rightCollapsed ? PANE.rightCollapsed : draft?.right ?? settings.rightW;

  /* 拖动分界线：过程中只改本地状态（逐帧改 CSS 变量），松手才写配置 */
  const startResize = (kind: ResizeKind) => (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const layout = layoutRef.current;
    if (!layout) return;
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('drag');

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
      handle.releasePointerCapture(ev.pointerId);
      handle.classList.remove('drag');
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      setDraft(null);
      updateSettings({ sideW: next.side, leftW: next.left, rightW: next.right });
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  };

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

        {page === 'config' ? (
          <div className="page cfg-page">
            <ConfigPage />
          </div>
        ) : (
          <>
            <div className="col left">
              <div className="page">
                <ConnCard />
                <RecvCard />
                <SendCard />
              </div>
            </div>
            <div className="gutter" title="拖动调整左栏宽度" onPointerDown={startResize('left')} />
            <LogPanel />
            <div
              className={`gutter ${settings.rightCollapsed ? 'disabled' : ''}`}
              title={settings.rightCollapsed ? undefined : '拖动调整右栏宽度'}
              onPointerDown={startResize('right')}
            />
            <RightPanel />
          </>
        )}
      </div>
      {!ready && <div className="toast">正在加载配置…</div>}
      {toastMsg && <div className="toast">{toastMsg}</div>}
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
