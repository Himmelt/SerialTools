export type Tab = 'serial' | 'net';

export type ConfigTab = 'appearance' | 'storage' | 'log' | 'shortcuts' | 'about';

export type NetMode = 'tcp-client' | 'tcp-server' | 'udp';

/** 在线更新源：自动（AtomGit 优先、失败回退 GitHub）、GitHub 主仓库或 AtomGit 镜像仓库 */
export type UpdateSource = 'github' | 'atomgit';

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
  /** 本地绑定 IP，留空表示由系统选择 */
  localHost: string;
  /** 本地端口，0 表示由系统自动分配 */
  localPort: number;
  replyToSource: boolean;
}

export type SessionParams = { serial: SerialParams; net: NetParams };

export type LineDir = 'rx' | 'tx' | 'sys';

export interface LogLine {
  id: number;
  dir: LineDir;
  ts: number;
  /** 文本解码结果（TX 不含结尾符，结尾符单独存 eol） */
  text: string;
  /** 十六进制表示（TX 不含结尾字节） */
  hexText: string;
  /** TX 行的结尾符原文（\r\n / \n / \r），用于显示为 CR/LF 标签 */
  eol?: string;
}

/** 空闲断帧：每批字节重置计时，静默超过 idleMs 才收帧（默认开启 20ms） */
export interface IdleFrameRule {
  enabled: boolean;
  idleMs: number;
}

/** 间隔断帧：从帧首字节起算，满 intervalMs 强制收帧（固定窗口，默认关闭 50ms） */
export interface IntervalFrameRule {
  enabled: boolean;
  intervalMs: number;
}

/** 自定义断帧：按起止标记（十六进制字节序列）同步；任一标记可留空 */
export interface CustomFrameRule {
  enabled: boolean;
  /** 起始标记，如 "AA 55"；留空表示从当前缓冲开头成帧 */
  startHex: string;
  /** 结束标记，如 "0D 0A"；留空表示只靠起始标记同步 */
  endHex: string;
  /** 边界字节是否计入帧内容 */
  include: 'both' | 'none' | 'start' | 'end';
}

/** 三条规则可同时启用；任一规则先命中即切帧 */
export interface FrameConfig {
  idle: IdleFrameRule;
  interval: IntervalFrameRule;
  custom: CustomFrameRule;
}

export interface RecvOptions {
  hex: boolean;
  ts: boolean;
  /** 断帧规则：空闲 / 间隔 / 自定义可同时生效 */
  frameRules: FrameConfig;
  encoding: string;
  paused: boolean;
  /** 自动换行；关闭时超长行水平滚动 */
  wrap: boolean;
  /** 用 CR/LF 等标签显示不可见字符（随会话） */
  invis: boolean;
}

export interface SendOptions {
  hex: boolean;
  eol: string;
  loopMs: number;
  timer: boolean;
  /** 发送沿用接收编码（默认开）；关闭后改用下面的 encoding */
  useRecvEncoding: boolean;
  /** 独立的发送编码（useRecvEncoding 关闭时生效） */
  encoding: string;
  /** 发送框内换行的转换目标（\r / \n / \r\n）；默认 \n = 保持现状 */
  newline: string;
  /** 被动断开后持续重连（无人值守日志记录用）；随配置保存 */
  autoReconnect: boolean;
  /** 重连间隔（毫秒） */
  reconnectMs: number;
}

export type ConnStatus = 'idle' | 'waiting' | 'connected';

export interface Session {
  id: string;
  name: string;
  /** 双击选项卡改的名字；为空时回退到按端口/模式生成的标签 */
  customName?: string;
  /** 录制中的目标文件路径（仅运行时状态，不持久化） */
  recPath?: string;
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
  /** 该实例自己的发送预设（随会话持久化） */
  presets: Preset[];
  /** 该实例自己的发送历史（最近 20 条，去重，随会话持久化） */
  history: HistoryItem[];
}

/**
 * 一条可发送条目（预设 / 历史）自带的发送设置。
 * 发送与循环都只认条目自己的这套设置，不再读发送卡的当前值。
 */
export interface SendItem {
  name?: string;
  text: string;
  hex: boolean;
  eol: string;
  /** 发送沿用接收编码（默认开）；关闭后改用下面的 encoding */
  useRecvEncoding: boolean;
  /** 独立的发送编码（useRecvEncoding 关闭时生效） */
  encoding: string;
  /** 文本内换行的转换目标（\r / \n / \r\n）；默认 \n = 保持现状 */
  newline: string;
  /** 循环发送间隔（毫秒） */
  loopMs: number;
}

export interface Preset extends SendItem {
  id: string;
  checked: boolean;
}

export interface HistoryItem extends SendItem {
  key: string;
  ts: number;
}

export type StyleId = 'v1' | 'v2' | 'v3' | 'v4';
export type ThemeMode = 'light' | 'dark' | 'auto';

/** 可自定义的快捷键动作（鼠标类操作不在此列） */
export type ShortcutId =
  | 'newSession'
  | 'togglePause'
  | 'focusSearch'
  | 'clearLog'
  | 'stopLoops'
  | 'send'
  | 'toggleRecord'
  | 'toggleConfig'
  | 'toggleRight';
export type Shortcuts = Record<ShortcutId, string>;
export const DEFAULT_SHORTCUTS: Shortcuts = {
  newSession: 'Ctrl+N',
  togglePause: 'Ctrl+P',
  focusSearch: 'Ctrl+F',
  clearLog: 'Ctrl+L',
  stopLoops: 'Esc',
  send: 'Ctrl+Enter',
  toggleRecord: 'Ctrl+R',
  toggleConfig: 'Ctrl+,',
  toggleRight: 'Ctrl+\\',
};
export const SHORTCUT_LABELS: Record<ShortcutId, string> = {
  newSession: '新建接口会话',
  togglePause: '暂停 / 继续显示',
  focusSearch: '聚焦搜索',
  clearLog: '清空日志',
  stopLoops: '停止循环 / 定时发送',
  send: '发送内容',
  toggleRecord: '开始 / 停止录制',
  toggleConfig: '打开 / 关闭设置页',
  toggleRight: '切换右侧栏',
};

/** 密度与细节：这些才是真正驱动外观的参数，风格预设只是把它们一次写好 */
export interface Density {
  /** 控件高度 */
  ctlH: number;
  /** 卡片/行间距 */
  gap: number;
  /** 分栏间距 */
  paneGap: number;
  /** 表单行距 */
  rowGap: number;
  /** 日志行圆角 */
  logRadius: number;
  /** 日志行纵向内边距 */
  logPadY: number;
  /** 卡片描边 */
  cardBorder: boolean;
  /** 卡片阴影 */
  cardShadow: boolean;
  /** 日志整行淡色底 */
  logTint: boolean;
  /** 方向标签实底 */
  tagSolid: boolean;
  /** 胶囊按钮 */
  pillButtons: boolean;
}

export const DENSITY_KEYS = [
  'ctlH',
  'gap',
  'paneGap',
  'rowGap',
  'logRadius',
  'logPadY',
  'cardBorder',
  'cardShadow',
  'logTint',
  'tagSolid',
  'pillButtons',
] as const;

/** 风格预设写入的全部外观参数：密度细节 + 主题色 + 圆角 + 明暗主题 */
export type StyleValues = Density & { accent: string; radius: number; theme: ThemeMode };

export interface StylePreset {
  id: StyleId;
  name: string;
  desc: string;
  values: StyleValues;
}

export const STYLE_PRESETS: StylePreset[] = [
  {
    id: 'v1',
    name: '极简白',
    desc: '无描边、直角、蓝色强调，靠阴影分层',
    values: {
      theme: 'light',
      accent: '#2563eb',
      radius: 0,
      ctlH: 32,
      gap: 12,
      paneGap: 8,
      rowGap: 9,
      logRadius: 0,
      logPadY: 2,
      cardBorder: false,
      cardShadow: true,
      logTint: false,
      tagSolid: false,
      pillButtons: false,
    },
  },
  {
    id: 'v2',
    name: '柔和靛紫',
    desc: '大圆角、靛紫强调，日志整行淡色底，胶囊按钮',
    values: {
      theme: 'light',
      accent: '#5b4be0',
      radius: 20,
      ctlH: 34,
      gap: 14,
      paneGap: 8,
      rowGap: 11,
      logRadius: 8,
      logPadY: 3,
      cardBorder: false,
      cardShadow: true,
      logTint: true,
      tagSolid: false,
      pillButtons: true,
    },
  },
  {
    id: 'v3',
    name: '石墨高对比',
    desc: '细描边、中等圆角、靛紫强调，方向标签为实底方块',
    values: {
      theme: 'light',
      accent: '#5b4be0',
      radius: 14,
      ctlH: 28,
      gap: 8,
      paneGap: 6,
      rowGap: 7,
      logRadius: 4,
      logPadY: 1,
      cardBorder: true,
      cardShadow: false,
      logTint: false,
      tagSolid: true,
      pillButtons: false,
    },
  },
  {
    id: 'v4',
    name: '暗夜石墨',
    desc: '暗色底、细描边、亮紫强调，适合长时间暗光使用',
    values: {
      theme: 'dark',
      accent: '#8879F7',
      radius: 12,
      ctlH: 30,
      gap: 10,
      paneGap: 8,
      rowGap: 8,
      logRadius: 6,
      logPadY: 2,
      cardBorder: true,
      cardShadow: false,
      logTint: true,
      tagSolid: true,
      pillButtons: false,
    },
  },
];

export interface Settings extends Density {
  accent: string;
  radius: number;
  theme: ThemeMode;
  sideCollapsed: boolean;
  rightCollapsed: boolean;
  /** 各栏宽度（px），由分界线拖动得到 */
  sideW: number;
  leftW: number;
  rightW: number;
  /** 右栏「发送预设」占比（0~1），余下给「历史发送」 */
  presetRatio: number;
  /** 自动记录日志目录；留空表示应用数据目录下的 logs */
  logDir: string;
  /** 录制文件目录；留空表示与自动记录日志同目录 */
  recordDir: string;
  /** 手动点录制按钮时，直接写入录制目录（关闭则弹另存为） */
  recordDirectManual: boolean;
  /** 快捷键录制时，直接写入录制目录（关闭则弹另存为） */
  recordDirectShortcut: boolean;
  /** 可自定义快捷键 */
  shortcuts: Shortcuts;
  /** 在线更新源：GitHub（默认）或 AtomGit（国内可选），不自动切换 */
  updateSource: UpdateSource;
  /** 启动时自动检查更新 */
  autoCheckUpdate: boolean;
  /** 已跳过的版本号（空表示未忽略） */
  ignoredUpdateVersion: string;
  /** 上次成功完成检查更新的时间（Unix 毫秒，0 表示从未检查） */
  lastUpdateCheckAt: number;
  /** 日志缓冲行数上限，超出丢弃最早的行 */
  logMaxLines: number;
  /** 日志区字号（px） */
  logFontSize: number;
  /** 收发共用：用 CR/LF 等标签显示不可见字符 */
  invis: boolean;
  /** 方向标签 TX / RX / SYS 的前景 / 背景色 */
  tagTxFg: string;
  tagTxBg: string;
  tagRxFg: string;
  tagRxBg: string;
  tagSysFg: string;
  tagSysBg: string;
  /** LF / CR 标签独立配色 */
  lfFg: string;
  lfBg: string;
  crFg: string;
  crBg: string;
  /** 其他不可见字符标签（TAB/NUL…）的文字色 / 背景色 */
  invisTagFg: string;
  invisTagBg: string;
  sendHeight: number;
  /** 新建实例时的默认预设模板；已有实例各自维护自己的 presets */
  presets: Preset[];
  /** 重启后恢复的选项卡（含各实例的收发配置、草稿、预设与历史） */
  sessions: Array<{
    name: string;
    tab: Tab;
    params: SessionParams;
    customName?: string;
    /** 以下为各实例的持久化状态；旧配置缺失时回退到默认值 */
    recv?: RecvOptions;
    send?: SendOptions;
    draft?: string;
    presets?: Preset[];
    history?: HistoryItem[];
  }>;
  activeIndex: number;
}

/** 分栏尺寸上下限：拖动时统一按这里夹紧，避免某一块被挤没 */
export const PANE = {
  sideMin: 140,
  sideCollapsed: 60,
  leftMin: 270,
  midMin: 260,
  rightMin: 200,
  rightCollapsed: 0,
  /** 日志区 / 发送框 / 预设区的最小高度 */
  logMinH: 140,
  sendMinH: 110,
  presetMinH: 140,
} as const;

export const DEFAULT_SETTINGS: Settings = {
  /* 默认即「石墨高对比」预设（主题、主题色与圆角都来自它） */
  ...STYLE_PRESETS[2].values,
  sideCollapsed: false,
  rightCollapsed: false,
  sideW: 196,
  leftW: 304,
  rightW: 324,
  presetRatio: 0.55,
  logDir: '',
  recordDir: '',
  recordDirectManual: true,
  recordDirectShortcut: true,
  shortcuts: { ...DEFAULT_SHORTCUTS },
  updateSource: 'github',
  autoCheckUpdate: true,
  ignoredUpdateVersion: '',
  lastUpdateCheckAt: 0,
  logMaxLines: 3000,
  logFontSize: 12.5,
  invis: false,
  tagTxFg: '#5b4be0',
  tagTxBg: '#eef0ff',
  tagRxFg: '#0f766e',
  tagRxBg: '#e6f5f3',
  tagSysFg: '#6b7385',
  tagSysBg: '#eef0f3',
  lfFg: '#f59e0b',
  lfBg: '#3b2f14',
  crFg: '#f59e0b',
  crBg: '#3b2f14',
  invisTagFg: '#f59e0b',
  invisTagBg: '#3b2f14',
  sendHeight: 170,
  presets: [
    {
      id: 'p1',
      name: '查询版本',
      text: 'AT+VERSION?',
      hex: false,
      eol: '\\r\\n',
      useRecvEncoding: true,
      encoding: 'utf-8',
      newline: '\\n',
      loopMs: 1000,
      checked: true,
    },
    {
      id: 'p2',
      name: '读状态',
      text: 'AT+STATUS?',
      hex: false,
      eol: '\\r\\n',
      useRecvEncoding: true,
      encoding: 'utf-8',
      newline: '\\n',
      loopMs: 1000,
      checked: true,
    },
    {
      id: 'p3',
      name: '读保持寄存器',
      text: '01 03 00 00 00 02 C4 0B',
      hex: true,
      eol: '',
      useRecvEncoding: true,
      encoding: 'utf-8',
      newline: '\\n',
      loopMs: 1000,
      checked: true,
    },
  ],
  sessions: [],
  activeIndex: 0,
};
