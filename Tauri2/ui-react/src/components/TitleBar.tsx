import { useEffect, useState, type ReactNode } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { api, onUpdateProgress, type UpdateInfo } from '../ipc';
import { useStore } from '../store';
import { SHORTCUT_LABELS, type Settings, type ShortcutId } from '../types';
import { comboParts } from '../utils';
import { FormDialog, ShortcutsDialog, type ShortcutRow } from './ui';

/** 应用图标标记：字母 S 走数字方波折线（与 src-tauri/icons/icon.svg 的 1.22 放大版同造型） */
function LogoMark() {
  return (
    <svg className="logo-mark" viewBox="100 100 312 312" aria-hidden="true">
      <path
        d="M365.8 136.4 H160.8 V256 H351.2 V375.6 H148.6"
        fill="none"
        stroke="currentColor"
        strokeWidth={73.2}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx={365.8} cy={136.4} r={24.4} fill="#2DD4BF" />
    </svg>
  );
}

/** 标题栏图标：微软官方 Fluent / Office 365 SVG 原路径 */
function OfficeIcon({ children }: { children: ReactNode }) {
  return (
    <svg className="panel-icon" viewBox="0 0 20 20" fill="currentColor" aria-hidden="true">
      {children}
    </svg>
  );
}
/* panel_left_20_regular */
const PanelLeftIcon = () => (
  <OfficeIcon><path d="M15 4a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM8.5 15H15a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2H8.5zM5 5a2 2 0 0 0-2 2v6c0 1.1.9 2 2 2h2.5V5z" /></OfficeIcon>
);
/* panel_right_20_regular */
const PanelRightIcon = () => (
  <OfficeIcon><path d="M18 6a3 3 0 0 0-3-3H5a3 3 0 0 0-3 3v7a3 3 0 0 0 3 3h10a3 3 0 0 0 3-3zm-6.5-2v11H5a2 2 0 0 1-2-2V6c0-1.1.9-2 2-2zm1 0H15a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-2.5z" /></OfficeIcon>
);
/* 检查更新：云朵 + 下载箭头（与 GPUI 的 cloud-download.svg 同源） */
const CloudDownloadIcon = () => (
  <OfficeIcon>
    <g fill="none" stroke="currentColor" strokeWidth={1.4} strokeLinecap="round" strokeLinejoin="round">
      <path d="M6.1 15.4h7.7a3.2 3.2 0 0 0 .5-6.36 4.6 4.6 0 0 0-8.84-1.24A3.8 3.8 0 0 0 6.1 15.4Z" />
      <path d="M10 8.7v4.5M8.3 11.6l1.7 1.7 1.7-1.7" />
    </g>
  </OfficeIcon>
);
/* GitHub 标记（与 GPUI 的 github.svg 同源） */
const GithubIcon = () => (
  <OfficeIcon>
    <path transform="translate(2 2)" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
  </OfficeIcon>
);
/* info_20_regular（与 GPUI 的 info.svg 同源） */
const InfoIcon = () => (
  <OfficeIcon>
    <g fill="none" stroke="currentColor" strokeWidth={1.4} strokeLinecap="round" strokeLinejoin="round">
      <circle cx="10" cy="10" r="7" />
      <path d="M10 9.2v4.2M10 6.4v.1" />
    </g>
  </OfficeIcon>
);
/* keyboard_20_regular */
const KeyboardIcon = () => (
  <OfficeIcon><path d="M5 12.5c0-.28.22-.5.5-.5h9a.5.5 0 0 1 0 1h-9a.5.5 0 0 1-.5-.5M11.5 8a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5m3.75-.75a.75.75 0 1 1-1.5 0 .75.75 0 0 1 1.5 0M5.5 8a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5m2.25 1.75a.75.75 0 1 1-1.5 0 .75.75 0 0 1 1.5 0m2.25.75A.75.75 0 1 0 10 9a.75.75 0 0 0 0 1.5m3.76-.75a.75.75 0 1 1-1.5 0 .75.75 0 0 1 1.5 0M8.5 8a.75.75 0 1 0 0-1.5.75.75 0 0 0 0 1.5M2 5.5C2 4.67 2.67 4 3.5 4h13c.83 0 1.5.67 1.5 1.5v8c0 .83-.67 1.5-1.5 1.5h-13A1.5 1.5 0 0 1 2 13.5zM3.5 5a.5.5 0 0 0-.5.5v8c0 .28.22.5.5.5h13a.5.5 0 0 0 .5-.5v-8a.5.5 0 0 0-.5-.5z" /></OfficeIcon>
);
/* weather_sunny_20_regular */
const SunIcon = () => (
  <OfficeIcon><path d="M10 2c.28 0 .5.22.5.5v1a.5.5 0 0 1-1 0v-1c0-.28.22-.5.5-.5m0 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8m0-1a3 3 0 1 1 0-6 3 3 0 0 1 0 6m7.5-2.5a.5.5 0 0 0 0-1h-1a.5.5 0 0 0 0 1zM10 16c.28 0 .5.22.5.5v1a.5.5 0 0 1-1 0v-1c0-.28.22-.5.5-.5m-6.5-5.5a.5.5 0 0 0 0-1H2.46a.5.5 0 0 0 0 1zm.65-6.35c.2-.2.5-.2.7 0l1 1a.5.5 0 1 1-.7.7l-1-1a.5.5 0 0 1 0-.7m.7 11.7a.5.5 0 0 1-.7-.7l1-1a.5.5 0 0 1 .7.7zm11-11.7a.5.5 0 0 0-.7 0l-1 1a.5.5 0 0 0 .7.7l1-1a.5.5 0 0 0 0-.7m-.7 11.7a.5.5 0 0 0 .7-.7l-1-1a.5.5 0 0 0-.7.7z" /></OfficeIcon>
);
/* 月亮 + 两颗星：月牙由内外两段拟合圆弧描边拼成（宽 .95，圆头），左上两颗四角星 */
const MoonIcon = () => (
  <OfficeIcon>
    <path
      d="M11.72 5.68A5.744 5.744 0 1 1 6.64 14.57A6.745 6.745 0 0 0 11.72 5.68"
      fill="none"
      stroke="currentColor"
      strokeWidth={0.95}
      strokeLinecap="round"
      strokeLinejoin="round"
    />
    <path d="M4.9 2.5 5.38 4.12 7 4.6 5.38 5.08 4.9 6.7 4.42 5.08 2.8 4.6 4.42 4.12ZM8.15 6.15 8.46 7.14 9.45 7.45 8.46 7.76 8.15 8.75 7.84 7.76 6.85 7.45 7.84 7.14Z" />
  </OfficeIcon>
);
/* 自动（跟随系统）：左上角小太阳 + 右下角圆弧弯月（暗色图标的两颗星换成太阳） */
const AutoIcon = () => (
  <OfficeIcon>
    <path
      d="M11.72 5.68A5.744 5.744 0 1 1 6.64 14.57A6.745 6.745 0 0 0 11.72 5.68"
      fill="none"
      stroke="currentColor"
      strokeWidth={0.95}
      strokeLinecap="round"
      strokeLinejoin="round"
    />
    <g transform="translate(2.1 2.1) scale(.38)">
      <path d="M10 2c.28 0 .5.22.5.5v1a.5.5 0 0 1-1 0v-1c0-.28.22-.5.5-.5m0 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8m0-1a3 3 0 1 1 0-6 3 3 0 0 1 0 6m7.5-2.5a.5.5 0 0 0 0-1h-1a.5.5 0 0 0 0 1zM10 16c.28 0 .5.22.5.5v1a.5.5 0 0 1-1 0v-1c0-.28.22-.5.5-.5m-6.5-5.5a.5.5 0 0 0 0-1H2.46a.5.5 0 0 0 0 1zm.65-6.35c.2-.2.5-.2.7 0l1 1a.5.5 0 1 1-.7.7l-1-1a.5.5 0 0 1 0-.7m.7 11.7a.5.5 0 0 1-.7-.7l1-1a.5.5 0 0 1 .7.7zm11-11.7a.5.5 0 0 0-.7 0l-1 1a.5.5 0 0 0 .7.7l1-1a.5.5 0 0 0 0-.7m-.7 11.7a.5.5 0 0 0 .7-.7l-1-1a.5.5 0 0 0-.7.7z" />
    </g>
  </OfficeIcon>
);
const THEME_NEXT: Record<Settings['theme'], Settings['theme']> = {
  light: 'dark',
  dark: 'auto',
  auto: 'light',
};
const THEME_TITLE: Record<Settings['theme'], string> = {
  light: '主题·亮色',
  dark: '主题·暗色',
  auto: '主题·自动',
};
/* 窗口控制：minimize / maximize / restore / dismiss */
const MinimizeIcon = () => (
  <OfficeIcon><path d="M4 10h12" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" /></OfficeIcon>
);
const MaximizeIcon = () => (
  <OfficeIcon><path d="M3 5c0-1.1.9-2 2-2h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zm2-1a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1z" /></OfficeIcon>
);
const RestoreIcon = () => (
  <OfficeIcon>
    <rect x="7" y="3" width="10" height="10" rx="1" fill="none" stroke="currentColor" strokeWidth={1.4} />
    <rect x="3" y="7" width="10" height="10" rx="1" fill="var(--panel)" stroke="currentColor" strokeWidth={1.4} />
  </OfficeIcon>
);
const CloseIcon = () => (
  <OfficeIcon><path d="m4.09 4.22.06-.07a.5.5 0 0 1 .63-.06l.07.06L10 9.29l5.15-5.14a.5.5 0 0 1 .63-.06l.07.06c.18.17.2.44.06.63l-.06.07L10.71 10l5.14 5.15c.18.17.2.44.06.63l-.06.07a.5.5 0 0 1-.63.06l-.07-.06L10 10.71l-5.15 5.14a.5.5 0 0 1-.63.06l-.07-.06a.5.5 0 0 1-.06-.63l.06-.07L9.29 10 4.15 4.85a.5.5 0 0 1-.06-.63l.06-.07z" /></OfficeIcon>
);

function shortcutRows(settings: Settings): ShortcutRow[] {
  return [
    ...(Object.keys(SHORTCUT_LABELS) as ShortcutId[]).map((id) => ({
      label: SHORTCUT_LABELS[id],
      combos: [comboParts(settings.shortcuts[id])],
    })),
    { label: '日志字号', combos: [['Ctrl', '滚轮']] },
    { label: '重命名选项卡', combos: [['双击']] },
  ];
}

type UpdateView =
  | { phase: 'checking' }
  | { phase: 'available'; info: UpdateInfo }
  | { phase: 'downloading'; info: UpdateInfo; downloaded: number; total: number }
  | { phase: 'ready'; info: UpdateInfo; path: string }
  | { phase: 'error'; message: string };

const errText = (e: unknown) => String(e).replace(/^Error:\s*/, '');

export function TitleBar() {
  const { settings, updateSettings, setPage, setConfigTab, toast, flushPersist } = useStore();
  const [scOpen, setScOpen] = useState(false);
  const [maximized, setMaximized] = useState(false);
  const [update, setUpdate] = useState<UpdateView | null>(null);

  useEffect(() => {
    const p = onUpdateProgress((pr) => {
      setUpdate((cur) =>
        cur && cur.phase === 'downloading'
          ? {
              ...cur,
              downloaded: pr.downloaded,
              total: pr.total > 0 ? pr.total : cur.total || cur.info.size,
            }
          : cur
      );
    });
    return () => {
      void p.then((unlisten) => unlisten());
    };
  }, []);

  /* 最大化图标跟随窗口状态；双击标题栏最大化时也能同步 */
  useEffect(() => {
    const win = getCurrentWindow();
    let alive = true;
    let unlisten: (() => void) | undefined;
    const sync = () => {
      void win.isMaximized().then((v) => { if (alive) setMaximized(v); }).catch(() => undefined);
    };
    sync();
    void win.onResized(sync).then((fn) => {
      unlisten = fn;
      if (!alive) fn();
    });
    return () => {
      alive = false;
      unlisten?.();
    };
  }, []);

  const toggleMaximize = async () => {
    try {
      setMaximized(await api.winToggleMaximize());
    } catch {
      /* 窗口不可用时保持原状态 */
    }
  };

  const checkUpdate = async () => {
    if (update && update.phase !== 'error') return;
    setUpdate({ phase: 'checking' });
    try {
      const info = await api.checkUpdate();
      if (!info.available) {
        setUpdate(null);
        toast('当前已是最新版本');
        return;
      }
      setUpdate({ phase: 'available', info });
    } catch (e) {
      setUpdate(null);
      toast(`检查更新失败：${errText(e)}`);
    }
  };

  const startDownload = async (info: UpdateInfo) => {
    setUpdate({ phase: 'downloading', info, downloaded: 0, total: info.size });
    try {
      const path = await api.downloadUpdate(info);
      setUpdate({ phase: 'ready', info, path });
    } catch (e) {
      setUpdate({ phase: 'error', message: `下载更新失败：${errText(e)}` });
    }
  };

  const restartForUpdate = async (path: string) => {
    try {
      await flushPersist();
      await api.applyUpdate(path);
    } catch (e) {
      setUpdate({ phase: 'error', message: `重启更新失败：${errText(e)}` });
    }
  };

  let updateTitle = '检查更新';
  let updateDescription = '正在检查是否有新版本…';
  let updateBody: ReactNode = null;
  let updateActions: ReactNode = <span />;
  if (update) {
    if (update.phase === 'checking') {
      updateTitle = '检查更新';
      updateDescription = '正在从 GitHub 获取最新版本信息…';
      updateBody = <div className="update-progress-text">正在连接 GitHub…</div>;
    } else if (update.phase === 'available') {
      updateTitle = `发现新版本 v${update.info.latest}`;
      updateDescription = `当前版本 v${update.info.current}，最新版本 v${update.info.latest}。`;
      updateBody = (
        <pre className="update-notes">{update.info.notes.trim() || '暂无更新说明'}</pre>
      );
      updateActions = (
        <>
          <button type="button" className="btn sm ghost" onClick={() => setUpdate(null)}>
            稍后
          </button>
          <button
            type="button"
            className="btn sm primary"
            onClick={() => void startDownload(update.info)}
          >
            下载并更新
          </button>
        </>
      );
    } else if (update.phase === 'downloading') {
      const total = update.total > 0 ? update.total : update.info.size;
      const pct = total > 0 ? Math.min(100, Math.floor((update.downloaded / total) * 100)) : 0;
      updateTitle = `正在下载 v${update.info.latest}`;
      updateDescription = '下载完成后可选择立即重启应用更新。';
      const progressText =
        total > 0
          ? `${pct}%（${(update.downloaded / 1048576).toFixed(1)} / ${(
              total / 1048576
            ).toFixed(1)} MB）`
          : `已下载 ${(update.downloaded / 1048576).toFixed(1)} MB`;
      updateBody = (
        <div className="update-progress">
          <div className="update-bar">
            <span style={{ width: `${pct}%` }} />
          </div>
          <div className="update-progress-text">{progressText}</div>
        </div>
      );
    } else if (update.phase === 'ready') {
      updateTitle = '更新已下载';
      updateDescription = `新版本 v${update.info.latest} 已下载完成，重启应用后生效。`;
      updateBody = (
        <div className="update-progress-text">
          当前版本 v{update.info.current} → v{update.info.latest}
        </div>
      );
      updateActions = (
        <>
          <button type="button" className="btn sm ghost" onClick={() => setUpdate(null)}>
            稍后
          </button>
          <button
            type="button"
            className="btn sm primary"
            onClick={() => void restartForUpdate(update.path)}
          >
            立即重启
          </button>
        </>
      );
    } else {
      updateTitle = '更新失败';
      updateDescription = update.message;
      updateActions = (
        <button type="button" className="btn sm" onClick={() => setUpdate(null)}>
          关闭
        </button>
      );
    }
  }

  return (
    <div className="titlebar" data-tauri-drag-region>
      <div className="tb-left" data-tauri-drag-region>
        <span className="logo">
          <LogoMark />
        </span>
        <span className="title">SerialTools</span>
      </div>
      <button
        type="button"
        className={`tb-btn ${!settings.sideCollapsed ? 'on' : ''}`}
        title={settings.sideCollapsed ? '展开左侧栏' : '收起左侧栏'}
        onClick={() => updateSettings({ sideCollapsed: !settings.sideCollapsed })}
      >
        <PanelLeftIcon />
      </button>
      <div className="spacer" data-tauri-drag-region />
      <button type="button" className="tb-btn" title="快捷键指引" onClick={() => setScOpen(true)}>
        <KeyboardIcon />
      </button>
      <button
        type="button"
        className="tb-btn"
        title={THEME_TITLE[settings.theme]}
        onClick={() => updateSettings({ theme: THEME_NEXT[settings.theme] })}
      >
        {settings.theme === 'light' ? <SunIcon /> : settings.theme === 'dark' ? <MoonIcon /> : <AutoIcon />}
      </button>
      <button
        type="button"
        className={`tb-btn ${update ? 'on' : ''}`}
        title="检查更新"
        onClick={() => void checkUpdate()}
      >
        <CloudDownloadIcon />
      </button>
      <button
        type="button"
        className="tb-btn"
        title="GitHub 仓库"
        onClick={() => void api.openUrl('https://github.com/Himmelt/SerialTools')}
      >
        <GithubIcon />
      </button>
      <button
        type="button"
        className="tb-btn"
        title="关于"
        onClick={() => {
          setConfigTab('about');
          setPage('config');
        }}
      >
        <InfoIcon />
      </button>
      <button
        type="button"
        className={`tb-btn ${!settings.rightCollapsed ? 'on' : ''}`}
        title={settings.rightCollapsed ? '展开右侧栏（Ctrl+\\）' : '收起右侧栏（Ctrl+\\）'}
        onClick={() => updateSettings({ rightCollapsed: !settings.rightCollapsed })}
      >
        <PanelRightIcon />
      </button>
      <span className="tb-sep" />
      <div className="win-controls">
        <button type="button" className="tb-btn winbtn" title="最小化" onClick={() => void api.winMinimize()}>
          <MinimizeIcon />
        </button>
        <button
          type="button"
          className="tb-btn winbtn"
          title={maximized ? '还原' : '最大化'}
          onClick={() => void toggleMaximize()}
        >
          {maximized ? <RestoreIcon /> : <MaximizeIcon />}
        </button>
        <button type="button" className="tb-btn winbtn close" title="关闭" onClick={() => void api.winClose()}>
          <CloseIcon />
        </button>
      </div>
      <ShortcutsDialog open={scOpen} onClose={() => setScOpen(false)} rows={shortcutRows(settings)} />
      <FormDialog
        open={update !== null}
        onClose={() => {
          if (!update) return;
          if (update.phase === 'checking' || update.phase === 'downloading') return;
          setUpdate(null);
        }}
        title={updateTitle}
        description={updateDescription}
        wide
        actions={updateActions}
      >
        {updateBody}
      </FormDialog>
    </div>
  );
}
