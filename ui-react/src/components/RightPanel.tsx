import { useRef, useState } from 'react';
import { useStore } from '../store';
import { PANE, type HistoryItem, type Preset, type SendItem } from '../types';
import { fmtTs, itemKey } from '../utils';
import { ConfirmDialog, Switch } from './ui';

function ItemRow({
  item,
  kind,
  sid,
  checked,
  onToggleChecked,
  onDelete,
}: {
  item: SendItem & { ts?: number };
  kind: 'preset' | 'history';
  sid: string;
  checked?: boolean;
  onToggleChecked?: (v: boolean) => void;
  onDelete?: () => void;
}) {
  const { sendItem, toggleLoop, loops, patchSession, toast } = useStore();
  const key = `${sid}|${itemKey(item)}`;
  const looping = loops.includes(key);

  const fill = () => {
    patchSession(sid, (s) => ({
      ...s,
      draft: item.text,
      send: { ...s.send, hex: item.hex, eol: item.hex ? '' : item.eol || '' },
    }));
    toast('已填充到发送窗口');
  };

  return (
    <div className={`item ${looping ? 'looping' : ''}`} title="双击填充到发送窗口" onDoubleClick={fill}>
      {kind === 'preset' && (
        <input
          type="checkbox"
          checked={!!checked}
          onChange={(e) => onToggleChecked?.(e.target.checked)}
        />
      )}
      <div className="meta">
        <div className="n">
          <span className="t">{item.name || item.text}</span>
          <span className={`badge ${item.hex ? 'hex' : ''}`}>{item.hex ? 'HEX' : 'TEXT'}</span>
          {looping && <span className="badge loop">循环中</span>}
          {kind === 'history' && item.ts != null && (
            <span className="time">{fmtTs(item.ts).slice(0, 8)}</span>
          )}
        </div>
        <div className="v">{item.hex ? item.text : `${item.text}${item.eol || ''}`}</div>
      </div>
      <button type="button" className="btn sm" onClick={() => void sendItem(sid, item)}>
        发送一次
      </button>
      <button
        type="button"
        className={`btn sm ${looping ? 'primary' : 'ghost'}`}
        onClick={() => toggleLoop(sid, item)}
      >
        {looping ? '停止' : '循环'}
      </button>
      {kind === 'preset' && (
        <button type="button" className="btn sm ghost" title="删除" onClick={onDelete}>
          ✕
        </button>
      )}
    </div>
  );
}

export function RightPanel() {
  const {
    active,
    settings,
    updateSettings,
    history,
    clearHistory,
    addPreset,
    removePreset,
    togglePresetChecked,
    sendItem,
  } = useStore();

  const [formOpen, setFormOpen] = useState(false);
  const [name, setName] = useState('');
  const [text, setText] = useState('');
  const [hex, setHex] = useState(false);
  const [deleting, setDeleting] = useState<Preset | null>(null);
  const [sendingAll, setSendingAll] = useState(false);
  const [dragRatio, setDragRatio] = useState<number | null>(null);
  const topRef = useRef<HTMLElement | null>(null);
  const botRef = useRef<HTMLElement | null>(null);

  const ratio = dragRatio ?? settings.presetRatio;

  const sid = active?.id ?? '';
  const presets = settings.presets;
  const checkedCount = presets.filter((p) => p.checked).length;

  const submitPreset = () => {
    if (!text.trim()) return;
    addPreset({ name: name.trim() || text.trim().slice(0, 16), text: text.trim(), hex, eol: hex ? '' : '\\r\\n', checked: true });
    setName('');
    setText('');
    setHex(false);
    setFormOpen(false);
  };

  const sendAll = async () => {
    if (!sid || sendingAll) return;
    setSendingAll(true);
    try {
      for (const p of presets.filter((x) => x.checked)) {
        const ok = await sendItem(sid, p);
        if (!ok) break;
        await new Promise((r) => setTimeout(r, 120));
      }
    } finally {
      setSendingAll(false);
    }
  };

  /* 预设区 / 历史区之间的横线：按比例分配高度，两边都保留最小高度 */
  const startPresetDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const top = topRef.current;
    const bot = botRef.current;
    if (!top || !bot) return;
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('drag');

    const startY = e.clientY;
    const topH = top.offsetHeight;
    const total = topH + bot.offsetHeight;
    if (total <= 0) return;
    const minR = Math.min(0.9, PANE.presetMinH / total);
    const maxR = Math.max(minR, 1 - PANE.presetMinH / total);
    let next = ratio;

    const onMove = (ev: PointerEvent) => {
      next = Math.min(maxR, Math.max(minR, (topH + (ev.clientY - startY)) / total));
      setDragRatio(next);
    };
    const onUp = (ev: PointerEvent) => {
      handle.releasePointerCapture(ev.pointerId);
      handle.classList.remove('drag');
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      updateSettings({ presetRatio: Number(next.toFixed(4)) });
      setDragRatio(null);
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  };

  return (
    <aside className="col right">
      <div className="right-top">
        <span className="cap">预设 / 历史</span>
        <span className="spacer" />
        <button
          type="button"
          className="icon-btn"
          title="收起右侧栏"
          onClick={() => updateSettings({ rightCollapsed: true })}
        >
          ◨
        </button>
      </div>

      <div className="rail">
        <button
          type="button"
          className="icon-btn"
          title="展开右侧栏"
          onClick={() => updateSettings({ rightCollapsed: false })}
        >
          ◨
        </button>
        <button
          type="button"
          className="icon-btn"
          title="发送预设"
          onClick={() => updateSettings({ rightCollapsed: false })}
        >
          ☰
        </button>
        <button
          type="button"
          className="icon-btn"
          title="历史发送"
          onClick={() => updateSettings({ rightCollapsed: false })}
        >
          ↺
        </button>
      </div>

      <section
        className="card rcard"
        ref={topRef}
        style={{ flex: ratio, minHeight: PANE.presetMinH }}
      >
        <div className="rhead">
          <span className="ico">☰</span>
          <h4>发送预设</h4>
        </div>
        <div className="rbody">
          <div className="row">
            <span />
            <button type="button" className="btn sm ghost" onClick={() => setFormOpen((v) => !v)}>
              ＋ 新增预设
            </button>
          </div>
          {formOpen && (
            <div className="pane">
              <div className="row">
                <span>名称</span>
                <input className="input" value={name} placeholder="例如：读状态" onChange={(e) => setName(e.target.value)} />
              </div>
              <div className="row">
                <span>内容</span>
                <input
                  className="input"
                  value={text}
                  placeholder="AT+STATUS? 或 01 03 00 00"
                  onChange={(e) => setText(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') submitPreset();
                  }}
                />
              </div>
              <Switch checked={hex} onChange={setHex} label="按十六进制发送" />
              <div className="cfg-actions">
                <button type="button" className="btn primary sm" onClick={submitPreset}>
                  添加
                </button>
                <button type="button" className="btn ghost sm" onClick={() => setFormOpen(false)}>
                  取消
                </button>
              </div>
            </div>
          )}
          <div className="list">
            {presets.length === 0 && <div className="empty">暂无预设，点「＋ 新增预设」添加</div>}
            {presets.map((p) => (
              <ItemRow
                key={p.id}
                item={p}
                kind="preset"
                sid={sid}
                checked={p.checked}
                onToggleChecked={(v) => togglePresetChecked(p.id, v)}
                onDelete={() => setDeleting(p)}
              />
            ))}
          </div>
          <div className="foot">
            <button type="button" className="btn primary wide" disabled={sendingAll} onClick={() => void sendAll()}>
              一键发送勾选项
            </button>
            <div className="hint">
              已勾选 {checkedCount} / {presets.length} 条 · 双击填充到发送窗口
            </div>
          </div>
        </div>
      </section>

      <div
        className="splitter"
        title="上下拖动调节预设 / 历史区域高度；双击恢复默认"
        onPointerDown={startPresetDrag}
        onDoubleClick={() => updateSettings({ presetRatio: 0.55 })}
      />

      <section
        className="card rcard"
        ref={botRef}
        style={{ flex: 1 - ratio, minHeight: PANE.presetMinH }}
      >
        <div className="rhead">
          <span className="ico">↺</span>
          <h4>历史发送</h4>
        </div>
        <div className="rbody">
          <div className="row">
            <span />
            <button type="button" className="btn sm ghost" onClick={clearHistory}>
              清空历史
            </button>
          </div>
          <div className="list">
            {history.length === 0 && (
              <div className="empty">发送过的内容会自动出现在这里（自动去重）</div>
            )}
            {history.map((h: HistoryItem) => (
              <ItemRow key={h.key} item={h} kind="history" sid={sid} />
            ))}
          </div>
          <div className="hint">最近 {history.length} / 20 条 · 双击填充到发送窗口</div>
        </div>
      </section>

      <ConfirmDialog
        open={!!deleting}
        title="删除预设？"
        description={`确定删除预设「${deleting?.name || deleting?.text || ''}」吗？`}
        confirmText="删除"
        danger
        onCancel={() => setDeleting(null)}
        onConfirm={() => {
          const id = deleting?.id;
          setDeleting(null);
          if (id) removePreset(id);
        }}
      />
    </aside>
  );
}
