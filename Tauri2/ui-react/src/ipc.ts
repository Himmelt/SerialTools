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
}

export interface UpdateProgress {
  downloaded: number;
  total: number;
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
  forceExit: () => invoke<void>('force_exit'),
  checkUpdate: (source: UpdateSource) => invoke<UpdateInfo>('check_update', { source }),
  downloadUpdate: (info: UpdateInfo) => invoke<string>('download_update', { info }),
  applyUpdate: (path: string) => invoke<void>('apply_update', { path }),
  onCloseConfirm: (fn: (count: number) => void) => listen<number>('close-confirm', (e) => fn(e.payload)),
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
export function onUpdateProgress(fn: (p: UpdateProgress) => void): Promise<UnlistenFn> {
  return listen<UpdateProgress>('update-progress', (e) => fn(e.payload));
}
