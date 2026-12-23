import { useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from 'react';
import { useStore } from '../store';
import { PANE, type HistoryItem, type Preset, type SendItem } from '../types';
import { applyNewline, inlineText, itemKey } from '../utils';
import { labelWidth } from '../layout';
import { ConfirmDialog, FormDialog, IconButton, NumberField, Select, Switch } from './ui';
import { AddIcon, DeleteIcon, EditIcon, FillIcon, RepeatIcon, SendIcon, StopIcon } from './icons';

/* 右侧表单的标签列宽（按本组最长标签算，见 layout.ts） */
const PRESET_LBL = labelWidth(['名称', '内容']);
/* 弹窗两半分栏：各半按自己的标签定宽（与左栏发送卡一致） */
const DLG_NAME_LBL = labelWidth(['名称']);
const DLG_CONTENT_LBL = labelWidth(['内容']);
const DLG_ENC_LBL = labelWidth(['编码']);
const DLG_NL_LBL = labelWidth(['换行符']);
const DLG_EOL_LBL = labelWidth(['结尾']);
const DLG_IV_LBL = labelWidth(['间隔']);

/* 候选与发送卡保持一致 */
const ENCODINGS = [
  { value: 'ascii', label: 'ASCII' },
  { value: 'utf-8', label: 'UTF8' },
  { value: 'gbk', label: 'GBK' },
  { value: 'big5', label: 'BIG5' },
];
const NEWLINES = [
  { value: '\\r', label: '\\r' },
  { value: '\\n', label: '\\n' },
  { value: '\\r\\n', label: '\\r\\n' },
];
const EOLS = [
  { value: '', label: '无' },
  { value: '\\r', label: '\\r' },
  { value: '\\n', label: '\\n' },
  { value: '\\r\\n', label: '\\r\\n' },
];

/** 新增条目的默认发送设置（与 session.ts 的 DEFAULT_ITEM_SEND 一致） */
const NEW_ITEM = {
  hex: false,
  eol: '\\r\\n',
  useRecvEncoding: true,
  encoding: 'utf-8',
  newline: '\\n',
  loopMs: 1000,
};

/** 正在编辑的条目：预设按 id 定位，历史按 key 定位 */
type EditTarget =
  | { kind: 'preset'; id: string }
  | { kind: 'history'; key: string };

type DeleteTarget = { kind: 'preset' | 'history'; ref: string; label: string };

/** 第一行文本：名称非空时显示名称，否则显示内容（HEX 不带结尾，文本带上结尾） */
function itemLabel(item: SendItem): string {
  const name = item.name?.trim();
  /* 预览按这条自己的「换行符」转换，和实际发送的字节一致 */
  const raw =
    name ||
    (item.hex
      ? item.text
      : `${applyNewline(item.text, item.newline)}${item.eol || ''}`);
  /* 卡片上只显示一行：换行 / 制表符写成转义形式，放不下由 CSS 省略 */
  return inlineText(raw);
}

function ItemRow({
  item,
  kind,
  sid,
  checked,
  dragging,
  canClick,
  onToggleChecked,
  onDelete,
  onEdit,
  onRowPointerDown,
}: {
  item: SendItem & { ts?: number };
  kind: 'preset' | 'history';
  sid: string;
  checked?: boolean;
  /** 这一行正在被拖动（淡化） */
  dragging?: boolean;
  /** 刚拖完的那一下 click / dblclick 要忽略 */
  canClick: () => boolean;
  onToggleChecked?: (v: boolean) => void;
  onDelete?: () => void;
  onEdit?: () => void;
  onRowPointerDown?: (e: ReactPointerEvent<HTMLDivElement>) => void;
}) {
  const { sendItem, toggleLoop, loops, patchSession, toast } = useStore();
  const key = `${sid}|${itemKey(item)}`;
  const looping = loops.includes(key);

  /** 拖动刚结束时忽略这一次点击，避免误触发送 / 编辑 */
  const guard = (fn: () => void) => () => {
    if (!canClick()) return;
    fn();
  };

  const fill = () => {
    patchSession(sid, (s) => ({
      ...s,
      draft: item.text,
      send: { ...s.send, hex: item.hex, eol: item.hex ? '' : item.eol || '' },
    }));
    toast('已填充到发送窗口');
  };

  const label = itemLabel(item);

  /* 预设与历史同一种两行布局：左边居中勾选框（仅预设），右边「标签行 + 图标按钮行」 */
  return (
    <div
      className={`item preset-item ${looping ? 'looping' : ''} ${dragging ? 'dragging' : ''}`}
      title="双击填充到发送窗口"
      onDoubleClick={guard(fill)}
      onPointerDown={onRowPointerDown}
    >
      {kind === 'preset' && (
        <input
          type="checkbox"
          checked={!!checked}
          onChange={(e) => {
            if (!canClick()) return;
            onToggleChecked?.(e.target.checked);
          }}
        />
      )}
      <div className="preset-body">
        <div className="preset-line">
          <span className={`badge ${item.hex ? 'hex' : ''}`}>{item.hex ? 'HEX' : 'TEXT'}</span>
          {looping && <span className="badge loop">循环中</span>}
          <span className="preset-text" title={label}>
            {label}
          </span>
        </div>
        <div className="preset-actions">
          <IconButton icon={<FillIcon />} title="填充到发送框" onClick={guard(fill)} />
          <IconButton
            icon={<SendIcon />}
            title="发送此预设"
            onClick={guard(() => void sendItem(sid, item))}
          />
          <IconButton
            icon={looping ? <StopIcon /> : <RepeatIcon />}
            title={looping ? '停止循环发送' : '循环发送此预设'}
            active={looping}
            onClick={guard(() => toggleLoop(sid, item))}
          />
          <IconButton
            icon={<EditIcon />}
            title={kind === 'preset' ? '编辑此预设' : '编辑'}
            onClick={guard(() => onEdit?.())}
          />
          <IconButton
            icon={<DeleteIcon />}
            title={kind === 'preset' ? '删除此预设' : '删除'}
            danger
            onClick={guard(() => onDelete?.())}
          />
        </div>
      </div>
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
    reorderPresets,
    updateHistory,
    removeHistory,
    moveHistoryToPreset,
    sendItem,
    loops,
    toast,
  } = useStore();

  const [formOpen, setFormOpen] = useState(false);
  const [name, setName] = useState('');
  const [text, setText] = useState('');
  const [hex, setHex] = useState(false);
  const [useRecvEncoding, setUseRecvEncoding] = useState(true);
  const [encoding, setEncoding] = useState('utf-8');
  const [newline, setNewline] = useState('\\n');
  const [eol, setEol] = useState('\\r\\n');
  const [loopMs, setLoopMs] = useState(1000);
  /** 正在编辑的条目；null = 新增 */
  const [editing, setEditing] = useState<EditTarget | null>(null);
  const [deleting, setDeleting] = useState<DeleteTarget | null>(null);
  const [sendingAll, setSendingAll] = useState(false);
  const [dragRatio, setDragRatio] = useState<number | null>(null);
  /** 正在拖动的行（用于淡化） */
  const [dragRow, setDragRow] = useState<{ kind: 'preset' | 'history'; ref: string } | null>(null);
  /** 历史条目拖到了预设卡上方（视觉反馈） */
  const [overPresetCard, setOverPresetCard] = useState(false);
  /** 拖动中的悬浮卡片：跟随指针的半透明卡片（左边缘与宽度取来源卡） */
  const [ghost, setGhost] = useState<{
    kind: 'preset' | 'history';
    ref: string;
    left: number;
    width: number;
    y: number;
  } | null>(null);

  const topRef = useRef<HTMLElement | null>(null);
  const botRef = useRef<HTMLElement | null>(null);
  const presetListRef = useRef<HTMLDivElement | null>(null);
  /** 本次拖动的会话状态（跨事件回调用，避免闭包读到旧值） */
  const dragRef = useRef<{
    kind: 'preset' | 'history';
    /** 预设：当前所在下标（实时换位后跟着变）；历史：key */
    index: number;
    ref: string;
    active: boolean;
    sx: number;
    sy: number;
    overCard: boolean;
    /** 悬浮卡片的左边缘与宽度（取来源卡） */
    left: number;
    width: number;
  } | null>(null);
  /** 拖动结束的时刻：这一下 click / dblclick 要忽略 */
  const dragEndAt = useRef(0);
  const canClick = () => Date.now() - dragEndAt.current > 250;

  const ratio = dragRatio ?? settings.presetRatio;

  const sid = active?.id ?? '';
  /* 预设按实例隔离：每个选项卡维护自己的发送预设 */
  const presets = active?.presets ?? [];
  const checkedCount = presets.filter((p) => p.checked).length;

  const closeDialog = () => {
    setFormOpen(false);
    setEditing(null);
  };

  const resetForm = () => {
    setName('');
    setText('');
    setHex(NEW_ITEM.hex);
    setUseRecvEncoding(NEW_ITEM.useRecvEncoding);
    setEncoding(NEW_ITEM.encoding);
    setNewline(NEW_ITEM.newline);
    setEol(NEW_ITEM.eol);
    setLoopMs(NEW_ITEM.loopMs);
  };

  /** 打开「新增预设」弹窗（输入框清空） */
  const openAdd = () => {
    setEditing(null);
    resetForm();
    setFormOpen(true);
  };

  /** 打开「编辑预设」弹窗：与新增同一个界面，回填这一条的发送设置 */
  const openEdit = (it: Preset | HistoryItem) => {
    setEditing('id' in it ? { kind: 'preset', id: it.id } : { kind: 'history', key: it.key });
    setName(it.name ?? '');
    setText(it.text);
    setHex(it.hex);
    setUseRecvEncoding(it.useRecvEncoding);
    setEncoding(it.encoding);
    setNewline(it.newline);
    setEol(it.eol);
    setLoopMs(it.loopMs);
    setFormOpen(true);
  };

  const submitPreset = () => {
    if (!text.trim()) return;
    const value = {
      /* 名称留空就留空：条目首行会退回显示内容 */
      name: name.trim() || undefined,
      text: text.trim(),
      hex,
      eol,
      useRecvEncoding,
      encoding,
      newline,
      loopMs: Math.max(10, Math.round(loopMs)),
    };
    if (editing?.kind === 'preset') updatePreset(editing.id, value);
    else if (editing?.kind === 'history') updateHistory(editing.key, value);
    else addPreset({ ...value, checked: true });
    resetForm();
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

  /* ---------------- 条目拖拽（pointer 事件） ---------------- */

  /**
   * 落点下标：按各行的 getBoundingClientRect 找 y 落在哪一行之间。
   * 列表在滚动容器里，所以不量容器偏移，直接量每一行。
   */
  const indexAt = (list: HTMLElement | null, y: number): number => {
    if (!list) return -1;
    const rows = Array.from(list.querySelectorAll<HTMLElement>(':scope > .item'));
    if (!rows.length) return -1;
    for (let i = 0; i < rows.length; i++) {
      const r = rows[i].getBoundingClientRect();
      if (y < r.top + r.height / 2) return i;
    }
    return rows.length - 1;
  };

  const inPresetCard = (x: number, y: number): boolean => {
    const card = topRef.current?.getBoundingClientRect();
    if (!card) return false;
    return x >= card.left && x <= card.right && y >= card.top && y <= card.bottom;
  };

  /**
   * 按下条目开始监听拖动：
   * - 预设：拖动过程中按落点实时换位（reorderPresets）；
   * - 历史：拖到预设卡片区域内松手 = 移动（在预设末尾新增并从历史删除）。
   * 按在按钮 / 勾选框上不算拖动；位移不足 4px 也不算（保住双击填充）。
   */
  const startRowDrag = (
    e: ReactPointerEvent<HTMLDivElement>,
    kind: 'preset' | 'history',
    index: number,
    ref: string
  ) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest('button, input, label')) return;
    /* 悬浮卡片与来源卡同宽、左边缘对齐，垂直方向跟指针 */
    const cardRect = (kind === 'preset' ? topRef.current : botRef.current)?.getBoundingClientRect();
    dragRef.current = {
      kind,
      index,
      ref,
      active: false,
      sx: e.clientX,
      sy: e.clientY,
      overCard: false,
      left: cardRect?.left ?? 0,
      width: cardRect?.width ?? 0,
    };

    const onMove = (ev: PointerEvent) => {
      const st = dragRef.current;
      if (!st) return;
      if (!st.active) {
        if (Math.hypot(ev.clientX - st.sx, ev.clientY - st.sy) < 4) return;
        st.active = true;
        setDragRow({ kind: st.kind, ref: st.ref });
      }
      setGhost({ kind: st.kind, ref: st.ref, left: st.left, width: st.width, y: ev.clientY });
      if (st.kind === 'preset') {
        const to = indexAt(presetListRef.current, ev.clientY);
        if (to >= 0 && to !== st.index) {
          reorderPresets(st.index, to);
          st.index = to;
        }
        if (st.overCard) {
          st.overCard = false;
          setOverPresetCard(false);
        }
      } else {
        const over = inPresetCard(ev.clientX, ev.clientY);
        if (over !== st.overCard) {
          st.overCard = over;
          setOverPresetCard(over);
        }
      }
    };

    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      const st = dragRef.current;
      dragRef.current = null;
      setDragRow(null);
      setOverPresetCard(false);
      setGhost(null);
      if (!st || !st.active) return;
      /* 刚拖完：这一下 click / dblclick 不算 */
      dragEndAt.current = Date.now();
      if (st.kind === 'history' && st.overCard) {
        moveHistoryToPreset(st.ref);
        toast('已移动到发送预设');
      }
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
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
        className={`card rcard ${overPresetCard ? 'drop-over' : ''}`}
        ref={topRef}
        style={{ flex: ratio, minHeight: PANE.presetMinH }}
      >
        <div className="card-h">
          <h4>发送预设</h4>
          {/* 右上角只留一个「新增」图标按钮，说明走悬浮气泡 */}
          <IconButton icon={<AddIcon />} title="新增预设" disabled={!active} onClick={openAdd} />
        </div>
        <div className="rbody" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
          <div className="list" ref={presetListRef}>
            {presets.length === 0 && <div className="empty">暂无预设，点右上角的「＋」添加</div>}
            {presets.map((p, i) => (
              <ItemRow
                key={p.id}
                item={p}
                kind="preset"
                sid={sid}
                checked={p.checked}
                dragging={dragRow?.kind === 'preset' && dragRow.ref === p.id}
                canClick={canClick}
                onToggleChecked={(v) => togglePresetChecked(p.id, v)}
                onDelete={() => setDeleting({ kind: 'preset', ref: p.id, label: p.name || p.text })}
                onEdit={() => openEdit(p)}
                onRowPointerDown={(e) => startRowDrag(e, 'preset', i, p.id)}
              />
            ))}
          </div>
          <div className="foot">
            <button type="button" className="btn primary wide" disabled={sendingAll || !active} onClick={() => void sendAll()}>
              一键发送勾选项
            </button>
            <div className="hint">
              已勾选 {checkedCount} / {presets.length} 条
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
          <button type="button" className="btn sm ghost" disabled={!active} onClick={clearHistory}>
            清空历史
          </button>
        </div>
        <div className="rbody" style={{ '--lbl-w': PRESET_LBL } as CSSProperties}>
          <div className="list">
            {history.length === 0 && (
              <div className="empty">发送过的内容会自动出现在这里（自动去重）</div>
            )}
            {history.map((h: HistoryItem) => (
              <ItemRow
                key={h.key}
                item={h}
                kind="history"
                sid={sid}
                dragging={dragRow?.kind === 'history' && dragRow.ref === h.key}
                canClick={canClick}
                onDelete={() => setDeleting({ kind: 'history', ref: h.key, label: h.name || h.text })}
                onEdit={() => openEdit(h)}
                onRowPointerDown={(e) => startRowDrag(e, 'history', -1, h.key)}
              />
            ))}
          </div>
          <div className="hint">最近 {history.length} / 20 条</div>
        </div>
      </section>

      {/* 新增 / 编辑预设：同一个弹窗（预设卡右上角「＋」新增，条目里的铅笔编辑） */}
      <FormDialog
        open={formOpen}
        onClose={closeDialog}
        title={editing ? '编辑' : '新增预设'}
        description="内容为要发送的文本或十六进制字节串；名称留空时条目首行显示内容。每条自带一套发送设置，发送与循环都以它为准。"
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
        <div className="row" style={{ '--lbl-w': DLG_NAME_LBL } as CSSProperties}>
          <span>名称</span>
          <input
            className="input"
            value={name}
            placeholder="例如：读状态"
            onChange={(e) => setName(e.target.value)}
          />
        </div>
        {/* 三行配置：左右两半，与左栏发送卡同一套分栏（开关 / 控件各自贴到本半右端） */}
        <div className="recv-row">
          <div className="recv-cell">
            <Switch
              checked={hex}
              onChange={setHex}
              label="HEX 发送"
              title="发送内容按十六进制解析（如 AA 55 01 02）；HEX 发送同样在末尾追加结尾字节"
              align="end"
            />
          </div>
          <div className="recv-cell" style={{ '--lbl-w': DLG_IV_LBL } as CSSProperties}>
            <div className="row">
              <span title="循环发送这一条的间隔（秒，可带小数）">间隔</span>
              <NumberField
                value={loopMs / 1000}
                min={0.01}
                max={60}
                step={0.1}
                decimals={3}
                unit="s"
                onChange={(sec) => setLoopMs(Math.round(sec * 1000))}
              />
            </div>
          </div>
        </div>
        <div className="recv-row">
          <div className="recv-cell">
            <Switch
              checked={useRecvEncoding}
              onChange={setUseRecvEncoding}
              label="使用接收编码"
              title="开启时发送沿用接收卡的编码；关闭后改用右侧的编码"
              align="end"
            />
          </div>
          <div className="recv-cell" style={{ '--lbl-w': DLG_ENC_LBL } as CSSProperties}>
            <div className="row">
              <span title="这条的发送编码（关闭「使用接收编码」后生效）">编码</span>
              <Select
                value={encoding}
                onChange={setEncoding}
                options={ENCODINGS}
                disabled={useRecvEncoding}
              />
            </div>
          </div>
        </div>
        <div className="recv-row">
          <div className="recv-cell" style={{ '--lbl-w': DLG_NL_LBL } as CSSProperties}>
            <div className="row">
              <span title="把内容里的换行统一成所选字节">换行符</span>
              <Select value={newline} onChange={setNewline} options={NEWLINES} />
            </div>
          </div>
          <div className="recv-cell" style={{ '--lbl-w': DLG_EOL_LBL } as CSSProperties}>
            <div className="row">
              <span title="发送时在内容末尾追加的字节">结尾</span>
              <Select value={eol} onChange={setEol} options={EOLS} />
            </div>
          </div>
        </div>
        {/* 内容放在配置项下方：多行、软换行、比单行输入框高 */}
        <div className="row" style={{ '--lbl-w': DLG_CONTENT_LBL } as CSSProperties}>
          <span>内容</span>
          <textarea
            className="input preset-content"
            value={text}
            placeholder="AT+STATUS? 或 01 03 00 00"
            onChange={(e) => setText(e.target.value)}
          />
        </div>
      </FormDialog>

      <ConfirmDialog
        open={!!deleting}
        title={deleting?.kind === 'history' ? '删除历史？' : '删除预设？'}
        description={`确定删除${deleting?.kind === 'history' ? '历史' : '预设'}「${deleting?.label || ''}」吗？`}
        confirmText="删除"
        danger
        onCancel={() => setDeleting(null)}
        onConfirm={() => {
          const d = deleting;
          setDeleting(null);
          if (!d) return;
          if (d.kind === 'preset') removePreset(d.ref);
          else removeHistory(d.ref);
        }}
      />

      {/* 拖动中的悬浮卡片：跟随指针的半透明卡片（列表里的原行淡化为占位） */}
      {ghost &&
        (() => {
          const it =
            ghost.kind === 'preset'
              ? presets.find((p) => p.id === ghost.ref)
              : history.find((h) => h.key === ghost.ref);
          if (!it) return null;
          const label = itemLabel(it);
          return (
            <div
              className="item-drag-ghost"
              style={{ left: ghost.left, top: ghost.y - 15, width: ghost.width }}
            >
              <span className={`badge ${it.hex ? 'hex' : ''}`}>{it.hex ? 'HEX' : 'TEXT'}</span>
              {loops.includes(`${sid}|${itemKey(it)}`) && (
                <span className="badge loop">循环中</span>
              )}
              <span className="preset-text" title={label}>
                {label}
              </span>
            </div>
          );
        })()}
    </aside>
  );
}
