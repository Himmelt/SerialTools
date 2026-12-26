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
  onToast,
  type AppConfig,
  type PortItem,
} from './ipc';
import {
  DEFAULT_SETTINGS,
  DEFAULT_SHORTCUTS,
  type ConfigTab,
  type HistoryItem,
  type Preset,
  type RecvOptions,
  type SendItem,
  type Session,
  type Settings,
  type Tab,
  type LogLine,
} from './types';
import { itemKey, uid } from './utils';
import { HIST_LIMIT, makeSession, restoreSessions, snapshotSessions } from './session';

/** 错误对象转显示文本（Tauri 的 invoke 失败一般直接 reject 字符串） */
function errText(e: unknown): string {
  return String(e).replace(/^Error:\s*/, '');
}

/** 会话展示名（与侧栏 / 录制文件名一致） */
function sessionDisplayName(s: Session): string {
  const custom = s.customName?.trim();
  if (custom) return custom;
  if (s.tab === 'serial') return s.params.serial.port || s.name;
  const p = s.params.net;
  if (p.mode === 'udp') return `UDP :${p.port}`;
  if (p.mode === 'tcp-server') return `监听 :${p.port}`;
  return `TCP :${p.port}`;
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
  /** 正在暂停录制的会话 id 列表（运行时状态，不持久化） */
  recPausedIds: string[];
  toggleRecordPause: (sid: string) => Promise<void>;
  setPaused: (sid: string, on: boolean) => void;
  stopLoops: () => void;
  history: HistoryItem[];
  clearHistory: () => void;
  /** 立即把当前配置与会话状态写盘（退出前调用，绕过防抖） */
  flushPersist: () => Promise<void>;
  /** 组装当前完整配置快照（退出 / 更新安装时交给 Core 统一收口） */
  buildConfig: () => AppConfig;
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

  const [recPausedIds, setRecPausedIds] = useState<string[]>([]);
  const recPausedRef = useRef<Set<string>>(new Set());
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
  const legacyCommands = useRef<unknown[]>([]);
  /** 已同步给 core 的 recv 选项（按对象引用判断是否需要再发） */
  const syncedRecvRef = useRef<Map<string, RecvOptions>>(new Map());
  /** RX 行队列：按 ~16ms 合并成批提交，避免满速时逐条 setState */
  const rxQueueRef = useRef<Map<string, { lines: LogLine[]; bytes: number }>>(new Map());
  const rxTimerRef = useRef(0);

  const toast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToastMsg(null), 2200);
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

  /* ---------------- 日志（行由 core 组装，前端只做批合并与裁剪） ---------------- */

  const appendBatches = useCallback(
    (batches: Map<string, { lines: LogLine[]; bytes: number }>) => {
      setSessions((prev) =>
        prev.map((s) => {
          const b = batches.get(s.id);
          if (!b) return s;
          const cap = settingsRef.current.logMaxLines;
          let lines = s.lines;
          for (const line of b.lines) {
            if (lines === s.lines) lines = s.lines.slice();
            const last = lines[lines.length - 1];
            if (last && last.id === line.id) lines[lines.length - 1] = line;
            else lines.push(line);
          }
          if (lines !== s.lines && lines.length > cap) lines = lines.slice(lines.length - cap);
          return { ...s, lines, rx: s.rx + b.bytes, pendingCount: 0 };
        })
      );
    },
    []
  );

  const flushRx = useCallback(() => {
    rxTimerRef.current = 0;
    const q = rxQueueRef.current;
    rxQueueRef.current = new Map();
    if (!q.size) return;
    appendBatches(q);
  }, [appendBatches]);

  /** 把一批日志行排进合并队列（~16ms 合并一次提交，对应 GPUI 的 LogInbox） */
  const enqueueBatch = useCallback(
    (sid: string, lines: LogLine[], bytes: number) => {
      if (!lines.length && !bytes) return;
      const cur = rxQueueRef.current.get(sid);
      if (cur) {
        if (lines.length) cur.lines.push(...lines);
        cur.bytes += bytes;
      } else {
        rxQueueRef.current.set(sid, { lines: lines.slice(), bytes });
      }
      if (!rxTimerRef.current) rxTimerRef.current = window.setTimeout(flushRx, 16);
    },
    [flushRx]
  );

  /** 追加一条 SYS 行（由后端统一编号并写入原始日志库） */
  const sys = useCallback(
    async (sid: string, msg: string) => {
      try {
        const line = await api.logSys(sid, msg);
        enqueueBatch(sid, [line], 0);
      } catch {
        /* 会话已关闭：忽略 */
      }
    },
    [enqueueBatch]
  );

  /** 接收选项有变化时同步给 core（按对象引用去重） */
  const syncRecv = useCallback((sid: string, recv: RecvOptions) => {
    if (syncedRecvRef.current.get(sid) === recv) return;
    syncedRecvRef.current.set(sid, recv);
    void api.setRecvOptions(sid, recv).catch(() => undefined);
  }, []);

  useEffect(() => {
    for (const s of sessions) syncRecv(s.id, s.recv);
  }, [sessions, syncRecv]);

  const setPaused = useCallback(
    (sid: string, on: boolean) => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s) return;
      const next: RecvOptions = { ...s.recv, paused: on };
      patchSession(sid, { recv: next });
      syncRecv(sid, next);
      void sys(sid, on ? '已暂停显示（原始数据继续记录）' : '已恢复显示');
    },
    [patchSession, syncRecv, sys]
  );

  const clearLog = useCallback((sid: string) => {
    rxQueueRef.current.delete(sid);
    void api.clearSession(sid).catch(() => undefined);
    setSessions((prev) =>
      prev.map((s) => (s.id === sid ? { ...s, lines: [], rx: 0, tx: 0, pendingCount: 0 } : s))
    );
  }, []);

  /* 开始 / 停止录制；direct=false 时先弹另存为让用户选位置和文件名 */
  const toggleRecord = useCallback(
    async (sid: string, direct: boolean) => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s) return;
      if (s.recPath) {
        recPausedRef.current.delete(sid);
        setRecPausedIds([...recPausedRef.current]);
        try {
          const out = await api.logRecordStop(sid);
          patchSession(sid, { recPath: undefined });
          if (out) toast(`录制已保存：${out.path}（${out.records} 条）`);
          else toast('录制已停止');
        } catch (e) {
          toast(`停止录制失败：${errText(e)}`);
        }
        return;
      }
      try {
        const stamp = nowStamp();
        let path: string | undefined;
        if (!direct) {
          const safe = stamp.replace(/[\\/:*?"<>| ]/g, '-');
          const picked = await api.pickSavePath(`record-${safe}.db`);
          if (!picked) return;
          path = picked;
        }
        const recPath = await api.logRecordStart(sid, sessionDisplayName(s), stamp, path);
        recPausedRef.current.delete(sid);
        setRecPausedIds([...recPausedRef.current]);
        patchSession(sid, { recPath });
        toast(`录制中：${recPath}`);
      } catch (e) {
        toast(`录制失败：${errText(e)}`);
      }
    },
    [patchSession, toast]
  );

  const toggleRecordPause = useCallback(
    async (sid: string) => {
      const s = sessionsRef.current.find((x) => x.id === sid);
      if (!s?.recPath) return;
      const paused = recPausedRef.current.has(sid);
      try {
        if (paused) {
          await api.logRecordResume(sid);
          recPausedRef.current.delete(sid);
          setRecPausedIds([...recPausedRef.current]);
          toast('录制继续');
        } else {
          await api.logRecordPause(sid);
          recPausedRef.current.add(sid);
          setRecPausedIds([...recPausedRef.current]);
          toast('录制已暂停');
        }
      } catch (e) {
        toast(`${paused ? '继续' : '暂停'}录制失败：${errText(e)}`);
      }
    },
    [toast]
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
        const line = await api.closeConn(id);
        enqueueBatch(id, [line], 0);
      } catch {
        /* 关闭失败不影响界面状态 */
      }
      patchSession(id, (s) => ({
        ...s,
        status: 'idle',
        label: '',
        send: { ...s.send, timer: false },
      }));
    },
    [enqueueBatch, patchSession, stopLoopsOf, stopReconnectOf]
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
        const stamp = nowStamp();
        const sessionName = sessionDisplayName(s);
        let info;
        if (s.tab === 'serial') {
          const p = s.params.serial;
          if (!p.port) throw new Error('请先选择串口');
          info = await api.openSerial(id, { ...p }, s.recv, sessionName, stamp);
        } else {
          info = await api.openNet(id, { ...s.params.net }, s.recv, sessionName, stamp);
        }
        passiveLostRef.current.delete(id);
        stopReconnectOf(id);
        patchSession(id, { status: info.waiting ? 'waiting' : 'connected', label: info.label });
        await sys(
          id,
          `${quiet ? '已自动重连' : '已打开'}：${info.label}${info.local ? `（本地 ${info.local}）` : ''}`
        );
      } catch (e) {
        /* 自动重连的失败不写日志也不弹提示，否则无人值守时会把日志刷爆 */
        if (!quiet) {
          await sys(id, `打开失败：${errText(e)}`);
          toast(errText(e));
        }
      } finally {
        connectingRef.current.delete(id);
      }
    },
    [patchSession, stopReconnectOf, sys, toast]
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
      const wasConnecting = connectingRef.current.delete(id);
      try {
        await api.dropSession(id, wasConnecting);
      } catch {
        /* 忽略 */
      }
      syncedRecvRef.current.delete(id);
      rxQueueRef.current.delete(id);
      recPausedRef.current.delete(id);
      setRecPausedIds([...recPausedRef.current]);
      setSessions((prev) => {
        const next = prev.filter((s) => s.id !== id);
        if (activeIdRef.current === id) setActiveId(next[0]?.id ?? '');
        return next;
      });
    },
    [stopLoopsOf, stopReconnectOf]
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
        void sys(sid, '尚未建立连接');
        return false;
      }
      if (s.status === 'waiting') {
        void sys(sid, '尚未有客户端接入');
        return false;
      }
      if (sendingRef.current.has(sid)) {
        void sys(sid, '上一次发送尚未完成');
        return false;
      }

      sendingRef.current.add(sid);
      try {
        /* 编码 / 换行 / HEX / 结尾字节 / TX 行落盘都在 core 侧完成 */
        const out = await api.sendItem(sid, item, s.recv.encoding);
        enqueueBatch(sid, [out.line], 0);
        setSessions((prev) => prev.map((x) => (x.id === sid ? { ...x, tx: x.tx + out.bytes } : x)));
        record(sid, item);
        return true;
      } catch (e) {
        void sys(sid, errText(e));
        return false;
      } finally {
        sendingRef.current.delete(sid);
      }
    },
    [enqueueBatch, record, sys]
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

  /* 当前完整配置快照：退出 / 更新安装时交给 Core（保存配置 + 刷写原始日志 + 结束录制统一收口） */
  const buildConfig = useCallback((): AppConfig => {
    const { snap, idx } = snapshotSessions(sessionsRef.current, activeIdRef.current);
    const next = { ...settingsRef.current, sessions: snap, activeIndex: idx };
    return { commands: legacyCommands.current, settings: next };
  }, []);

  /* 立即落盘：退出 / 切到后台时绕过防抖，保证最后的输入不丢 */
  const flushPersist = useCallback(() => {
    window.clearTimeout(persistTimer.current);
    return api.saveConfig(buildConfig()).catch(() => undefined);
  }, [buildConfig]);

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
          if (!sessionsRef.current.some((x) => x.id === p.id)) return;
          enqueueBatch(p.id, p.lines, p.bytes);
        }),
        onConnOpened((p) => {
          patchSession(p.id, { status: 'connected', label: p.label });
        }),
        onConnWaiting((p) => {
          stopLoopsOf(p.id);
          patchSession(p.id, (s) => ({
            ...s,
            status: 'waiting',
            label: p.label,
            send: { ...s.send, timer: false },
          }));
        }),
        onConnClosed((p) => {
          stopLoopsOf(p.id);
          patchSession(p.id, (s) => ({
            ...s,
            status: 'idle',
            label: '',
            send: { ...s.send, timer: false },
          }));
          /* 被动断开：记下来，开了「自动重连」就按间隔继续尝试 */
          passiveLostRef.current.add(p.id);
        }),
        onToast((msg) => toast(msg)),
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
      if (rxTimerRef.current) window.clearTimeout(rxTimerRef.current);
      for (const sid of Array.from(reconnectRef.current.keys())) stopReconnectOf(sid);
    };
  }, [enqueueBatch, patchSession, refreshPorts, stopLoopsOf, stopReconnectOf, toast]);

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
    recPausedIds,
    toggleRecordPause,
    setPaused,
    stopLoops: () => stopLoopsOf(activeIdRef.current),
    /* 历史与预设都挂在当前实例上，随会话一起持久化 */
    history: active?.history ?? [],
    flushPersist,
    buildConfig,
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
