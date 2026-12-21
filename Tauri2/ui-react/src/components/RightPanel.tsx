import { useRef, useState, type CSSProperties } from 'react';
import { useStore } from '../store';
import { PANE, type HistoryItem, type Preset, type SendItem } from '../types';
import { fmtTs, itemKey } from '../utils';
import { labelWidth } from '../layout';
import { ConfirmDialog, FormDialog, IconButton, Switch } from './ui';
import { AddIcon, DeleteIcon, EditIcon, FillIcon, RepeatIcon, SendIcon, StopIcon } from './icons';

/* 右侧表单的标签列宽（按本组最长标签算，见 layout.ts） */
const PRESET_LBL = labelWidth(['名称', '内容']);

function ItemRow({
  item,
  kind,
  sid,
  checked,
  onToggleChecked,
  onDelete,
  onEdit,
}: {
  item: SendItem & { ts?: number };
  kind: 'preset' | 'history';
  sid: string;
  checked?: boolean;
  onToggleChecked?: (v: boolean) => void;
  onDelete?: () => void;
  onEdit?: () => void;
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

  /* 预设条目：左边居中勾选框，右边两行（上面「HEX/TEXT + 一行内容」，下面一排图标按钮） */
  if (kind === 'preset') {
    return (
      <div
        className={`item preset-item ${looping ? 'looping' : ''}`}
        title="双击填充到发送窗口"
        onDoubleClick={fill}
      >
        <input
          type="checkbox"
          checked={!!checked}
          onChange={(e) => onToggleChecked?.(e.target.checked)}
        />
        <div className="preset-body">
          <div className="preset-line">
            <span className={`badge ${item.hex ? 'hex' : ''}`}>{item.hex ? 'HEX' : 'TEXT'}</span>
            {looping && <span className="badge loop">循环中</span>}
            <span className="preset-text" title={item.name || item.text}>
              {item.hex ? item.text : `${item.text}${item.eol || ''}`}
            </span>
          </div>
          <div className="preset-actions">
            <IconButton icon={<FillIcon />} title="填充到发送框" onClick={fill} />
            <IconButton
              icon={<SendIcon />}
              title="发送此预设"
              onClick={() => void sendItem(sid, item)}
            />
            <IconButton
              icon={looping ? <StopIcon /> : <RepeatIcon />}
              title={looping ? '停止循环发送' : '循环发送此预设'}
              active={looping}
              onClick={() => toggleLoop(sid, item)}
            />
            <IconButton icon={<EditIcon />} title="编辑此预设" onClick={() => onEdit?.()} />
            <IconButton icon={<DeleteIcon />} title="删除此预设" onClick={() => onDelete?.()} />
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className={`item ${looping ? 'looping' : ''}`} title="双击填充到发送窗口" onDoubleClick={fill}>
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
    updatePreset,
    togglePresetChecked,
    sendItem,
  } = useStore();

  const [formOpen, setFormOpen] = useState(false);
  const [name, setName] = useState('');
  const [text, setText] = useState('');
  const [hex, setHex] = useState(false);
  /** 正在编辑的预设；null = 新增 */
  const [editing, setEditing] = useState<Preset | null>(null);
  const [deleting, setDeleting] = useState<Preset | null>(null);
  const [sendingAll, setSendingAll] = useState(false);
  const [dragRatio, setDragRatio] = useState<number | null>(null);
  const topRef = useRef<HTMLElement | null>(null);
  const botRef = useRef<HTMLElement | null>(null);

  const ratio = dragRatio ?? settings.presetRatio;

  const sid = active?.id ?? '';
  /* 预设按实例隔离：每个选项卡维护自己的发送预设 */
  const presets = active?.presets ?? [];
  const checkedCount = presets.filter((p) => p.checked).length;

  const closeDialog = () => {
    setFormOpen(false);
    setEditing(null);
  };

  /** 打开「新增预设」弹窗（输入框清空） */
  const openAdd = () => {
    setEditing(null);
    setName('');
    setText('');
    setHex(false);
    setFormOpen(true);
  };

  /** 打开「编辑预设」弹窗：与新增同一个界面，回填这一条的内容 */
  const openEdit = (p: Preset) => {
    setEditing(p);
    setName(p.name ?? '');
    setText(p.text);
    setHex(p.hex);
    setFormOpen(true);
  };

  const submitPreset = () => {
    if (!text.trim()) return;
    const value = {
      name: name.trim() || text.trim().slice(0, 16),
      text: text.trim(),
      hex,
      eol: hex ? '' : '\\r\\n',
    };
    if (editing) updatePreset(editing.id, value);
    else addPreset({ ...value, checked: true });
    setName('');
    setText('');
    setHex(false);
    closeDialog();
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
      <section
        className="card rcard"
        ref={topRef}
        style={{ flex: ratio, minHeight: PANE.presetMinH }}
      >
        <div className="card-h">
          <h4>发送预设</h4>
          {/* 右上角只留一个「新增」图标按钮，说明走悬浮气泡 */}
          <IconButton icon={<AddIcon />} title="新增预设" onClick={openAdd} />
        </div>
        <div className="rbody" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
          <div className="list">
            {presets.length === 0 && <div className="empty">暂无预设，点右上角的「＋」添加</div>}
            {presets.map((p) => (
              <ItemRow
                key={p.id}
                item={p}
                kind="preset"
                sid={sid}
                checked={p.checked}
                onToggleChecked={(v) => togglePresetChecked(p.id, v)}
                onDelete={() => setDeleting(p)}
                onEdit={() => openEdit(p)}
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
        <div className="card-h">
          <h4>历史发送</h4>
          <button type="button" className="btn sm ghost" onClick={clearHistory}>
            清空历史
          </button>
        </div>
        <div className="rbody" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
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

      {/* 新增 / 编辑预设：同一个弹窗（预设卡右上角「＋」新增，条目里的铅笔编辑） */}
      <FormDialog
        open={formOpen}
        onClose={closeDialog}
        title={editing ? '编辑预设' : '新增预设'}
        description="内容为要发送的文本或十六进制字节串；名称留空时取内容前 16 个字符。"
        actions={
          <>
            <button type="button" className="btn sm ghost" onClick={closeDialog}>
              取消
            </button>
            <button type="button" className="btn sm primary" onClick={submitPreset}>
              {editing ? '保存' : '添加'}
            </button>
          </>
        }
      >
        <div className="row" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
          <span>名称</span>
          <input
            className="input"
            value={name}
            placeholder="例如：读状态"
            onChange={(e) => setName(e.target.value)}
          />
        </div>
        <div className="row" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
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
      </FormDialog>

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
