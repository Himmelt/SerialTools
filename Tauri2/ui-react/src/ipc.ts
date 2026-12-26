import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { LogLine, NetParams, RecvOptions, SendItem, SerialParams, Settings, UpdateSource } from './types';

export interface PortItem {
  name: string;
  /** 可读名称，如 USB-SERIAL CH340 */
  desc: string;
  /** 悬停详情：VID/PID、厂商、序列号 */
  detail: string;
}

export interface ConnInfo {
  kind: string;
  label: string;
  waiting: boolean;
  local?: string | null;
}

/** core 投递的一批已组装好的日志行；bytes 只统计接收字节 */
export interface RxPayload {
  id: string;
  lines: LogLine[];
  bytes: number;
}

export interface ConnPayload extends ConnInfo {
  id: string;
}

export interface ClosedPayload {
  id: string;
  reason: string;
}

export interface HistoryFile {
  name: string;
  path: string;
  size: number;
  modified: number;
  kind: 'log' | 'record';
}

export interface AppConfig {
  commands: unknown[];
  settings: Partial<Settings>;
}

export interface SendOutcome {
  line: LogLine;
  bytes: number;
}

export interface RecordStopOutcome {
  path: string;
  records: number;
}

export interface ExportUiOptions {
  format: 'text' | 'hex';
  encoding: string;
  withTs: boolean;
  withKind: boolean;
  includeSys: boolean;
  tzOffsetMinutes: number;
}

export interface ExportOutcome {
  records: number;
  bytes: number;
}

export interface UpdateInfo {
  current: string;
  latest: string;
  available: boolean;
  notes: string;
  assetName?: string | null;
  downloadUrl?: string | null;
  size: number;
  /** 该版本对应的 Release 页面（直达具体 tag） */
  releaseUrl?: string;
  /** 发布时间（ISO-8601 原文） */
  publishedAt?: string;
  /** 实际命中的更新源（自动源回退后为回退成功的那个） */
  source?: UpdateSource;
  /** 同一 Release 的 SHA256SUMS.txt 地址 */
  checksumUrl?: string | null;
  /** 期望的 SHA-256 */
  sha256?: string | null;
}

export interface ActiveConnection {
  id: string;
  /** serial / tcp-client / tcp-server / udp */
  kind: string;
  label: string;
  waiting: boolean;
}

export interface ActiveRecording {
  session: string;
  path: string;
  paused: boolean;
}

/** 退出 / 更新重启前需要确认的活动工作（Core 统一判定） */
export interface ActiveWork {
  connections: ActiveConnection[];
  recordings: ActiveRecording[];
}

export interface ExitReport {
  configSaved: boolean;
  flushedSessions: number;
  endedRecordings: number;
  errors: string[];
}

export type UpdateErrorFrom = 'check' | 'download' | 'install';

/** 后端状态机返回的阶段（与 Rust PhaseDto 对应） */
export type UpdatePhase =
  | { kind: 'idle' }
  | { kind: 'checking'; source: UpdateSource }
  | { kind: 'available'; info: UpdateInfo }
  | { kind: 'downloading'; info: UpdateInfo; downloaded: number; total: number }
  | { kind: 'verifying'; info: UpdateInfo }
  | { kind: 'ready'; info: UpdateInfo; path: string; sha256: string }
  | { kind: 'latest'; info: UpdateInfo }
  | { kind: 'ignored'; info: UpdateInfo }
  | { kind: 'error'; message: string; from: UpdateErrorFrom };

export interface UpdatePrefs {
  source: UpdateSource;
  autoCheck: boolean;
  ignoredVersion: string;
  lastCheckedAt: number;
}

export interface UpdateSnapshot {
  phase: UpdatePhase;
  prefs: UpdatePrefs;
  dialogOpen: boolean;
  cancelling: boolean;
  downloadStartedAt: number | null;
}

export const api = {
  listPorts: () => invoke<PortItem[]>('list_ports'),
  listLocalIps: () => invoke<string[]>('list_local_ips'),
  openSerial: (id: string, cfg: SerialParams, recv: RecvOptions, sessionName: string, stamp: string) =>
    invoke<ConnInfo>('open_serial', { id, cfg, recv, sessionName, stamp }),
  openNet: (id: string, cfg: NetParams, recv: RecvOptions, sessionName: string, stamp: string) =>
    invoke<ConnInfo>('open_net', { id, cfg, recv, sessionName, stamp }),
  closeConn: (id: string) => invoke<LogLine>('close_conn', { id }),
  dropSession: (id: string, wasConnecting: boolean) =>
    invoke<void>('drop_session', { id, wasConnecting }),
  getStatus: (id: string) => invoke<ConnInfo | null>('get_status', { id }),
  setRecvOptions: (id: string, opts: RecvOptions) =>
    invoke<void>('set_recv_options', { id, opts }),
  clearSession: (id: string) => invoke<void>('clear_session', { id }),
  sendItem: (id: string, item: SendItem, recvEncoding: string) =>
    invoke<SendOutcome>('send_item', { id, item, recvEncoding }),
  logSys: (id: string, text: string) => invoke<LogLine>('log_sys', { id, text }),
  getConfig: () => invoke<AppConfig>('get_config'),
  saveConfig: (config: AppConfig) => invoke<void>('save_config', { config }),
  pickSavePath: (defaultName: string) => invoke<string | null>('pick_save_path', { defaultName }),
  pickDir: () => invoke<string | null>('pick_dir'),
  defaultDirs: () => invoke<{ logDir: string; recordDir: string }>('default_dirs'),
  openFolder: (path: string) => invoke<void>('open_folder', { path }),
  openUrl: (url: string) => invoke<void>('open_url', { url }),
  historyList: () => invoke<HistoryFile[]>('history_list'),
  historyDelete: (path: string) => invoke<void>('history_delete', { path }),
  historyOpen: (path: string, opts: ExportUiOptions) =>
    invoke<void>('history_open', { path, opts }),
  historyClear: () => invoke<number>('history_clear'),
  logPath: (id: string) => invoke<string | null>('log_path', { id }),
  logRecordStart: (id: string, sessionName: string, stamp: string, path?: string) =>
    invoke<string>('log_record_start', { id, sessionName, stamp, path: path ?? null }),
  logRecordStop: (id: string) => invoke<RecordStopOutcome | null>('log_record_stop', { id }),
  logRecordPause: (id: string) => invoke<void>('log_record_pause', { id }),
  logRecordResume: (id: string) => invoke<void>('log_record_resume', { id }),
  exportSessionLog: (id: string, dest: string, opts: ExportUiOptions) =>
    invoke<ExportOutcome>('export_session_log', { id, dest, opts }),
  exportRawFile: (path: string, dest: string, opts: ExportUiOptions) =>
    invoke<ExportOutcome>('export_raw_file', { path, dest, opts }),
  logReveal: (id: string, opts: ExportUiOptions) => invoke<void>('log_reveal', { id, opts }),
  winMinimize: () => invoke<void>('win_minimize'),
  winToggleMaximize: () => invoke<boolean>('win_toggle_maximize'),
  winClose: () => invoke<void>('win_close'),
  activeWork: () => invoke<ActiveWork>('active_work'),
  gracefulExit: (config: AppConfig | null) => invoke<void>('graceful_exit', { config }),
  updateInit: () => invoke<UpdateSnapshot>('update_init'),
  updateSnapshot: () => invoke<UpdateSnapshot>('update_snapshot'),
  updateOpen: () => invoke<UpdateSnapshot>('update_open'),
  updateClose: () => invoke<UpdateSnapshot>('update_close'),
  updateCheck: () => invoke<UpdateSnapshot>('update_check'),
  updateSetSource: (source: UpdateSource) =>
    invoke<UpdateSnapshot>('update_set_source', { source }),
  updateToggleAutoCheck: () => invoke<UpdateSnapshot>('update_toggle_auto_check'),
  updateStartDownload: () => invoke<UpdateSnapshot>('update_start_download'),
  updateCancelDownload: () => invoke<UpdateSnapshot>('update_cancel_download'),
  updateIgnore: () => invoke<UpdateSnapshot>('update_ignore'),
  updateRestore: () => invoke<UpdateSnapshot>('update_restore'),
  applyUpdate: (path: string, config: AppConfig | null) => invoke<void>('apply_update', { path, config }),
  onExitRequested: (fn: (work: ActiveWork) => void) =>
    listen<ActiveWork>('exit-requested', (e) => fn(e.payload)),
};

export function onRx(fn: (p: RxPayload) => void): Promise<UnlistenFn> {
  return listen<RxPayload>('core-rx', (e) => fn(e.payload));
}
export function onConnOpened(fn: (p: ConnPayload) => void): Promise<UnlistenFn> {
  return listen<ConnPayload>('conn-opened', (e) => fn(e.payload));
}
export function onConnWaiting(fn: (p: ConnPayload) => void): Promise<UnlistenFn> {
  return listen<ConnPayload>('conn-waiting', (e) => fn(e.payload));
}
export function onConnClosed(fn: (p: ClosedPayload) => void): Promise<UnlistenFn> {
  return listen<ClosedPayload>('conn-closed', (e) => fn(e.payload));
}
export function onToast(fn: (msg: string) => void): Promise<UnlistenFn> {
  return listen<string>('toast-msg', (e) => fn(e.payload));
}
export function onUpdateState(fn: (snap: UpdateSnapshot) => void): Promise<UnlistenFn> {
  return listen<UpdateSnapshot>('update-state', (e) => fn(e.payload));
}
