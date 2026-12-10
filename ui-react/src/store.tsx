import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  api,
  onConnClosed,
  onConnOpened,
  onConnWaiting,
  onRx,
  type PortItem,
} from './ipc';
import {
  DEFAULT_SETTINGS,
  DEFAULT_SHORTCUTS,
  type HistoryItem,
  type LineDir,
  type Preset,
  type RecvOptions,
  type SendItem,
  type SendOptions,
  type Session,
  type SessionParams,
  type Settings,
  type Tab,
  type LogLine,
} from './types';
import { decodeBytes, eolText, fmtTs, itemKey, parseHex, toHex, uid } from './utils';
import {
  feedFrame,
  forceFlush,
  frameConfigSignature,
  newFramerState,
  parseHexPattern,
} from './framing';
import type { FrameConfig } from './types';

const HIST_LIMIT = 20;

interface QueuedChunk {
  id: string;
  ts: number;
  /** 原始字节，分帧器需要按字节边界匹配标记 */
  data: Uint8Array;
  bytes: number;
  /** 已经由定时器/关闭动作切出的帧，flush 时直接成行 */
  framed?: boolean;
}

interface LastLine {
  ts: number;
  dir: LineDir;
  lineId: number;
}

export interface Store {
  ready: boolean;
  settings: Settings;
  updateSettings: (patch: Partial<Settings>) => void;
  sessions: Session[];
  activeId: string;
  active: Session | undefined;
  page: 'session' | 'config' | 'history';
  setPage: (p: 'session' | 'config' | 'history') => void;
  setActive: (id: string) => void;
  addSession: () => void;
  closeSession: (id: string) => Promise<void>;
  patchSession: (id: string, patch: Partial<Session> | ((s: Session) => Session)) => void;
  patchParams: (id: string, tab: Tab, patch: Record<string, unknown>) => void;
  ports: PortItem[];
  refreshPorts: () => void;
  connect: (id: string) => Promise<void>;
  disconnect: (id: string) => Promise<void>;
  sendItem: (sid: string, item: SendItem) => Promise<boolean>;
  sendDraft: (sid: string) => Promise<boolean>;
  clearLog: (sid: string) => void;
  toggleRecord: (sid: string, direct: boolean) => Promise<void>;
  setPaused: (sid: string, on: boolean) => void;
  stopLoops: () => void;
  history: HistoryItem[];
  clearHistory: () => void;
  /** 立即把当前配置与会话状态写盘（退出前调用，绕过防抖） */
  flushPersist: () => void;
  addPreset: (p: Omit<Preset, 'id'>) => void;
  removePreset: (id: string) => void;
  togglePresetChecked: (id: string, checked: boolean) => void;
  loops: string[];
  toggleLoop: (sid: string, item: SendItem) => void;
  toastMsg: string | null;
  toast: (msg: string) => void;
}

const Ctx = createContext<Store | null>(null);

function defaultParams(): SessionParams {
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

/* ---------------- 日志落盘（每会话一个自动记录文件 + 可选录制） ---------------- */

interface LogFileState {
  /** 文件里已写到哪一行（行 id） */
  id: number;
  /** 该行已写入的字符数（续写增量用） */
  written: number;
  /** 文件最后一行还没写换行符（等续写） */
  pending: boolean;
}

/** 把 UI 行数组换算成文件增量：行与行之间用 \r\n 收尾，最后一行保持悬空等续写 */
function fileDelta(lines: LogLine[], st: LogFileState | null): { delta: string; st: LogFileState } {
  const prefix = (l: LogLine) => `${fmtTs(l.ts)}\t${l.dir.toUpperCase()}\t`;
  /* 落盘保留结尾符：界面把 eol 单独渲染成标签，文件里仍是真实换行 */
  const plain = (l: LogLine) => `${l.text}${l.eol ?? ''}`;
  if (!lines.length) {
    return { delta: st?.pending ? '\r\n' : '', st: { id: 0, written: 0, pending: false } };
  }
  const idx = st ? lines.findIndex((l) => l.id === st.id) : -1;
  if (idx === -1) {
    // 首次写入或清屏后重记：先收掉上一条悬空行，再全量写入（最后一行悬空）
    let delta = st?.pending ? '\r\n' : '';
    for (let i = 0; i < lines.length - 1; i++) delta += `${prefix(lines[i])}${plain(lines[i])}\r\n`;
    const last = lines[lines.length - 1];
    delta += `${prefix(last)}${plain(last)}`;
    return { delta, st: { id: last.id, written: plain(last).length, pending: true } };
  }
  let delta = '';
  const prev = lines[idx];
  const prevText = plain(prev);
  if (prevText.length > st!.written) delta += prevText.slice(st!.written);
  for (let i = idx + 1; i < lines.length; i++) {
    delta += `\r\n${prefix(lines[i])}${plain(lines[i])}`;
  }
  const last = lines[lines.length - 1];
  return { delta, st: { id: last.id, written: plain(last).length, pending: true } };
}

/** 恢复实例时用到的持久化片段（旧配置可能缺字段，全部可选） */
interface SavedSessionState {
  recv?: Partial<RecvOptions>;
  send?: Partial<SendOptions>;
  draft?: string;
  presets?: Preset[];
  history?: HistoryItem[];
}

function makeSession(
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
    gap: { kind: 'gap', enabled: true, gapMs: 30 },
    delimiter: { kind: 'delimiter', enabled: false, startHex: '', endHex: '', include: 'both' },
  };
  const savedRecv = saved?.recv ?? {};
  const savedFrame = savedRecv.frameRules;
  const recv: RecvOptions = {
    hex: false,
    ts: true,
    encoding: 'utf-8',
    wrap: true,
    ...savedRecv,
    /* 重启后不应停留在「暂停显示」状态 */
    paused: false,
    frameRules: {
      gap: { ...baseFrame.gap, ...(savedFrame?.gap ?? {}) },
      delimiter: { ...baseFrame.delimiter, ...(savedFrame?.delimiter ?? {}) },
    },
  };
  const send: SendOptions = {
    hex: false,
    eol: '\\r\\n',
    loopMs: 1000,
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
    /* 预设与历史做浅拷贝，避免多个实例共享同一数组引用 */
    presets: (saved?.presets ?? []).map((p) => ({ ...p })),
    history: (saved?.history ?? []).slice(0, HIST_LIMIT),
  };
}

/** 把当前会话列表压成可持久化快照（含各实例的收发配置、草稿、预设与历史） */
function snapshotSessions(list: Session[], activeId: string) {
  const snap = list.map((s) => ({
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

/** 本地时间戳：2026-12-09 17-30-12-123 */
function nowStamp(): string {
  const d = new Date();
  const pad = (n: number, len = 2) => String(n).padStart(len, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(
    d.getMinutes()
  )}-${pad(d.getSeconds())}-${pad(d.getMilliseconds(), 3)}`;
}

export function StoreProvider({ children }: { children: React.ReactNode }) {
  const [ready, setReady] = useState(false);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [sessions, setSessions] = useState<Session[]>([]);
  const [activeId, setActiveId] = useState('');
  const [page, setPage] = useState<'session' | 'config' | 'history'>('session');
  const [ports, setPorts] = useState<PortItem[]>([]);
  const [loops, setLoops] = useState<string[]>([]);
  const [toastMsg, setToastMsg] = useState<string | null>(null);

  const sessionsRef = useRef<Session[]>([]);
  sessionsRef.current = sessions;
  const settingsRef = useRef<Settings>(settings);
  settingsRef.current = settings;
  const activeIdRef = useRef(activeId);
  activeIdRef.current = activeId;

  const queueRef = useRef<QueuedChunk[]>([]);
  const pendingRef = useRef<Map<string, QueuedChunk[]>>(new Map());
  const frameStateRef = useRef<Map<string, ReturnType<typeof newFramerState>>>(new Map());
  const frameTimerRef = useRef<Map<string, number>>(new Map());
  const frameSigRef = useRef<Map<string, string>>(new Map());
  const lastLineRef = useRef<Map<string, LastLine>>(new Map());
  const lineSeq = useRef(0);
  const rafRef = useRef(0);
  const sendingRef = useRef<Set<string>>(new Set());
  const loopsRef = useRef<Map<string, { id: number; sid: string; item: SendItem }>>(new Map());
  const timersRef = useRef<Map<string, { id: number; ms: number }>>(new Map());
  const toastTimer = useRef(0);
  const persistTimer = useRef(0);
  const fileLogState = useRef<Map<string, LogFileState>>(new Map());
  const logChain = useRef<Map<string, Promise<unknown>>>(new Map());
  const legacyCommands = useRef<unknown[]>([]);
  const scheduleRef = useRef<() => void>(() => {});

  const getFrameState = useCallback((sid: string) => {
    let st = frameStateRef.current.get(sid);
    if (!st) {
      st = newFramerState();
      frameStateRef.current.set(sid, st);
    }
    return st;
  }, []);

  const clearFrameTimer = useCallback((sid: string) => {
    const t = frameTimerRef.current.get(sid);
    if (t) window.clearTimeout(t);
    frameTimerRef.current.delete(sid);
  }, []);

  /**
   * 静默间隔到点后收帧；通过 scheduleRef 间接调用 flush，避免与 flush 形成闭包循环。
   * mode='gapOnly'：纯间隔断帧。定时器从首字节起算、不被后续数据重置，
   *   作为「最长 waitMs 必成帧」兜底——否则持续数据流会把静默期无限推后，
   *   字节数在涨、收发栏却一片空白。相邻字节间隔超阈值的即时切帧仍由 feedFrame 负责。
   * mode='mixed'：间隔 + 起止标记同时启用。切帧由标记完成，定时器只是静默收尾，
   *   每批数据都要重置（见 flush 里 forceFlush+clearFrameTimer）。否则固定间隔强制收帧
   *   会把「半个帧」切走，并把 framer 重置为 awaitingStart，导致下一批的帧头前字节被当噪声丢弃。
   */
  const armFrameTimer = useCallback((sid: string, waitMs: number, mode: 'gapOnly' | 'mixed') => {
    if (mode === 'gapOnly' && frameTimerRef.current.has(sid)) return;
    const prev = frameTimerRef.current.get(sid);
    if (prev) window.clearTimeout(prev);
    const t = window.setTimeout(() => {
      frameTimerRef.current.delete(sid);
      const st = frameStateRef.current.get(sid);
      if (!st) return;
      const f = forceFlush(st, 'timer');
      if (!f) return;
      queueRef.current.push({ id: sid, ts: f.ts, data: f.bytes, bytes: f.bytes.length, framed: true });
      scheduleRef.current();
    }, waitMs);
    frameTimerRef.current.set(sid, t);
  }, []);

  const pushFrame = useCallback((sid: string, frame: { ts: number; bytes: Uint8Array }) => {
    queueRef.current.push({
      id: sid,
      ts: frame.ts,
      data: frame.bytes,
      bytes: frame.bytes.length,
      framed: true,
    });
  }, []);

  /** 连接断开 / 会话关闭时把残余字节收成一帧 */
  const closeFramer = useCallback(
    (sid: string) => {
      clearFrameTimer(sid);
      const st = frameStateRef.current.get(sid);
      if (st) {
        const f = forceFlush(st, 'close');
        if (f) pushFrame(sid, f);
        frameStateRef.current.delete(sid);
      }
      frameSigRef.current.delete(sid);
    },
    [clearFrameTimer, pushFrame]
  );

  /* 规则变更时先把缓冲里的残余字节收成一帧，避免旧规则的数据被新规则吞掉 */
  useEffect(() => {
    for (const s of sessions) {
      const sig = frameConfigSignature(s.recv.frameRules);
      const old = frameSigRef.current.get(s.id);
      if (old !== undefined && old !== sig) {
        const f = forceFlush(getFrameState(s.id), 'config');
        if (f) pushFrame(s.id, f);
        clearFrameTimer(s.id);
        scheduleRef.current();
      }
      frameSigRef.current.set(s.id, sig);
    }
  }, [sessions, getFrameState, pushFrame, clearFrameTimer]);

  const enqueueLogOp = useCallback((sid: string, op: () => Promise<unknown>) => {
    const prev = logChain.current.get(sid) ?? Promise.resolve();
    const next = prev.then(op).catch(() => undefined);
    logChain.current.set(sid, next);
  }, []);

  const toast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToastMsg(null), 2200);
  }, []);

  /* ---------------- 日志 ---------------- */

  const pushLine = useCallback(
    (sid: string, dir: LineDir, text: string, hexText: string, eol?: string) => {
      const id = ++lineSeq.current;
      lastLineRef.current.set(sid, { ts: Date.now(), dir, lineId: id });
      setSessions((prev) =>
        prev.map((s) => {
          if (s.id !== sid) return s;
          const cap = settingsRef.current.logMaxLines;
          const lines = [...s.lines, { id, dir, ts: Date.now(), text, hexText, eol }];
          return { ...s, lines: lines.length > cap ? lines.slice(lines.length - cap) : lines };
        })
      );
    },
    []
  );

  const sys = useCallback(
    (sid: string, msg: string) => pushLine(sid, 'sys', msg, ''),
    [pushLine]
  );

  /* 每次会话状态提交后，把新增/续写的日志行同步写入落盘文件 */
  useEffect(() => {
    for (const s of sessions) {
      const st = fileLogState.current.get(s.id) ?? null;
      const { delta, st: next } = fileDelta(s.lines, st);
      fileLogState.current.set(s.id, next);
      if (delta) {
        const text = delta;
        enqueueLogOp(s.id, () => api.logAppend(s.id, text));
      }
    }
  }, [sessions, enqueueLogOp]);

  const flush = useCallback(() => {
    rafRef.current = 0;
    const q = queueRef.current;
    queueRef.current = [];
    if (!q.length) return;

    const byId = new Map<string, QueuedChunk[]>();
    for (const it of q) {
      const arr = byId.get(it.id);
      if (arr) arr.push(it);
      else byId.set(it.id, [it]);
    }

    setSessions((prev) =>
      prev.map((s) => {
        const items = byId.get(s.id);
        if (!items) return s;
        const bytes = items.reduce((n, it) => n + it.bytes, 0);

        if (s.recv.paused) {
          const pend = pendingRef.current.get(s.id) ?? [];
          pend.push(...items);
          pendingRef.current.set(s.id, pend);
          return { ...s, rx: s.rx + bytes, pendingCount: pend.length };
        }

        const cfg: FrameConfig = s.recv.frameRules;
        const framingOn = cfg.gap.enabled || cfg.delimiter.enabled;
        /* 起止标记是否真正可用：只要有一端配置了标记，切帧就以标记为准。
           混合模式下不能挂「固定间隔强制收帧」定时器：那会把半个缓冲切走、重置同步状态，
           导致标记之前的字节（如帧头）在下一批被当噪声丢弃。间隔只作为静默兜底由 feedFrame 判断。 */
        const delimUsable =
          cfg.delimiter.enabled &&
          (parseHexPattern(cfg.delimiter.startHex).length > 0 ||
            parseHexPattern(cfg.delimiter.endHex).length > 0);
        const st = getFrameState(s.id);
        const frames: Array<{ ts: number; bytes: Uint8Array }> = [];
        const raw: QueuedChunk[] = [];
        let waitMs: number | null = null;

        for (const it of items) {
          if (it.framed) {
            frames.push({ ts: it.ts, bytes: it.data });
            continue;
          }
          if (framingOn) {
            const r = feedFrame(st, it.data, it.ts, cfg);
            for (const f of r.frames) frames.push(f);
            if (r.waitMs != null) waitMs = r.waitMs;
          } else {
            /* 两条规则都关闭：保持旧行为，所有接收数据续写同一行 */
            raw.push(it);
          }
        }
        if (waitMs != null && !delimUsable) armFrameTimer(s.id, waitMs, 'gapOnly');
        else if (waitMs != null) armFrameTimer(s.id, waitMs, 'mixed');
        else clearFrameTimer(s.id);

        let lines = s.lines;
        let last = lastLineRef.current.get(s.id);
        const appendLine = (ts: number, bytes: Uint8Array, framed: boolean) => {
          if (lines === s.lines) lines = s.lines.slice();
          const id = ++lineSeq.current;
          lines.push({ id, dir: 'rx', ts, text: decodeBytes(bytes, s.recv.encoding), hexText: toHex(bytes) });
          if (framed) {
            lastLineRef.current.delete(s.id);
            last = undefined;
          } else {
            last = { ts, dir: 'rx', lineId: id };
            lastLineRef.current.set(s.id, last);
          }
        };

        for (const f of frames) appendLine(f.ts, f.bytes, true);
        for (const it of raw) {
          const canContinue =
            last && last.dir === 'rx' && lines.length > 0 && lines[lines.length - 1].id === last.lineId;
          if (canContinue && last) {
            if (lines === s.lines) lines = s.lines.slice();
            const idx = lines.length - 1;
            const t = lines[idx];
            lines[idx] = {
              ...t,
              text: t.text + decodeBytes(it.data, s.recv.encoding),
              hexText: t.hexText ? `${t.hexText} ${toHex(it.data)}` : toHex(it.data),
            };
            last.ts = it.ts;
            continue;
          }
          appendLine(it.ts, it.data, false);
        }
        const cap = settingsRef.current.logMaxLines;
        if (lines.length > cap) lines = lines.slice(lines.length - cap);
        return { ...s, lines, rx: s.rx + bytes };
      })
    );
  }, [armFrameTimer, clearFrameTimer, getFrameState]);

  const schedule = useCallback(() => {
    if (rafRef.current) return;
    rafRef.current = window.requestAnimationFrame(flush);
  }, [flush]);

  useEffect(() => {
    scheduleRef.current = schedule;
  }, [schedule]);

  const setPaused = useCallback(
    (sid: string, on: boolean) => {
      setSessions((prev) => prev.map((s) => (s.id === sid ? { ...s, recv: { ...s.recv, paused: on } } : s)));
      if (!on) {
        const pend = pendingRef.current.get(sid);
        if (pend && pend.length) {
          queueRef.current.push(...pend);
          pendingRef.current.delete(sid);
          setSessions((prev) => prev.map((s) => (s.id === sid ? { ...s, pendingCount: 0 } : s)));
          schedule();
        }
      }
    },
    [schedule]
  );

  const clearLog = useCallback((sid: string) => {
    lastLineRef.current.delete(sid);
    pendingRef.current.delete(sid);
    setSessions((prev) =>
      prev.map((s) => (s.id === sid ? { ...s, lines: [], rx: 0, tx: 0, pendingCount: 0 } : s))
    );
  }, []);

  /* ---------------- 会话 ---------------- */

  const patchSession = useCallback(
    (id: string, patch: Partial<Session> | ((s: Session) => Session)) => {
      setSessions((prev) =>
        prev.map((s) => (s.id === id ? (typeof patch === 'function' ? patch(s) : { ...s, ...patch }) : s))
      );
    },
    []
  );

  /* 开始 / 停止录制；direct=false 时先弹另存为让用户选位置和文件名 */
  const toggleRecord = useCallback(
    async (sid: string, direct: boolean) => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s) return;
      try {
        if (s.recPath) {
          await api.logRecordStop(sid);
          patchSession(sid, { recPath: undefined });
          toast('录制已停止并保存');
          return;
        }
        const stamp = nowStamp();
        let path: string | undefined;
        if (!direct) {
          const safe = stamp.replace(/[\\/:*?"<>| ]/g, '-');
          const picked = await api.pickSavePath(`record-${safe}-${sid}.log`);
          if (!picked) return;
          path = picked;
        }
        const recPath = await api.logRecordStart(sid, stamp, path);
        patchSession(sid, { recPath });
        toast(`录制中：${recPath}`);
      } catch (e) {
        toast(`录制失败：${String(e)}`);
      }
    },
    [patchSession, toast]
  );

  const patchParams = useCallback((id: string, tab: Tab, patch: Record<string, unknown>) => {
    setSessions((prev) =>
      prev.map((s) =>
        s.id === id ? { ...s, params: { ...s.params, [tab]: { ...s.params[tab], ...patch } } } : s
      )
    );
  }, []);

  const stopLoopsOf = useCallback((sid: string) => {
    for (const [k, v] of [...loopsRef.current]) {
      if (v.sid === sid) {
        window.clearInterval(v.id);
        loopsRef.current.delete(k);
      }
    }
    setLoops([...loopsRef.current.keys()]);
    const t = timersRef.current.get(sid);
    if (t) {
      window.clearInterval(t.id);
      timersRef.current.delete(sid);
    }
  }, []);

  const disconnect = useCallback(
    async (id: string) => {
      stopLoopsOf(id);
      try {
        await api.closeConn(id);
      } catch {
        /* 关闭失败不影响界面状态 */
      }
      patchSession(id, (s) => ({
        ...s,
        status: 'idle',
        label: '',
        send: { ...s.send, timer: false },
      }));
      sys(id, '已关闭连接');
    },
    [patchSession, stopLoopsOf, sys]
  );

  const connect = useCallback(
    async (id: string) => {
      const s = sessionsRef.current.find((x) => x.id === id);
      if (!s) return;
      try {
        let info;
        if (s.tab === 'serial') {
          const p = s.params.serial;
          if (!p.port) throw new Error('请先选择串口');
          info = await api.openSerial(id, {
            port: p.port,
            baud: Number(p.baud),
            dataBits: Number(p.dataBits),
            parity: p.parity,
            stopBits: Number(p.stopBits),
            flow: p.flow,
          });
        } else {
          info = await api.openNet(id, { ...s.params.net });
        }
        patchSession(id, { status: info.waiting ? 'waiting' : 'connected', label: info.label });
        /* 重开串口：按日期时间新建自动记录文件，不覆盖历史（必须在第一条日志写入前排队） */
        enqueueLogOp(id, () => api.logReset(id, nowStamp()));
        sys(id, `已打开：${info.label}${info.local ? `（本地 ${info.local}）` : ''}`);
      } catch (e) {
        sys(id, `打开失败：${String(e)}`);
        toast(String(e));
      }
    },
    [enqueueLogOp, patchSession, sys, toast]
  );

  const addSession = useCallback(() => {
    const n = sessionsRef.current.length + 1;
    /* 新实例继承「默认预设」模板，之后各自独立维护 */
    const s = makeSession(`接口 ${n}`, 'serial', undefined, undefined, {
      presets: settingsRef.current.presets,
    });
    setSessions((prev) => [...prev, s]);
    setActiveId(s.id);
    setPage('session');
  }, []);

  const closeSession = useCallback(
    async (id: string) => {
      stopLoopsOf(id);
      try {
        await api.dropSession(id);
      } catch {
        /* 忽略 */
      }
      closeFramer(id);
      schedule();
      lastLineRef.current.delete(id);
      pendingRef.current.delete(id);
      fileLogState.current.delete(id);
      setSessions((prev) => {
        const next = prev.filter((s) => s.id !== id);
        if (activeIdRef.current === id) setActiveId(next[0]?.id ?? '');
        return next;
      });
    },
    [closeFramer, schedule, stopLoopsOf]
  );

  const setActive = useCallback((id: string) => {
    setActiveId(id);
    setPage('session');
  }, []);

  /* ---------------- 发送 / 历史 / 循环 ---------------- */

  const record = useCallback((sid: string, item: SendItem) => {
    const key = itemKey(item);
    setSessions((prev) =>
      prev.map((s) => {
        if (s.id !== sid) return s;
        const next = [{ ...item, key, ts: Date.now() }, ...s.history.filter((h) => h.key !== key)];
        return { ...s, history: next.length > HIST_LIMIT ? next.slice(0, HIST_LIMIT) : next };
      })
    );
  }, []);

  const sendItem = useCallback(
    async (sid: string, item: SendItem): Promise<boolean> => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s) return false;
      if (s.status === 'idle') {
        sys(sid, '尚未建立连接');
        return false;
      }
      if (s.status === 'waiting') {
        sys(sid, '尚未有客户端接入');
        return false;
      }
      if (sendingRef.current.has(sid)) {
        sys(sid, '上一次发送尚未完成');
        return false;
      }

      const eol = eolText(item.eol);
      let dataBytes: number[];
      try {
        dataBytes = item.hex
          ? parseHex(item.text)
          : await api.encodeText(item.text, s.recv.encoding);
      } catch (e) {
        sys(sid, `发送内容有误：${String(e)}`);
        return false;
      }
      /* 结尾字节照常发出；日志里单独存 eol，正文与 hexText 都不含它 */
      const bytes = [...dataBytes, ...Array.from(eol, (ch) => ch.charCodeAt(0))];
      if (!bytes.length) {
        sys(sid, '没有可发送的内容');
        return false;
      }

      sendingRef.current.add(sid);
      try {
        await api.send(sid, bytes);
        const shown = item.hex ? toHex(dataBytes) : item.text;
        pushLine(sid, 'tx', shown, toHex(dataBytes), eol || undefined);
        setSessions((prev) => prev.map((x) => (x.id === sid ? { ...x, tx: x.tx + bytes.length } : x)));
        record(sid, item);
        return true;
      } catch (e) {
        sys(sid, `发送失败：${String(e)}`);
        return false;
      } finally {
        sendingRef.current.delete(sid);
      }
    },
    [pushLine, record, sys]
  );

  const sendDraft = useCallback(
    async (sid: string) => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s) return false;
      const text = s.draft;
      if (!text.trim()) return false;
      return sendItem(sid, { text, hex: s.send.hex, eol: s.send.eol });
    },
    [sendItem]
  );

  const toggleLoop = useCallback(
    (sid: string, item: SendItem) => {
      const key = `${sid}|${itemKey(item)}`;
      const cur = loopsRef.current.get(key);
      if (cur) {
        window.clearInterval(cur.id);
        loopsRef.current.delete(key);
        setLoops([...loopsRef.current.keys()]);
        return;
      }
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s || s.status === 'idle') {
        sys(sid, '尚未建立连接，循环未启动');
        return;
      }
      const id = window.setInterval(() => {
        const now = sessionsRef.current.find((x) => x.id === sid);
        if (!now || now.status === 'idle') {
          window.clearInterval(id);
          loopsRef.current.delete(key);
          setLoops([...loopsRef.current.keys()]);
          return;
        }
        void sendItem(sid, item);
      }, s.send.loopMs);
      loopsRef.current.set(key, { id, sid, item });
      setLoops([...loopsRef.current.keys()]);
    },
    [sendItem, sys]
  );

  /* 定时发送：跟随会话状态与循环间隔 */
  useEffect(() => {
    for (const s of sessions) {
      const want = s.send.timer && s.status !== 'idle';
      const cur = timersRef.current.get(s.id);
      if (want && (!cur || cur.ms !== s.send.loopMs)) {
        if (cur) window.clearInterval(cur.id);
        const id = window.setInterval(() => {
          void sendDraft(s.id);
        }, s.send.loopMs);
        timersRef.current.set(s.id, { id, ms: s.send.loopMs });
      } else if (!want && cur) {
        window.clearInterval(cur.id);
        timersRef.current.delete(s.id);
      }
    }
    for (const [sid, t] of [...timersRef.current]) {
      if (!sessions.some((s) => s.id === sid)) {
        window.clearInterval(t.id);
        timersRef.current.delete(sid);
      }
    }
  }, [sessions, sendDraft]);

  /* ---------------- 配置持久化 ---------------- */

  const persist = useCallback((next: Settings) => {
    /* 拖动滑块会连续触发，攒一下再落盘 */
    window.clearTimeout(persistTimer.current);
    persistTimer.current = window.setTimeout(() => {
      void api
        .saveConfig({ commands: legacyCommands.current, settings: next })
        .catch(() => undefined);
    }, 300);
  }, []);

  const updateSettings = useCallback(
    (patch: Partial<Settings>) => {
      setSettings((prev) => {
        const next = { ...prev, ...patch };
        persist(next);
        return next;
      });
    },
    [persist]
  );

  /* 立即落盘：退出 / 切到后台时绕过防抖，保证最后的输入不丢 */
  const flushPersist = useCallback(() => {
    window.clearTimeout(persistTimer.current);
    const { snap, idx } = snapshotSessions(sessionsRef.current, activeIdRef.current);
    const next = { ...settingsRef.current, sessions: snap, activeIndex: idx };
    void api.saveConfig({ commands: legacyCommands.current, settings: next }).catch(() => undefined);
  }, []);

  /* 选项卡变化后写回配置（防抖） */
  useEffect(() => {
    if (!ready) return;
    const t = window.setTimeout(() => {
      const { snap, idx } = snapshotSessions(sessionsRef.current, activeIdRef.current);
      const cur = settingsRef.current;
      const same = JSON.stringify(cur.sessions) === JSON.stringify(snap) && cur.activeIndex === idx;
      if (same) return;
      const next = { ...cur, sessions: snap, activeIndex: idx };
      setSettings(next);
      persist(next);
    }, 500);
    return () => window.clearTimeout(t);
  }, [sessions, activeId, ready, persist]);

  /* 窗口关闭 / 切后台时立即落盘兜底 */
  useEffect(() => {
    const flush = () => flushPersist();
    window.addEventListener('beforeunload', flush);
    const onVis = () => {
      if (document.visibilityState === 'hidden') flush();
    };
    document.addEventListener('visibilitychange', onVis);
    return () => {
      window.removeEventListener('beforeunload', flush);
      document.removeEventListener('visibilitychange', onVis);
    };
  }, [flushPersist]);

  /* ---------------- 主题 / 外观应用到 DOM ---------------- */

  useEffect(() => {
    const root = document.documentElement;
    const s = settings;
    const dark = s.theme === 'dark';
    root.setAttribute('data-theme', s.theme);
    root.setAttribute('data-shadow', s.cardShadow ? 'on' : 'off');

    root.style.setProperty('--accent', s.accent);
    root.style.setProperty('--accent-hover', dark ? shade(s.accent, 1.15) : shade(s.accent, 0.88));
    root.style.setProperty('--on-accent', onAccent(s.accent));
    root.style.setProperty('--ring', rgba(s.accent, dark ? 0.4 : 0.28));
    root.style.setProperty('--tint-tx', rgba(s.accent, dark ? 0.14 : 0.08));

    /* 日志方向标签配色（配置页独立设置） */
    root.style.setProperty('--tag-tx', s.tagTxFg);
    root.style.setProperty('--tag-rx', s.tagRxFg);
    root.style.setProperty('--tag-sys', s.tagSysFg);

    const r = s.radius;
    root.style.setProperty('--radius', `${r}px`);
    root.style.setProperty('--radius-ctl', `${Math.round(r * 0.7)}px`);
    root.style.setProperty('--radius-sm', `${Math.round(r * 0.55)}px`);

    /* 密度与细节：全部来自设置项，风格预设只是写同一批值 */
    root.style.setProperty('--ctl-h', `${s.ctlH}px`);
    root.style.setProperty('--gap', `${s.gap}px`);
    root.style.setProperty('--gap-pane', `${s.paneGap}px`);
    root.style.setProperty('--row-gap', `${s.rowGap}px`);
    root.style.setProperty('--ln-radius', `${s.logRadius}px`);
    root.style.setProperty('--ln-pad', `${s.logPadY}px 8px`);
    root.style.setProperty('--card-border', s.cardBorder ? '1px solid var(--hairline)' : '1px solid transparent');
    root.style.setProperty('--tag-bg', s.tagSolid ? 'var(--ctl)' : 'transparent');
    root.style.setProperty('--tag-color', s.tagSolid ? 'var(--text)' : 'var(--dim)');
    root.style.setProperty('--ln-bg-rx', s.logTint ? 'var(--tint-rx)' : 'transparent');
    root.style.setProperty('--ln-bg-tx', s.logTint ? 'var(--tint-tx)' : 'transparent');
    root.style.setProperty('--btn-pill', s.pillButtons ? '1' : '0');
  }, [settings]);

  /* ---------------- 启动：读配置、恢复选项卡、订阅事件 ---------------- */

  const refreshPorts = useCallback(() => {
    void api
      .listPorts()
      .then((list) => {
        setPorts(list);
        setSessions((prev) =>
          prev.map((s) =>
            s.tab === 'serial' && !s.params.serial.port && list[0]
              ? { ...s, params: { ...s.params, serial: { ...s.params.serial, port: list[0].name } } }
              : s
          )
        );
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    let alive = true;
    const unlisteners: Array<() => void> = [];

    void (async () => {
      try {
        const cfg = await api.getConfig();
        if (!alive) return;
        legacyCommands.current = cfg.commands ?? [];
        const merged: Settings = {
          ...DEFAULT_SETTINGS,
          ...(cfg.settings ?? {}),
          shortcuts: { ...DEFAULT_SHORTCUTS, ...(cfg.settings?.shortcuts ?? {}) },
          /* 旧配置只有一份 LF/CR 颜色，首次升级时分别继承 */
          lfFg: cfg.settings?.lfFg ?? cfg.settings?.invisTagFg ?? DEFAULT_SETTINGS.lfFg,
          lfBg: cfg.settings?.lfBg ?? cfg.settings?.invisTagBg ?? DEFAULT_SETTINGS.lfBg,
          crFg: cfg.settings?.crFg ?? cfg.settings?.invisTagFg ?? DEFAULT_SETTINGS.crFg,
          crBg: cfg.settings?.crBg ?? cfg.settings?.invisTagBg ?? DEFAULT_SETTINGS.crBg,
        };
        setSettings(merged);

        /* 旧配置没有 per-session 预设：用全局默认预设补齐；已显式存过（含空数组）则尊重原值 */
        const defaultPresets = (merged.presets ?? []).map((p) => ({ ...p }));
        const restored = (merged.sessions ?? []).map((x) =>
          makeSession(x.name, x.tab, x.params, x.customName, {
            recv: x.recv,
            send: x.send,
            draft: x.draft,
            presets: Array.isArray(x.presets) ? x.presets : defaultPresets,
            history: x.history,
          })
        );
        const list = restored.length
          ? restored
          : [makeSession('COM1', 'serial', undefined, undefined, { presets: defaultPresets })];
        setSessions(list);
        const idx = Math.min(Math.max(merged.activeIndex ?? 0, 0), list.length - 1);
        setActiveId(list[idx].id);
      } catch {
        const s = makeSession('COM1', 'serial', undefined, undefined, {
          presets: DEFAULT_SETTINGS.presets,
        });
        setSessions([s]);
        setActiveId(s.id);
      }

      const subs = await Promise.all([
        onRx((p) => {
          const s = sessionsRef.current.find((x) => x.id === p.id);
          if (!s) return;
          const bytes = Uint8Array.from(p.data);
          queueRef.current.push({ id: p.id, ts: p.ts, data: bytes, bytes: bytes.length });
          schedule();
        }),
        onConnOpened((p) => {
          patchSession(p.id, { status: 'connected', label: p.label });
          sys(p.id, `已连接：${p.label}`);
        }),
        onConnWaiting((p) => {
          closeFramer(p.id);
          schedule();
          patchSession(p.id, { status: 'waiting', label: p.label });
          sys(p.id, `客户端已断开，回到监听中：${p.label}`);
        }),
        onConnClosed((p) => {
          closeFramer(p.id);
          schedule();
          stopLoopsOf(p.id);
          patchSession(p.id, (s) => ({ ...s, status: 'idle', label: '', send: { ...s.send, timer: false } }));
          sys(p.id, `连接已关闭：${p.reason}`);
        }),
      ]);
      unlisteners.push(...subs);

      if (alive) {
        setReady(true);
        refreshPorts();
      }
    })();

    return () => {
      alive = false;
      unlisteners.forEach((u) => u());
      if (rafRef.current) window.cancelAnimationFrame(rafRef.current);
      for (const sid of Array.from(frameTimerRef.current.keys())) clearFrameTimer(sid);
    };
  }, [clearFrameTimer, closeFramer, patchSession, refreshPorts, schedule, stopLoopsOf, sys]);

  const active = useMemo(
    () => sessions.find((s) => s.id === activeId) ?? sessions[0],
    [sessions, activeId]
  );

  const value: Store = {
    ready,
    settings,
    updateSettings,
    sessions,
    activeId: active?.id ?? '',
    active,
    page,
    setPage,
    setActive,
    addSession,
    closeSession,
    patchSession,
    patchParams,
    ports,
    refreshPorts,
    connect,
    disconnect,
    sendItem,
    sendDraft,
    clearLog,
    toggleRecord,
    setPaused,
    stopLoops: () => stopLoopsOf(activeIdRef.current),
    /* 历史与预设都挂在当前实例上，随会话一起持久化 */
    history: active?.history ?? [],
    flushPersist,
    clearHistory: () => {
      const sid = activeIdRef.current;
      setSessions((prev) => prev.map((s) => (s.id === sid ? { ...s, history: [] } : s)));
    },
    addPreset: (p) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) =>
          s.id === sid ? { ...s, presets: [...s.presets, { ...p, id: uid('p') }] } : s
        )
      );
    },
    removePreset: (id) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) =>
          s.id === sid ? { ...s, presets: s.presets.filter((x) => x.id !== id) } : s
        )
      );
    },
    togglePresetChecked: (id, checked) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) =>
          s.id === sid
            ? { ...s, presets: s.presets.map((x) => (x.id === id ? { ...x, checked } : x)) }
            : s
        )
      );
    },
    loops,
    toggleLoop,
    toastMsg,
    toast,
  };

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useStore(): Store {
  const v = useContext(Ctx);
  if (!v) throw new Error('useStore 必须在 StoreProvider 内使用');
  return v;
}

/* 主题色派生（放在这里避免 store 与 utils 循环依赖） */
function shade(hex: string, f: number): string {
  const n = parseInt(hex.replace('#', ''), 16);
  const c = (v: number) => Math.max(0, Math.min(255, Math.round(v * f)));
  return `rgb(${c((n >> 16) & 255)}, ${c((n >> 8) & 255)}, ${c(n & 255)})`;
}
function rgba(hex: string, a: number): string {
  const n = parseInt(hex.replace('#', ''), 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}
function onAccent(hex: string): string {
  const n = parseInt(hex.replace('#', ''), 16);
  const r = (n >> 16) & 255;
  const g = (n >> 8) & 255;
  const b = n & 255;
  return (0.299 * r + 0.587 * g + 0.114 * b) / 255 > 0.62 ? '#111827' : '#ffffff';
}
