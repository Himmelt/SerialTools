import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { NetParams, Settings } from './types';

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

export interface RxPayload {
  id: string;
  data: number[];
  ts: number;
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

export interface SerialOpenConfig {
  port: string;
  baud: number;
  dataBits: number;
  parity: string;
  stopBits: number;
  flow: string;
}

export const api = {
  listPorts: () => invoke<PortItem[]>('list_ports'),
  listLocalIps: () => invoke<string[]>('list_local_ips'),
  openSerial: (id: string, cfg: SerialOpenConfig) => invoke<ConnInfo>('open_serial', { id, cfg }),
  openNet: (id: string, cfg: NetParams) => invoke<ConnInfo>('open_net', { id, cfg }),
  closeConn: (id: string) => invoke<void>('close_conn', { id }),
  dropSession: (id: string) => invoke<void>('drop_session', { id }),
  getStatus: (id: string) => invoke<ConnInfo | null>('get_status', { id }),
  send: (id: string, data: number[]) => invoke<number>('send_data', { id, data }),
  getConfig: () => invoke<AppConfig>('get_config'),
  saveConfig: (config: AppConfig) => invoke<void>('save_config', { config }),
  saveLog: (path: string, content: string) => invoke<void>('save_log', { path, content }),
  pickSavePath: (defaultName: string) => invoke<string | null>('pick_save_path', { defaultName }),
  pickDir: () => invoke<string | null>('pick_dir'),
  defaultDirs: () => invoke<{ logDir: string; recordDir: string }>('default_dirs'),
  openFolder: (path: string) => invoke<void>('open_folder', { path }),
  openUrl: (url: string) => invoke<void>('open_url', { url }),
  historyList: () => invoke<HistoryFile[]>('history_list'),
  historyDelete: (path: string) => invoke<void>('history_delete', { path }),
  historyOpen: (path: string) => invoke<void>('history_open', { path }),
  historyClear: () => invoke<number>('history_clear'),
  encodeText: (text: string, enc: string) => invoke<number[]>('encode_text', { text, enc }),
  defaultLogPath: () => invoke<string>('default_log_path'),
  logReset: (id: string, stamp: string) => invoke<string>('log_reset', { id, stamp }),
  logAppend: (id: string, text: string) => invoke<void>('log_append', { id, text }),
  logRecordStart: (id: string, stamp: string, path?: string) =>
    invoke<string>('log_record_start', { id, stamp, path: path ?? null }),
  logRecordStop: (id: string) => invoke<string | null>('log_record_stop', { id }),
  logExportCopy: (id: string, dest: string) => invoke<number>('log_export_copy', { id, dest }),
  logReveal: (id: string) => invoke<void>('log_reveal', { id }),
  winMinimize: () => invoke<void>('win_minimize'),
  winToggleMaximize: () => invoke<boolean>('win_toggle_maximize'),
  winClose: () => invoke<void>('win_close'),
  forceExit: () => invoke<void>('force_exit'),
  onCloseConfirm: (fn: (count: number) => void) => listen<number>('close-confirm', (e) => fn(e.payload)),
};

export function onRx(fn: (p: RxPayload) => void): Promise<UnlistenFn> {
  return listen<RxPayload>('rx', (e) => fn(e.payload));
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
