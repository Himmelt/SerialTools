export type Tab = 'serial' | 'net';

export type NetMode = 'tcp-client' | 'tcp-server' | 'udp';

export interface SerialParams {
  port: string;
  baud: string;
  dataBits: string;
  parity: string;
  stopBits: string;
  flow: string;
}

export interface NetParams {
  mode: NetMode;
  host: string;
  port: number;
  localPort: number;
  replyToSource: boolean;
}

export type SessionParams = { serial: SerialParams; net: NetParams };

export type LineDir = 'rx' | 'tx' | 'sys';

export interface LogLine {
  id: number;
  dir: LineDir;
  ts: number;
  /** 文本解码结果 */
  text: string;
  /** 十六进制表示（不含时间戳/方向） */
  hexText: string;
}

export interface RecvOptions {
  hex: boolean;
  ts: boolean;
  frame: boolean;
  gapMs: number;
  encoding: string;
  paused: boolean;
}

export interface SendOptions {
  hex: boolean;
  eol: string;
  loopMs: number;
  timer: boolean;
}

export type ConnStatus = 'idle' | 'waiting' | 'connected';

export interface Session {
  id: string;
  name: string;
  tab: Tab;
  params: SessionParams;
  status: ConnStatus;
  label: string;
  rx: number;
  tx: number;
  lines: LogLine[];
  pendingCount: number;
  recv: RecvOptions;
  send: SendOptions;
  draft: string;
}

export interface SendItem {
  name?: string;
  text: string;
  hex: boolean;
  eol: string;
}

export interface Preset extends SendItem {
  id: string;
  checked: boolean;
}

export interface HistoryItem extends SendItem {
  key: string;
  ts: number;
}

export type StyleId = 'v1' | 'v2' | 'v3';
export type ThemeMode = 'light' | 'dark';

export interface Settings {
  style: StyleId;
  accent: string;
  radius: number;
  theme: ThemeMode;
  sideCollapsed: boolean;
  rightCollapsed: boolean;
  sendHeight: number;
  presets: Preset[];
  /** 重启后恢复的选项卡 */
  sessions: Array<{ name: string; tab: Tab; params: SessionParams }>;
  activeIndex: number;
}

export const DEFAULT_SETTINGS: Settings = {
  style: 'v2',
  accent: '#5b4be0',
  radius: 14,
  theme: 'light',
  sideCollapsed: false,
  rightCollapsed: false,
  sendHeight: 170,
  presets: [
    { id: 'p1', name: '查询版本', text: 'AT+VERSION?', hex: false, eol: '\\r\\n', checked: true },
    { id: 'p2', name: '读状态', text: 'AT+STATUS?', hex: false, eol: '\\r\\n', checked: true },
    { id: 'p3', name: '读保持寄存器', text: '01 03 00 00 00 02 C4 0B', hex: true, eol: '', checked: true },
  ],
  sessions: [],
  activeIndex: 0,
};
