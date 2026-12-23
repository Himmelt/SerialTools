/**
 * 会话（实例选项卡）的构造、快照与恢复。
 *
 * 这些是纯函数，不依赖 React，便于单元测试「保存 → 重启恢复」的往返，
 * 也保证 UI 层与持久化层对字段的处理始终一致。
 */
import type {
  CustomFrameRule,
  FrameConfig,
  HistoryItem,
  Preset,
  RecvOptions,
  SendItem,
  SendOptions,
  Session,
  SessionParams,
  Settings,
  Tab,
} from './types';

/**
 * 生成实例 id。与 utils.uid 等价，这里内联以保持本模块「零运行时导入」，
 * 便于用 Node 直接做单元测试（类型导入会被剥离，值导入则需打包）。
 */
function uid(prefix = 'id'): string {
  return `${prefix}${Date.now().toString(36)}${Math.random().toString(36).slice(2, 7)}`;
}

/** 每个实例保留的历史发送条数上限 */
export const HIST_LIMIT = 20;

/** 条目自带的发送设置的默认值（旧配置缺字段时逐条补齐） */
export const DEFAULT_ITEM_SEND = {
  useRecvEncoding: true,
  encoding: 'utf-8',
  newline: '\\n',
  loopMs: 1000,
} as const;

/**
 * 给一条预设 / 历史补齐发送设置。
 * 旧配置里没有这些字段（或是坏值），逐条补默认值，
 * 避免发送时读到 undefined 把编码 / 换行 / 循环间隔搞乱。
 */
export function normalizeSendItem<T extends Partial<SendItem>>(it: T): T & SendItem {
  const loopMs = Number((it as { loopMs?: unknown }).loopMs);
  return {
    ...it,
    useRecvEncoding: it.useRecvEncoding ?? DEFAULT_ITEM_SEND.useRecvEncoding,
    encoding: it.encoding || DEFAULT_ITEM_SEND.encoding,
    newline: it.newline || DEFAULT_ITEM_SEND.newline,
    loopMs: Number.isFinite(loopMs) && loopMs > 0 ? Math.round(loopMs) : DEFAULT_ITEM_SEND.loopMs,
  } as T & SendItem;
}

export function defaultParams(): SessionParams {
  return {
    serial: { port: '', baud: '115200', dataBits: '8', parity: 'none', stopBits: '1', flow: 'none' },
    net: {
      mode: 'tcp-client',
      host: '127.0.0.1',
      port: 502,
      localHost: '',
      localPort: 0,
      replyToSource: false,
    },
  };
}

/** 恢复实例时用到的持久化片段（旧配置可能缺字段，全部可选） */
export interface SavedSessionState {
  recv?: Partial<RecvOptions>;
  send?: Partial<SendOptions>;
  draft?: string;
  presets?: Preset[];
  history?: HistoryItem[];
}

/** 会话里需要持久化的部分（运行时状态如连接、日志、计数不在此列） */
export type SessionSnapshot = Settings['sessions'][number];

export function makeSession(
  name: string,
  tab: Tab,
  params?: SessionParams,
  customName?: string,
  saved?: SavedSessionState
): Session {
  /* 旧配置里没有 localHost 等新字段，逐层补默认值，避免受控输入变成 undefined */
  const d = defaultParams();
  const merged: SessionParams = params
    ? { serial: { ...d.serial, ...params.serial }, net: { ...d.net, ...params.net } }
    : d;

  /* 断帧规则嵌套较深，逐层合并，避免旧配置缺字段时受控输入变 undefined */
  const baseFrame: FrameConfig = {
    idle: { enabled: true, idleMs: 20 },
    interval: { enabled: false, intervalMs: 50 },
    custom: { enabled: false, startHex: '', endHex: '', include: 'both' },
  };
  const savedRecv = saved?.recv ?? {};
  /* 旧版本只有 gap（静默间隔）与 delimiter（起止标记）：迁移到新三条规则 */
  type LegacyFrame = {
    gap?: { enabled?: boolean; gapMs?: number };
    delimiter?: Partial<CustomFrameRule> & { kind?: string };
  };
  const savedFrame = savedRecv.frameRules as
    | (Partial<FrameConfig> & LegacyFrame)
    | undefined;
  const legacyGap = savedFrame?.gap;
  const legacyDelim = savedFrame?.delimiter;
  const idle = savedFrame?.idle
    ? { ...baseFrame.idle, ...savedFrame.idle }
    : legacyGap?.enabled && (legacyGap.gapMs ?? 0) > 0
      ? { enabled: true, idleMs: legacyGap.gapMs as number }
      : baseFrame.idle;
  const custom = savedFrame?.custom
    ? { ...baseFrame.custom, ...savedFrame.custom }
    : legacyDelim
      ? {
          enabled: !!legacyDelim.enabled,
          startHex: legacyDelim.startHex ?? '',
          endHex: legacyDelim.endHex ?? '',
          include: legacyDelim.include ?? 'both',
        }
      : baseFrame.custom;
  const recv: RecvOptions = {
    hex: false,
    ts: true,
    encoding: 'utf-8',
    wrap: true,
    invis: false,
    ...savedRecv,
    /* 重启后不应停留在「暂停显示」状态 */
    paused: false,
    frameRules: {
      idle,
      interval: { ...baseFrame.interval, ...(savedFrame?.interval ?? {}) },
      custom,
    },
  };
  const send: SendOptions = {
    hex: false,
    eol: '\\r\\n',
    loopMs: 1000,
    /* 发送编码：默认沿用接收编码；关掉开关后用发送卡自己的编码 */
    useRecvEncoding: true,
    encoding: 'utf-8',
    /* 发送框里的换行默认保持原样（\n） */
    newline: '\\n',
    /* 自动重连：默认关；间隔默认 1000 ms */
    autoReconnect: false,
    reconnectMs: 1000,
    ...(saved?.send ?? {}),
    /* 定时发送是运行时开关，重启后不自动开始 */
    timer: false,
  };

  return {
    id: uid('s'),
    name,
    customName,
    tab,
    params: merged,
    status: 'idle',
    label: '',
    rx: 0,
    tx: 0,
    lines: [],
    pendingCount: 0,
    recv,
    send,
    draft: saved?.draft ?? '',
    /* 预设与历史做浅拷贝，避免多个实例共享同一数组引用；逐条补齐发送设置 */
    presets: (saved?.presets ?? []).map((p) => ({ ...normalizeSendItem(p) })),
    history: (saved?.history ?? []).slice(0, HIST_LIMIT).map((h) => ({ ...normalizeSendItem(h) })),
  };
}

/** 把当前会话列表压成可持久化快照（含各实例的收发配置、草稿、预设与历史） */
export function snapshotSessions(
  list: Session[],
  activeId: string
): { snap: SessionSnapshot[]; idx: number } {
  const snap: SessionSnapshot[] = list.map((s) => ({
    name: s.name,
    customName: s.customName,
    tab: s.tab,
    params: s.params,
    recv: s.recv,
    send: s.send,
    draft: s.draft,
    presets: s.presets,
    history: s.history,
  }));
  const idx = Math.max(0, list.findIndex((s) => s.id === activeId));
  return { snap, idx };
}

/**
 * 从持久化快照恢复实例列表。
 * - 旧配置没有 per-session 预设：用传入的默认预设（全局 settings.presets）补齐；
 *   已显式存过（含空数组）则尊重原值。
 * - 完全没有快照时，创建一个带默认预设的空会话，避免界面无实例可用。
 */
export function restoreSessions(
  saved: Settings['sessions'] | undefined,
  defaultPresets: Preset[],
  fallbackName = 'COM1'
): Session[] {
  const defaults = defaultPresets.map((p) => ({ ...p }));
  const restored = (saved ?? []).map((x) =>
    makeSession(x.name, x.tab, x.params, x.customName, {
      recv: x.recv,
      send: x.send,
      draft: x.draft,
      presets: Array.isArray(x.presets) ? x.presets : defaults,
      history: x.history,
    })
  );
  return restored.length
    ? restored
    : [makeSession(fallbackName, 'serial', undefined, undefined, { presets: defaults })];
}
