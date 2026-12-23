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
  type ConfigTab,
  type HistoryItem,
  type LineDir,
  type Preset,
  type SendItem,
  type Session,
  type Settings,
  type Tab,
  type LogLine,
} from './types';
import { applyNewline, decodeBytes, eolText, fmtTs, itemKey, parseHex, toHex, uid } from './utils';
import { HIST_LIMIT, makeSession, restoreSessions, snapshotSessions } from './session';
import {
  feedFrame,
  forceFlush,
  frameConfigSignature,
  framingActive,
  newFramerState,
} from './framing';
import type { FrameConfig } from './types';
import type { FrameWait } from './framing';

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
  configTab: ConfigTab;
  setConfigTab: (t: ConfigTab) => void;
  setActive: (id: string) => void;
  addSession: () => void;
  closeSession: (id: string) => Promise<void>;
  patchSession: (id: string, patch: Partial<Session> | ((s: Session) => Session)) => void;
  patchParams: (id: string, tab: Tab, patch: Record<string, unknown>) => void;
  ports: PortItem[];
  refreshPorts: () => void;
  connect: (id: string, quiet?: boolean) => Promise<void>;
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
  /** 改一条预设（编辑弹窗里「保存」） */
  updatePreset: (id: string, patch: Partial<Omit<Preset, 'id'>>) => void;
  togglePresetChecked: (id: string, checked: boolean) => void;
  /** 预设拖拽排序：把 fromIndex 挪到 toIndex（拖动过程中实时换位） */
  reorderPresets: (fromIndex: number, toIndex: number) => void;
  /** 改一条历史（编辑弹窗里「保存」）；内容变了就按 itemKey 重算 key 并去重 */
  updateHistory: (key: string, patch: Partial<Omit<HistoryItem, 'key' | 'ts'>>) => void;
  removeHistory: (key: string) => void;
  /** 历史条目拖到预设卡：在预设末尾新增一条并从历史里删掉那一条 */
  moveHistoryToPreset: (key: string) => void;
  loops: string[];
  toggleLoop: (sid: string, item: SendItem) => void;
  toastMsg: string | null;
  toast: (msg: string) => void;
}

const Ctx = createContext<Store | null>(null);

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
  const [configTab, setConfigTab] = useState<ConfigTab>('appearance');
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
  /** 每个会话两条计时：空闲（每批重置）与间隔（从帧首字节起算） */
  const frameWaitRef = useRef<Map<string, { idleAt: number | null; intervalAt: number | null }>>(
    new Map()
  );
  const frameSigRef = useRef<Map<string, string>>(new Map());
  const lastLineRef = useRef<Map<string, LastLine>>(new Map());
  const lineSeq = useRef(0);
  const rafRef = useRef(0);
  const sendingRef = useRef<Set<string>>(new Set());
  const loopsRef = useRef<Map<string, { id: number; sid: string; item: SendItem }>>(new Map());
  const timersRef = useRef<Map<string, { id: number; ms: number }>>(new Map());
  /** 自动重连的间隔计时：键是会话 id */
  const reconnectRef = useRef<Map<string, { id: number; ms: number }>>(new Map());
  /** 正在打开连接的会话：避免重复发起（重连间隔到点时上一次可能还没返回） */
  const connectingRef = useRef<Set<string>>(new Set());
  /** 用户主动断开的会话：不触发自动重连 */
  const userClosedRef = useRef<Set<string>>(new Set());
  /** 本次运行里被动断开过的会话：只有这些会话才允许自动重连 */
  const passiveLostRef = useRef<Set<string>>(new Set());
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
    frameWaitRef.current.delete(sid);
  }, []);

  /**
   * 按空闲 / 间隔两条计时的较早者挂定时器；到点后按触发的规则收帧。
   * 通过 scheduleRef 间接调用 flush，避免与 flush 形成闭包循环。
   * 空闲计时每批数据重置（feedFrame 返回的 idleMs 从「现在」起算）；
   * 间隔计时从帧首字节起算（feedFrame 返回剩余窗口）。
   */
  const armFrameTimer = useCallback((sid: string, wait: FrameWait) => {
    const now = Date.now();
    const idleAt = wait.idleMs != null ? now + wait.idleMs : null;
    const intervalAt = wait.intervalMs != null ? now + wait.intervalMs : null;
    const at = Math.min(idleAt ?? Infinity, intervalAt ?? Infinity);
    const prev = frameTimerRef.current.get(sid);
    if (prev) window.clearTimeout(prev);
    if (!Number.isFinite(at)) {
      frameTimerRef.current.delete(sid);
      frameWaitRef.current.delete(sid);
      return;
    }
    frameWaitRef.current.set(sid, { idleAt, intervalAt });
    const t = window.setTimeout(() => {
      frameTimerRef.current.delete(sid);
      const due = frameWaitRef.current.get(sid);
      frameWaitRef.current.delete(sid);
      const st = frameStateRef.current.get(sid);
      if (!st || !due) return;
      const nowMs = Date.now();
      const idleDue = due.idleAt != null && nowMs >= due.idleAt;
      const f = forceFlush(st, idleDue ? 'idle' : 'interval');
      if (!f) return;
      queueRef.current.push({ id: sid, ts: f.ts, data: f.bytes, bytes: f.bytes.length, framed: true });
      scheduleRef.current();
    }, Math.max(0, at - now));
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
        const framingOn = framingActive(cfg);
        const st = getFrameState(s.id);
        const frames: Array<{ ts: number; bytes: Uint8Array }> = [];
        const raw: QueuedChunk[] = [];
        let wait: FrameWait | null = null;

        for (const it of items) {
          if (it.framed) {
            frames.push({ ts: it.ts, bytes: it.data });
            continue;
          }
          if (framingOn) {
            const r = feedFrame(st, it.data, it.ts, cfg);
            for (const f of r.frames) frames.push(f);
            wait = r.wait;
          } else {
            /* 三条规则都关闭：所有接收数据续写同一行 */
            raw.push(it);
          }
        }
        if (wait) armFrameTimer(s.id, wait);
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

  const stopReconnectOf = useCallback((sid: string) => {
    const r = reconnectRef.current.get(sid);
    if (r) {
      window.clearInterval(r.id);
      reconnectRef.current.delete(sid);
    }
  }, []);

  const disconnect = useCallback(
    async (id: string) => {
      stopLoopsOf(id);
      /* 用户主动断开：不再自动重连 */
      userClosedRef.current.add(id);
      passiveLostRef.current.delete(id);
      stopReconnectOf(id);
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
    [patchSession, stopLoopsOf, stopReconnectOf, sys]
  );

  const connect = useCallback(
    async (id: string, quiet = false) => {
      /* 用户明确要连接：清掉「主动关闭」标记 */
      userClosedRef.current.delete(id);
      if (!quiet) passiveLostRef.current.delete(id);
      const s = sessionsRef.current.find((x) => x.id === id);
      if (!s) return;
      if (s.status !== 'idle' || connectingRef.current.has(id)) return;
      connectingRef.current.add(id);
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
        passiveLostRef.current.delete(id);
        stopReconnectOf(id);
        patchSession(id, { status: info.waiting ? 'waiting' : 'connected', label: info.label });
        /* 重开串口：按日期时间新建自动记录文件，不覆盖历史（必须在第一条日志写入前排队） */
        enqueueLogOp(id, () => api.logReset(id, nowStamp()));
        sys(id, `${quiet ? '已自动重连' : '已打开'}：${info.label}${info.local ? `（本地 ${info.local}）` : ''}`);
      } catch (e) {
        /* 自动重连的失败不写日志也不弹提示，否则无人值守时会把日志刷爆 */
        if (!quiet) {
          sys(id, `打开失败：${String(e)}`);
          toast(String(e));
        }
      } finally {
        connectingRef.current.delete(id);
      }
    },
    [enqueueLogOp, patchSession, stopReconnectOf, sys, toast]
  );

  /** 该会话现在是否应该重连：开了开关、是被动断开的、且仍未连上 */
  const wantsReconnect = useCallback((s: Session) => {
    if (!s.send.autoReconnect || s.status !== 'idle') return false;
    if (userClosedRef.current.has(s.id) || !passiveLostRef.current.has(s.id)) return false;
    /* 只覆盖串口与 TCP 客户端：服务端断开后本来就在监听，UDP 没有「连接」可重连 */
    return s.tab === 'serial' || (s.tab === 'net' && s.params.net.mode === 'tcp-client');
  }, []);

  /** 按会话状态同步自动重连的间隔计时 */
  const syncReconnects = useCallback(() => {
    for (const s of sessionsRef.current) {
      const want = wantsReconnect(s);
      const cur = reconnectRef.current.get(s.id);
      const ms = Math.max(100, s.send.reconnectMs || 1000);
      if (want && (!cur || cur.ms !== ms)) {
        if (cur) window.clearInterval(cur.id);
        const sid = s.id;
        const id = window.setInterval(() => {
          const now = sessionsRef.current.find((x) => x.id === sid);
          if (!now || !wantsReconnect(now)) {
            stopReconnectOf(sid);
            return;
          }
          if (connectingRef.current.has(sid)) return;
          void connect(sid, true);
        }, ms);
        reconnectRef.current.set(sid, { id, ms });
      } else if (!want && cur) {
        window.clearInterval(cur.id);
        reconnectRef.current.delete(s.id);
      }
    }
    for (const sid of Array.from(reconnectRef.current.keys())) {
      if (!sessionsRef.current.some((x) => x.id === sid)) stopReconnectOf(sid);
    }
  }, [connect, stopReconnectOf, wantsReconnect]);

  /* 会话状态 / 开关 / 间隔任一变化后重新对齐重连计时 */
  useEffect(() => {
    syncReconnects();
  }, [sessions, syncReconnects]);

  const addSession = useCallback(() => {
    const n = sessionsRef.current.length + 1;
    /* 新实例从空白配置开始：预设与历史都为空，之后各自独立维护 */
    const s = makeSession(`接口 ${n}`, 'serial');
    setSessions((prev) => [...prev, s]);
    setActiveId(s.id);
    setPage('session');
  }, []);

  const closeSession = useCallback(
    async (id: string) => {
      stopLoopsOf(id);
      stopReconnectOf(id);
      userClosedRef.current.delete(id);
      passiveLostRef.current.delete(id);
      connectingRef.current.delete(id);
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
    [closeFramer, schedule, stopLoopsOf, stopReconnectOf]
  );

  const setActive = useCallback((id: string) => {
    setActiveId(id);
    setPage('session');
  }, []);

  /* ---------------- 发送 / 历史 / 循环 ---------------- */

  const record = useCallback((sid: string, item: SendItem) => {
    const key = itemKey(item);
    /* 历史条目自带完整发送设置；不把预设的 id / checked 混进来 */
    const entry: HistoryItem = {
      key,
      ts: Date.now(),
      name: item.name,
      text: item.text,
      hex: item.hex,
      eol: item.eol,
      useRecvEncoding: item.useRecvEncoding,
      encoding: item.encoding,
      newline: item.newline,
      loopMs: item.loopMs,
    };
    setSessions((prev) =>
      prev.map((s) => {
        if (s.id !== sid) return s;
        const next = [entry, ...s.history.filter((h) => h.key !== key)];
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
        /* 全部取条目自己的发送设置：编码 / 换行符 / 结尾都不再读发送卡 */
        const enc = item.useRecvEncoding ? s.recv.encoding : item.encoding;
        dataBytes = item.hex
          ? parseHex(item.text)
          : await api.encodeText(applyNewline(item.text, item.newline), enc);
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
      /* 从会话发送卡构造条目：发送设置整份带进条目里 */
      return sendItem(sid, {
        text,
        hex: s.send.hex,
        eol: s.send.eol,
        useRecvEncoding: s.send.useRecvEncoding,
        encoding: s.send.encoding,
        newline: s.send.newline,
        loopMs: s.send.loopMs,
      });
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
      /* 循环间隔用条目自己的设置，下限 10ms */
      const ms = Math.max(10, item.loopMs || 1000);
      const id = window.setInterval(() => {
        const now = sessionsRef.current.find((x) => x.id === sid);
        if (!now || now.status === 'idle') {
          window.clearInterval(id);
          loopsRef.current.delete(key);
          setLoops([...loopsRef.current.keys()]);
          return;
        }
        void sendItem(sid, item);
      }, ms);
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
    /* 自动模式跟随系统外观：监听 prefers-color-scheme，系统切换时实时重算 */
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const dark = s.theme === 'dark' || (s.theme === 'auto' && mq.matches);
      root.setAttribute('data-theme', dark ? 'dark' : 'light');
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
    };
    apply();
    if (s.theme !== 'auto') return;
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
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

        /* 恢复各实例（含收发配置、草稿、预设与历史）；旧配置的全局预设作为默认补齐 */
        const list = restoreSessions(merged.sessions, merged.presets ?? []);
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
          /* 被动断开：记下来，开了「自动重连」就按间隔继续尝试 */
          passiveLostRef.current.add(p.id);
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
      for (const sid of Array.from(reconnectRef.current.keys())) stopReconnectOf(sid);
    };
  }, [clearFrameTimer, closeFramer, patchSession, refreshPorts, schedule, stopLoopsOf, stopReconnectOf, sys]);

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
    configTab,
    setConfigTab,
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
    updatePreset: (id, patch) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) =>
          s.id === sid
            ? { ...s, presets: s.presets.map((x) => (x.id === id ? { ...x, ...patch } : x)) }
            : s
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
    reorderPresets: (fromIndex, toIndex) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) => {
          if (s.id !== sid) return s;
          const from = Math.min(Math.max(fromIndex, 0), s.presets.length - 1);
          const to = Math.min(Math.max(toIndex, 0), s.presets.length - 1);
          if (from === to) return s;
          const next = s.presets.slice();
          const [moved] = next.splice(from, 1);
          next.splice(to, 0, moved);
          return { ...s, presets: next };
        })
      );
    },
    updateHistory: (key, patch) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) => {
          if (s.id !== sid) return s;
          const cur = s.history.find((h) => h.key === key);
          if (!cur) return s;
          /* 内容变了就按 itemKey 重算 key，并保持「同内容只留一条」的去重语义（原位替换） */
          const nextKey = itemKey({ ...cur, ...patch });
          const updated: HistoryItem = { ...cur, ...patch, key: nextKey };
          const next = s.history
            .map((h) => (h.key === key ? updated : h))
            .filter((h, i, arr) => arr.findIndex((x) => x.key === h.key) === i);
          return { ...s, history: next };
        })
      );
    },
    removeHistory: (key) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) => (s.id === sid ? { ...s, history: s.history.filter((h) => h.key !== key) } : s))
      );
    },
    moveHistoryToPreset: (key) => {
      const sid = activeIdRef.current;
      setSessions((prev) =>
        prev.map((s) => {
          if (s.id !== sid) return s;
          const src = s.history.find((h) => h.key === key);
          if (!src) return s;
          /* 内容与发送设置整份带过去，末尾新增 */
          const preset: Preset = {
            id: uid('p'),
            name: src.name,
            text: src.text,
            hex: src.hex,
            eol: src.eol,
            useRecvEncoding: src.useRecvEncoding,
            encoding: src.encoding,
            newline: src.newline,
            loopMs: src.loopMs,
            checked: true,
          };
          return {
            ...s,
            presets: [...s.presets, preset],
            history: s.history.filter((h) => h.key !== key),
          };
        })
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
