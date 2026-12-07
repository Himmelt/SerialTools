import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { NetParams, Settings } from './types';

export interface PortItem {
  name: string;
  desc: string;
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
  encodeText: (text: string, enc: string) => invoke<number[]>('encode_text', { text, enc }),
  defaultLogPath: () => invoke<string>('default_log_path'),
  winMinimize: () => invoke<void>('win_minimize'),
  winToggleMaximize: () => invoke<boolean>('win_toggle_maximize'),
  winClose: () => invoke<void>('win_close'),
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
