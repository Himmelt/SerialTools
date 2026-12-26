import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import { getVersion } from '@tauri-apps/api/app';
import {
  api,
  onUpdateState,
  type ActiveWork,
  type UpdateInfo,
  type UpdatePhase,
  type UpdateSnapshot,
} from '../ipc';
import { useStore } from '../store';
import type { UpdateSource } from '../types';

/* ---------------- 图标（与更新中心原型同源） ---------------- */

type IconProps = { size?: number; className?: string };

function Stroke({ children, size = 16, className, sw = 1.8 }: IconProps & { children: ReactNode; sw?: number }) {
  return (
    <svg
      className={className}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={sw}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

const IconCloud = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M7 17.5h10a4 4 0 0 0 .7-7.94A5.6 5.6 0 0 0 6.9 8a4.75 4.75 0 0 0 .1 9.5Z" />
    <path d="M12 10v5M9.8 12.7 12 15l2.2-2.3" />
  </Stroke>
);
const IconDownload = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M12 3v11m0 0 4-4m-4 4-4-4M4 20h16" />
  </Stroke>
);
const IconRefresh = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M20 11a8 8 0 1 0-2.3 5.7M20 5v6h-6" />
  </Stroke>
);
const IconArrow = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M5 12h14M13 6l6 6-6 6" />
  </Stroke>
);
const IconExternal = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M14 4h6v6M20 4l-9 9M9 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-4" />
  </Stroke>
);
const IconShield = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M12 3 4 6v6c0 5 3.4 7.6 8 9 4.6-1.4 8-4 8-9V6l-8-3Z" />
    <path d="m9 12 2 2 4-4" />
  </Stroke>
);
const IconCheck = (p: IconProps) => (
  <Stroke {...p} sw={2.2}>
    <path d="m5 12.5 4.5 4.5L19 7" />
  </Stroke>
);
const IconAlert = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M12 9v4M12 17h.01" />
    <path d="M10.3 3.9 2.8 17a2 2 0 0 0 1.7 3h15a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" />
  </Stroke>
);
const IconCopy = (p: IconProps) => (
  <Stroke {...p} sw={1.7}>
    <rect x="9" y="9" width="10" height="11" rx="2" />
    <path d="M5 15V6a2 2 0 0 1 2-2h8" />
  </Stroke>
);
const IconClose = (p: IconProps) => (
  <Stroke {...p}>
    <path d="M6 6l12 12M18 6 6 18" />
  </Stroke>
);
const IconInfo = (p: IconProps) => (
  <Stroke {...p}>
    <circle cx="12" cy="12" r="9" />
    <path d="M12 11v5M12 8h.01" />
  </Stroke>
);

/* ---------------- 常量 / 小工具 ---------------- */

const SOURCE_ORDER: UpdateSource[] = ['github', 'atomgit'];
const SOURCE_INFO: Record<UpdateSource, { label: string; route: string; repo: string; releases: string }> = {
  github: {
    label: 'GitHub',
    route: 'GitHub · 官方线路',
    repo: 'https://github.com/Himmelt/SerialTools',
    releases: 'https://github.com/Himmelt/SerialTools/releases',
  },
  atomgit: {
    label: 'AtomGit',
    route: 'AtomGit · 国内线路',
    repo: 'https://atomgit.com/Himmelt/SerialTools',
    releases: 'https://atomgit.com/Himmelt/SerialTools/releases',
  },
};
const errText = (e: unknown) => String(e).replace(/^Error:\s*/, '');

async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    /* 回退到 execCommand */
  }
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

const fmtMB = (bytes: number) => (bytes / 1048576).toFixed(1);

/** `**粗体**` 行内格式 → React 节点 */
function inlineBold(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  const re = /\*\*(.+?)\*\*/g;
  let last = 0;
  let m: RegExpExecArray | null;
  let i = 0;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index));
    out.push(<b key={i++}>{m[1]}</b>);
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

/** 基础 Markdown 渲染：## 标题、### 小标题、- 列表、**粗体**、段落 */
function renderNotes(md: string): ReactNode[] {
  const out: ReactNode[] = [];
  let list: ReactNode[] = [];
  let key = 0;
  const flushList = () => {
    if (list.length) {
      out.push(<ul key={`ul-${key++}`}>{list}</ul>);
      list = [];
    }
  };
  for (const raw of md.split('\n')) {
    const line = raw.trim();
    if (!line) {
      flushList();
      continue;
    }
    if (line.startsWith('## ')) {
      flushList();
      out.push(<h4 key={`h-${key++}`}>{inlineBold(line.slice(3))}</h4>);
    } else if (line.startsWith('### ')) {
      flushList();
      out.push(<h5 key={`h-${key++}`}>{inlineBold(line.slice(4))}</h5>);
    } else if (line.startsWith('- ')) {
      list.push(<li key={`li-${key++}`}>{inlineBold(line.slice(2))}</li>);
    } else {
      flushList();
      out.push(<p key={`p-${key++}`}>{inlineBold(line)}</p>);
    }
  }
  flushList();
  return out;
}

function formatDate(iso?: string): string {
  if (!iso) return '';
  const m = /^(\d{4}-\d{2}-\d{2})/.exec(iso);
  if (m) return m[1];
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

function formatRelative(ts: number): string {
  if (!ts) return '从未检查';
  const diff = Math.max(0, Date.now() - ts);
  const min = Math.floor(diff / 60000);
  if (min < 1) return '刚刚';
  if (min < 60) return `${min} 分钟前`;
  const h = Math.floor(min / 60);
  if (h < 24) return `${h} 小时前`;
  return `${Math.floor(h / 24)} 天前`;
}

function shortSha(sha?: string): string {
  if (!sha) return '';
  return sha.length > 14 ? `${sha.slice(0, 8)}…${sha.slice(-4)}` : sha;
}

function connectionKindLabel(kind: string): string {
  if (kind === 'serial') return '串口连接';
  if (kind === 'tcp-client') return 'TCP 客户端';
  if (kind === 'tcp-server') return 'TCP 服务端';
  if (kind === 'udp') return 'UDP 会话';
  return '连接';
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/* ---------------- 阶段状态（由 Core / UpdateKit 状态机驱动） ---------------- */

/** 渲染阶段 = 后端状态机阶段 + 仅 Tauri 兜底的完成态（apply 未退出时展示） */
type ViewPhase = UpdatePhase | { kind: 'done'; version: string };

const isLocked = (p: ViewPhase) =>
  p.kind === 'downloading' || p.kind === 'verifying' || p.kind === 'ready';
const isBackgroundDownload = (p: ViewPhase) =>
  p.kind === 'downloading' || p.kind === 'verifying';

/** 更新中心：标题栏按钮状态 + 更新弹窗 / 重启确认 / 安装进度三个浮层。 */
export function useUpdateCenter() {
  const { ready, settings, updateSettings, toast, buildConfig } = useStore();
  const [snap, setSnap] = useState<UpdateSnapshot | null>(null);
  const [copied, setCopied] = useState(false);
  const [appVersion, setAppVersion] = useState('');
  const [confirmWork, setConfirmWork] = useState<ActiveWork | null>(null);
  const [busy, setBusy] = useState(false);
  const [installStep, setInstallStep] = useState(0);
  const [installTo, setInstallTo] = useState('');
  const [finishedVersion, setFinishedVersion] = useState<string | null>(null);

  const snapRef = useRef<UpdateSnapshot | null>(null);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const openRef = useRef(false);
  const installRef = useRef(false);
  const cancelRequestedRef = useRef(false);
  const prevPhaseRef = useRef<UpdatePhase | null>(null);

  const applySnapshot = useCallback(
    (s: UpdateSnapshot) => {
      snapRef.current = s;
      setSnap(s);
      /* 偏好以状态机为准，同步回 store（同时触发配置落盘，避免被旧设置覆盖） */
      const p = s.prefs;
      const cur = settingsRef.current;
      if (
        cur.updateSource !== p.source ||
        cur.autoCheckUpdate !== p.autoCheck ||
        cur.ignoredUpdateVersion !== p.ignoredVersion ||
        cur.lastUpdateCheckAt !== p.lastCheckedAt
      ) {
        updateSettings({
          updateSource: p.source,
          autoCheckUpdate: p.autoCheck,
          ignoredUpdateVersion: p.ignoredVersion,
          lastUpdateCheckAt: p.lastCheckedAt,
        });
      }
    },
    [updateSettings],
  );

  const phase: ViewPhase = finishedVersion
    ? { kind: 'done', version: finishedVersion }
    : snap?.phase ?? { kind: 'idle' };
  const dialogOpen = finishedVersion !== null || (snap?.dialogOpen ?? false);
  openRef.current = dialogOpen;

  useEffect(() => {
    let alive = true;
    void getVersion()
      .then((v) => {
        if (alive) setAppVersion(v);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  /* 订阅后端快照事件；配置就绪后初始化状态机（恢复缓存 / 自动检查） */
  useEffect(() => {
    let alive = true;
    const unlisten = onUpdateState((s) => {
      if (alive) applySnapshot(s);
    });
    if (ready) {
      void api
        .updateInit()
        .then((s) => {
          if (alive) applySnapshot(s);
        })
        .catch((e) => {
          if (alive) toast(`初始化更新状态失败：${errText(e)}`);
        });
    }
    return () => {
      alive = false;
      void unlisten.then((fn) => fn());
    };
  }, [ready, applySnapshot, toast]);

  /* 后台状态变化提示：发现新版本 / 已就绪 / 取消下载清理完成 */
  useEffect(() => {
    const prev = prevPhaseRef.current;
    const cur = snap?.phase ?? null;
    if (prev && cur) {
      const wasBg = prev.kind === 'downloading' || prev.kind === 'verifying';
      if (snap && !snap.dialogOpen) {
        if (cur.kind === 'available' && prev.kind !== 'available' && prev.kind !== 'ignored') {
          toast(`发现新版本 v${cur.info.latest}`);
        }
        if (cur.kind === 'ready' && prev.kind !== 'ready') {
          toast(`新版本 v${cur.info.latest} 已就绪，重启即可更新`);
        }
      }
      if (wasBg && cur.kind === 'available' && cancelRequestedRef.current) {
        cancelRequestedRef.current = false;
        toast('已取消下载，临时文件已清理');
      }
    }
    prevPhaseRef.current = cur;
  }, [snap, toast]);

  const closeDialog = useCallback(() => {
    if (finishedVersion) {
      setFinishedVersion(null);
      return;
    }
    const p = snapRef.current?.phase;
    const wasBg = p?.kind === 'downloading' || p?.kind === 'verifying';
    void api
      .updateClose()
      .then((s) => {
        applySnapshot(s);
        if (wasBg) toast('下载将在后台继续，完成时会提示');
      })
      .catch((e) => toast(`关闭更新中心失败：${errText(e)}`));
  }, [applySnapshot, finishedVersion, toast]);

  const openCenter = useCallback(() => {
    setCopied(false);
    void api
      .updateOpen()
      .then(applySnapshot)
      .catch((e) => toast(`打开更新中心失败：${errText(e)}`));
  }, [applySnapshot, toast]);

  const manualCheck = useCallback(() => {
    void api
      .updateCheck()
      .then(applySnapshot)
      .catch((e) => toast(`检查更新失败：${errText(e)}`));
  }, [applySnapshot, toast]);

  const changeSource = useCallback(
    (target: UpdateSource) => {
      const cur = snapRef.current;
      const curSource = cur?.prefs.source ?? settingsRef.current.updateSource;
      if (target === curSource) return;
      if (cur && isLocked(cur.phase)) return;
      setCopied(false);
      void api
        .updateSetSource(target)
        .then((s) => {
          applySnapshot(s);
          if (s.prefs.source === target) {
            toast(`已切换更新源：${SOURCE_INFO[target].label}，正在重新检查…`);
          }
        })
        .catch((e) => toast(`切换更新源失败：${errText(e)}`));
    },
    [applySnapshot, toast],
  );

  const startDownload = useCallback(
    (_info?: UpdateInfo) => {
      const p = snapRef.current?.phase;
      if (p?.kind !== 'available') return;
      if (!p.info.downloadUrl) return;
      void api
        .updateStartDownload()
        .then(applySnapshot)
        .catch((e) => toast(`启动下载失败：${errText(e)}`));
    },
    [applySnapshot, toast],
  );

  const cancelDownload = useCallback(() => {
    cancelRequestedRef.current = true;
    void api
      .updateCancelDownload()
      .then(applySnapshot)
      .catch((e) => toast(`取消下载失败：${errText(e)}`));
  }, [applySnapshot, toast]);

  const ignoreVersion = useCallback(
    (_info?: UpdateInfo) => {
      void api
        .updateIgnore()
        .then((s) => {
          applySnapshot(s);
          if (s.phase.kind === 'ignored') {
            toast(`已跳过 v${s.phase.info.latest}，可在更新中心恢复提醒`);
          }
        })
        .catch((e) => toast(`跳过版本失败：${errText(e)}`));
    },
    [applySnapshot, toast],
  );

  const restoreVersion = useCallback(
    (info?: UpdateInfo) => {
      void api
        .updateRestore()
        .then((s) => {
          applySnapshot(s);
          const latest = info?.latest ?? (s.phase.kind === 'ready' || s.phase.kind === 'available' ? s.phase.info.latest : '');
          if (latest) toast(`已恢复 v${latest} 的更新提醒`);
        })
        .catch((e) => toast(`恢复提醒失败：${errText(e)}`));
    },
    [applySnapshot, toast],
  );

  const toggleAutoCheck = useCallback(() => {
    void api
      .updateToggleAutoCheck()
      .then((s) => {
        applySnapshot(s);
        toast(s.prefs.autoCheck ? '已开启启动时自动检查' : '已关闭启动时自动检查');
      })
      .catch((e) => toast(`切换自动检查失败：${errText(e)}`));
  }, [applySnapshot, toast]);

  const openRelease = useCallback(() => {
    const p = snapRef.current?.phase;
    const info = p && 'info' in p ? p.info : null;
    const source = snapRef.current?.prefs.source ?? settingsRef.current.updateSource;
    const url = info?.releaseUrl || SOURCE_INFO[source].releases;
    void api.openUrl(url).catch((e) => toast(`打开下载页失败：${errText(e)}`));
  }, [toast]);

  const runInstall = useCallback(async () => {
    const p = snapRef.current?.phase;
    if (p?.kind !== 'ready' || installRef.current) return;
    installRef.current = true;
    setConfirmWork(null);
    setBusy(true);
    setInstallStep(0);
    setInstallTo(p.info.latest);
    /* 后端弹窗状态先关闭；本地由安装进度浮层接管 */
    void api.updateClose().then(applySnapshot).catch(() => undefined);
    const wait = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms));
    try {
      await wait(420);
      setInstallStep(1);
      await wait(420);
      setInstallStep(2);
      await wait(420);
      setInstallStep(3);
      await wait(420);
      setInstallStep(4);
      await wait(420);
      await api.applyUpdate(p.path, buildConfig());
      installRef.current = false;
      setBusy(false);
      setFinishedVersion(p.info.latest);
    } catch (e) {
      installRef.current = false;
      setBusy(false);
      const s = await api.updateSnapshot().catch(() => null);
      if (s) applySnapshot(s);
      else toast(errText(e));
    }
  }, [applySnapshot, buildConfig, toast]);

  const requestRestart = useCallback(() => {
    void (async () => {
      try {
        const work = await api.activeWork();
        if (work.connections.length > 0 || work.recordings.length > 0) {
          setConfirmWork(work);
          return;
        }
      } catch (e) {
        toast(`无法确认活动会话：${errText(e)}`);
        return;
      }
      await runInstall();
    })();
  }, [runInstall, toast]);

  /* ---------------- 渲染内容 ---------------- */

  const currentSource = settings.updateSource;
  const sourceInfo = SOURCE_INFO[currentSource];
  const locked = isLocked(phase);
  const p = phase;

  const descMap: Record<ViewPhase['kind'], string> = {
    idle: '检查更新、查看版本说明，或切换更稳定的下载源',
    checking: `正在从 ${sourceInfo.label} 检查最新版本…`,
    available: '发现新版本，查看更新内容后即可下载',
    downloading: '正在下载更新，可关闭窗口在后台继续',
    verifying: '校验下载文件的完整性，确保安装包未被篡改',
    ready: '新版本已下载完成，重启后生效',
    latest: '当前已是最新版本',
    error: p.kind === 'error' && p.from !== 'check' ? '更新未能完成，请查看原因后重试' : '检查更新未能完成，请查看原因后重试',
    ignored: '该版本已跳过，不会再打扰你',
    done: '已成功更新到新版本',
  };
  if (p.kind === 'available' || p.kind === 'ignored' || p.kind === 'ready' || p.kind === 'downloading' || p.kind === 'verifying') {
    descMap.available = `当前版本 v${p.info.current}，发现新版本 v${p.info.latest}`;
    descMap.downloading = `正在下载 v${p.info.latest}，可关闭窗口在后台继续`;
    descMap.verifying = '校验下载文件的完整性，确保安装包未被篡改';
    descMap.ready = `新版本 v${p.info.latest} 已下载完成，重启后生效`;
    descMap.ignored = `已跳过 v${p.info.latest}，该版本不会再打扰你`;
  } else if (p.kind === 'latest') {
    descMap.latest = `当前版本 v${p.info.current}，已是最新版本`;
  } else if (p.kind === 'done') {
    descMap.done = `已成功更新到 v${p.version}`;
  }
  const description = descMap[p.kind];

  const iconTone = p.kind === 'error' ? 'err' : ['ready', 'latest', 'done'].includes(p.kind) ? 'ok' : p.kind === 'ignored' ? 'warn' : 'accent';
  const headIcon = p.kind === 'error' ? <IconAlert size={20} /> : ['ready', 'latest', 'done'].includes(p.kind) ? <IconCheck size={20} /> : p.kind === 'ignored' ? <IconAlert size={20} /> : <IconCloud size={20} />;

  const routeFor = (info?: UpdateInfo | null) => SOURCE_INFO[info?.source ?? currentSource].route;

  const openReleaseButton = (
    <button type="button" className="btn sm ghost" onClick={openRelease}>
      <IconExternal size={14} />
      打开下载页
    </button>
  );
  const checkButton = (primary = false) => (
    <button type="button" className={`btn sm${primary ? ' primary' : ''}`} onClick={manualCheck}>
      <IconRefresh size={14} />
      检查更新
    </button>
  );

  let body: ReactNode = null;
  let actions: ReactNode = null;
  let note = '';

  if (p.kind === 'idle') {
    body = (
      <>
        <div className="uc-overview">
          <div className="uc-overview-card">
            <div className="k">当前版本</div>
            <div className="v mono">v{appVersion || '…'}</div>
            <div className="sub">稳定版 · Windows x64</div>
          </div>
          <div className="uc-overview-card">
            <div className="k">上次检查</div>
            <div className="v">{formatRelative(settings.lastUpdateCheckAt)}</div>
            <div className="sub">{settings.autoCheckUpdate ? '启动时将自动检查' : '已关闭自动检查'}</div>
          </div>
        </div>
        <div className="uc-auto-row">
          <div>
            启动时自动检查更新
            <small>发现新版本时在标题栏显示红点，不打扰当前工作</small>
          </div>
          <label className="uc-switch">
            <input
              type="checkbox"
              checked={settings.autoCheckUpdate}
              onChange={() => toggleAutoCheck()}
            />
            <span />
          </label>
        </div>
        <div className="uc-hint">
          <IconInfo size={13} />
          下载前不会占用网络，真正的下载由你手动确认。
        </div>
      </>
    );
    actions = (
      <>
        {openReleaseButton}
        {checkButton(true)}
      </>
    );
  } else if (p.kind === 'checking') {
    body = (
      <div className="uc-checking-box">
        <div className="uc-checking-line">
          <span className="uc-spinner" />
          <span>正在连接 {SOURCE_INFO[p.source].label}，获取最新 Release 信息…</span>
        </div>
        <div className="uc-skeleton" style={{ width: '72%' }} />
        <div className="uc-skeleton" style={{ width: '88%' }} />
        <div className="uc-skeleton" style={{ width: '54%' }} />
        <div className="uc-hint">
          <IconInfo size={13} />
          通常几秒内完成，检查期间可以关闭窗口。
        </div>
      </div>
    );
    actions = (
      <>
        {openReleaseButton}
        <button type="button" className="btn sm primary" disabled>
          检查中…
        </button>
      </>
    );
  } else if (p.kind === 'available') {
    const info = p.info;
    const published = formatDate(info.publishedAt);
    const hasAsset = !!info.downloadUrl;
    body = (
      <>
        <div className="uc-ver-row">
          <div className="uc-ver-box">
            <div className="k">当前版本</div>
            <div className="v">v{info.current}</div>
          </div>
          <div className="uc-ver-arrow">
            <IconArrow size={18} />
          </div>
          <div className="uc-ver-box new">
            <div className="k">最新版本</div>
            <div className="v">v{info.latest}</div>
          </div>
        </div>
        {info.notes.trim() ? (
          <div className="uc-notes">{renderNotes(info.notes.trim())}</div>
        ) : (
          <div className="uc-notes">
            <p>暂无更新说明</p>
          </div>
        )}
        {!hasAsset ? (
          <div className="uc-notice-card warn">
            <span className="ico">
              <IconAlert size={17} />
            </span>
            <div>
              <h4>v{info.latest} 暂无可下载安装包</h4>
              <p>该 Release 未提供当前外壳（Windows x64）对应的安装包，可前往 Release 页面查看其他版本或手动下载。</p>
            </div>
          </div>
        ) : null}
        <div className="uc-meta-row">
          {hasAsset ? (
            <span className="uc-badge accent">
              <IconDownload size={11} />
              {fmtMB(info.size)} MB
            </span>
          ) : null}
          {published ? (
            <span>
              <IconShield size={13} />
              {published} 发布
            </span>
          ) : null}
          <span>
            <IconShield size={13} />
            SHA-256 校验
          </span>
          <span className="uc-badge ok">
            <IconCheck size={11} />
            {routeFor(info)}
          </span>
        </div>
      </>
    );
    note = hasAsset ? '同目录暂存 + 原子替换，失败不破坏当前版本' : '';
    actions = (
      <>
        <button type="button" className="btn sm ghost" onClick={() => ignoreVersion(info)}>
          跳过此版本
        </button>
        {openReleaseButton}
        <button
          type="button"
          className="btn sm primary"
          disabled={!hasAsset}
          title={hasAsset ? '' : '该版本暂无可下载安装包'}
          onClick={() => void startDownload(info)}
        >
          <IconDownload size={14} />
          下载更新
        </button>
      </>
    );
  } else if (p.kind === 'downloading') {
    const total = p.total > 0 ? p.total : p.info.size;
    const pct = total > 0 ? Math.min(100, Math.floor((p.downloaded / total) * 100)) : 0;
    const startedAt = snap?.downloadStartedAt ?? Date.now();
    const speed = p.downloaded / Math.max(0.2, (Date.now() - startedAt) / 1000);
    const eta = speed > 0 && total > 0 ? Math.max(0, (total - p.downloaded) / speed) : 0;
    body = (
      <>
        <div className="uc-progress-card">
          <div className="uc-progress-top">
            <div>
              <div className="label">正在下载 v{p.info.latest}</div>
              <div className="uc-progress-sub">
                {fmtMB(p.downloaded)} MB / {fmtMB(total)} MB
              </div>
            </div>
            <div className="pct">{pct}%</div>
          </div>
          <div className="uc-bar">
            <i style={{ width: `${pct}%` }} />
          </div>
          <div className="uc-progress-stats">
            <span>
              速度 <b>{(speed / 1048576).toFixed(2)} MB/s</b>
            </span>
            <span>
              剩余 <b>{Math.ceil(eta)} 秒</b>
            </span>
            <span className="uc-route-pill">
              <i />
              {routeFor(p.info)}
            </span>
          </div>
        </div>
        <div className="uc-hint">
          <IconRefresh size={13} />
          关闭窗口后下载会在后台继续，图标上会显示进度环。
        </div>
        <div className="uc-hint">
          <IconShield size={13} />
          下载完成后会自动校验 SHA-256，再允许重启安装。
        </div>
      </>
    );
    actions = (
      <>
        <button type="button" className="btn sm danger" onClick={cancelDownload}>
          取消下载
        </button>
        <button type="button" className="btn sm primary" onClick={closeDialog}>
          后台继续
        </button>
      </>
    );
  } else if (p.kind === 'verifying') {
    const total = p.info.size;
    body = (
      <>
        <div className="uc-progress-card">
          <div className="uc-progress-top">
            <div>
              <div className="label">下载完成，正在校验完整性</div>
              <div className="uc-progress-sub">
                v{p.info.latest} · {fmtMB(total)} MB
              </div>
            </div>
            <div className="pct sha">SHA-256</div>
          </div>
          <div className="uc-bar">
            <i style={{ width: '64%' }} />
          </div>
          <div className="uc-progress-stats">
            <span>正在比对发布页提供的校验值…</span>
            <span className="uc-route-pill">
              <i />
              校验中
            </span>
          </div>
        </div>
        <div className="uc-checking-line">
          <span className="uc-spinner" />
          <span>通常只需要 1 秒，校验通过后即可重启安装。</span>
        </div>
      </>
    );
    actions = (
      <>
        <button type="button" className="btn sm ghost" onClick={cancelDownload}>
          取消
        </button>
        <button type="button" className="btn sm primary" disabled>
          校验中…
        </button>
      </>
    );
  } else if (p.kind === 'ready') {
    body = (
      <>
        <div className="uc-ready-card">
          <div className="ico">
            <IconCheck size={20} />
          </div>
          <div>
            <h4>v{p.info.latest} 已下载并通过校验</h4>
            <p>
              当前版本 v{p.info.current} → v{p.info.latest} · 重启后自动生效
            </p>
          </div>
        </div>
        <div className="uc-checksum">
          <IconCheck size={14} />
          <span>SHA-256 {shortSha(p.sha256)} 与发布页一致</span>
        </div>
        <div className="uc-hint">
          <IconRefresh size={13} />
          重启前会保存配置并刷写日志；替换采用同目录暂存 + 原子替换。
        </div>
      </>
    );
    note = '安装包已缓存在应用数据目录';
    actions = (
      <>
        {openReleaseButton}
        <button type="button" className="btn sm ghost" onClick={closeDialog}>
          稍后再说
        </button>
        <button type="button" className="btn sm primary" onClick={requestRestart}>
          <IconRefresh size={14} />
          立即重启更新
        </button>
      </>
    );
  } else if (p.kind === 'latest') {
    body = (
      <div className="uc-state-center">
        <div className="uc-state-icon ok">
          <IconCheck size={24} />
        </div>
        <h4>当前已是最新版本</h4>
        <p>你正在使用 v{p.info.current}。启动时会自动检查新版本，也可以随时手动检查。</p>
        <span className="uc-badge ok">
          <IconCheck size={11} />
          {routeFor(p.info)}
        </span>
      </div>
    );
    actions = (
      <>
        {openReleaseButton}
        {checkButton(true)}
      </>
    );
  } else if (p.kind === 'error') {
    const switchTarget: UpdateSource = currentSource === 'github' ? 'atomgit' : 'github';
    body = (
      <>
        <div className="uc-err-card">
          <div className="ico">
            <IconAlert size={17} />
          </div>
          <div>
            <h4>{p.from === 'check' ? '检查更新失败' : p.from === 'download' ? '下载更新失败' : '安装更新失败'}</h4>
            <p>{p.message || '获取最新版本失败：连接超时'}</p>
            <div className="uc-tips">
              <span className="tip">检查网络连接</span>
              <span className="tip">尝试切换更新源</span>
              <span className="tip">稍后重试</span>
            </div>
          </div>
        </div>
        <div className="uc-hint">
          <IconInfo size={13} />
          当前选中的是 {sourceInfo.label}；也可以手动改用 {SOURCE_INFO[switchTarget].label} 后重试。
        </div>
      </>
    );
    actions = (
      <>
        {openReleaseButton}
        <button type="button" className="btn sm" onClick={() => changeSource(switchTarget)}>
          改用 {SOURCE_INFO[switchTarget].label}
        </button>
        <button type="button" className="btn sm primary" onClick={manualCheck}>
          <IconRefresh size={14} />
          重试
        </button>
      </>
    );
  } else if (p.kind === 'ignored') {
    body = (
      <div className="uc-state-center">
        <div className="uc-state-icon warn">
          <IconAlert size={24} />
        </div>
        <h4>已跳过 v{p.info.latest}</h4>
        <p>在该版本之后的新版本发布前，启动检查不会再提示这次更新。随时可以在这里恢复提醒。</p>
        <div style={{ marginTop: 4 }}>
          <button type="button" className="btn sm" onClick={() => restoreVersion(p.info)}>
            恢复提醒
          </button>
        </div>
      </div>
    );
    actions = (
      <>
        {openReleaseButton}
        <button type="button" className="btn sm primary" onClick={() => restoreVersion(p.info)}>
          <IconRefresh size={14} />
          查看此版本
        </button>
      </>
    );
  } else {
    body = (
      <div className="uc-state-center">
        <div className="uc-state-icon ok">
          <IconCheck size={24} />
        </div>
        <h4>已成功更新到 v{p.version}</h4>
        <p>配置、预设与日志已完成迁移，当前会话正在使用新版本运行。</p>
        <span className="uc-badge ok">
          <IconCheck size={11} />
          SHA-256 校验通过 · 配置与日志已安全保存
        </span>
      </div>
    );
    actions = (
      <>
        {checkButton(false)}
        <button type="button" className="btn sm primary" onClick={closeDialog}>
          完成
        </button>
      </>
    );
  }

  /* 标题栏按钮状态 */
  const hasNew = ['available', 'downloading', 'verifying', 'ready'].includes(p.kind);
  const bgDownload = isBackgroundDownload(p) && !dialogOpen;
  const ringPct =
    p.kind === 'verifying'
      ? 100
      : p.kind === 'downloading'
        ? Math.min(100, Math.round((p.downloaded / Math.max(1, p.total || p.info.size)) * 100))
        : 0;
  const dot = hasNew && !['downloading', 'verifying'].includes(p.kind);
  const hint =
    p.kind === 'available'
      ? `发现新版本 v${p.info.latest}`
      : p.kind === 'ready'
        ? `新版本 v${p.info.latest} 已就绪`
        : bgDownload
          ? p.kind === 'verifying'
            ? '正在后台校验更新包'
            : `正在后台下载更新 ${ringPct}%`
          : '更新中心';

  const sourceTabs = SOURCE_ORDER.map((s) => (
    <button
      key={s}
      type="button"
      className={`uc-source-tab${s === currentSource ? ' on' : ''}`}
      disabled={locked}
      onClick={() => changeSource(s)}
    >
      {SOURCE_INFO[s].label}
    </button>
  ));

  const copyRepo = async () => {
    const ok = await copyText(sourceInfo.repo);
    setCopied(ok);
    toast(ok ? '已复制更新源地址' : '复制失败，请手动复制');
  };

  const installSteps = [
    '预检更新文件与目标目录权限',
    '保存配置、刷写原始日志与录制文件',
    '把新版本暂存到程序同目录',
    '原子替换程序文件',
    `启动新版本 v${installTo || ''}`,
  ];

  const overlays = (
    <>
      <DialogPrimitive.Root
        open={dialogOpen}
        onOpenChange={(o) => {
          if (!o) closeDialog();
        }}
      >
        <DialogPrimitive.Portal>
          <DialogPrimitive.Overlay className="dlg-overlay uc-overlay" />
          <DialogPrimitive.Content className="uc-dialog" aria-describedby={undefined}>
            <div className="uc-dlg-head">
              <div className={`uc-dlg-icon ${iconTone}`}>{headIcon}</div>
              <div className="uc-dlg-titles">
                <DialogPrimitive.Title asChild>
                  <h3>更新中心</h3>
                </DialogPrimitive.Title>
                <DialogPrimitive.Description asChild>
                  <p>{description}</p>
                </DialogPrimitive.Description>
              </div>
              <DialogPrimitive.Close asChild>
                <button type="button" className="uc-dlg-close" title="关闭（下载会在后台继续）" aria-label="关闭">
                  <IconClose size={15} />
                </button>
              </DialogPrimitive.Close>
            </div>

            <div className="uc-source-row">
              <div className="uc-source-label">更新源</div>
              <div className="uc-source-box">
                <div className="uc-source-tabs">{sourceTabs}</div>
                <div className="uc-source-url-wrap">
                  <input
                    className="uc-source-url"
                    readOnly
                    value={sourceInfo.repo}
                    title={sourceInfo.repo}
                    onFocus={(e) => e.currentTarget.select()}
                  />
                  <button
                    type="button"
                    className="uc-copy-btn"
                    title={copied ? '已复制' : '复制仓库地址'}
                    onClick={() => void copyRepo()}
                  >
                    {copied ? <IconCheck size={15} /> : <IconCopy size={15} />}
                  </button>
                </div>
              </div>
            </div>

            <div className="uc-body">{body}</div>
            <div className="uc-actions">
              <div className="uc-left-note">{note}</div>
              {actions}
            </div>
          </DialogPrimitive.Content>
        </DialogPrimitive.Portal>
      </DialogPrimitive.Root>

      {confirmWork && phase.kind === 'ready' ? (
        <div
          className="uc-layer"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setConfirmWork(null);
          }}
        >
          <div className="uc-dialog uc-confirm-dialog" role="dialog" aria-modal="true" aria-label="重启前确认">
            <div className="uc-dlg-head">
              <div className="uc-dlg-icon warn">
                <IconAlert size={20} />
              </div>
              <div className="uc-dlg-titles">
                <h3>重启前确认</h3>
                <p>检测到仍在进行的会话，确认后将先安全保存数据</p>
              </div>
              <button
                type="button"
                className="uc-dlg-close"
                aria-label="关闭"
                onClick={() => setConfirmWork(null)}
              >
                <IconClose size={15} />
              </button>
            </div>
            <div className="uc-confirm-body">
              <div className="uc-warn-box">
                <span className="ico">
                  <IconInfo size={18} />
                </span>
                <div>
                  <h4>重启会断开当前连接并结束录制</h4>
                  <p>SerialTools 会先保存配置、刷写原始日志与录制文件，再替换程序并重启。已接收的数据不会丢失。</p>
                </div>
              </div>
              <div className="uc-conn-list">
                {confirmWork.connections.map((c) => (
                  <div className="uc-conn-item" key={c.id}>
                    <span className="led" />
                    {connectionKindLabel(c.kind)} <b>{c.label}</b>
                    {c.waiting ? <span className="rec">· 监听中</span> : null}
                  </div>
                ))}
                {confirmWork.recordings.map((r) => (
                  <div className="uc-conn-item" key={`rec-${r.session}`}>
                    <span className="led" style={{ background: 'var(--warn)' }} />
                    录制任务 <b>{basename(r.path)}</b>
                    <span className="rec">· {r.paused ? '已暂停' : '录制中'}</span>
                  </div>
                ))}
              </div>
            </div>
            <div className="uc-actions">
              <button type="button" className="btn sm ghost" onClick={() => setConfirmWork(null)}>
                返回
              </button>
              <button type="button" className="btn sm primary" onClick={() => void runInstall()}>
                保存并重启更新
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {busy ? (
        <div className="uc-layer uc-busy-layer">
          <div className="uc-busy-card">
            <div className="uc-busy-head">
              <div className="uc-dlg-icon accent">
                <span className="uc-spinner" />
              </div>
              <div>
                <h4>正在安装 v{installTo}…</h4>
                <p>请勿关闭应用，通常只需要几秒钟</p>
              </div>
            </div>
            <div className="uc-steps">
              {installSteps.map((label, i) => {
                const cls = i < installStep ? 'done' : i === installStep ? 'active' : '';
                const dotEl =
                  i < installStep ? (
                    <span className="dot">
                      <IconCheck size={12} />
                    </span>
                  ) : i === installStep ? (
                    <span className="dot">
                      <span className="uc-spinner sm" />
                    </span>
                  ) : (
                    <span className="dot" />
                  );
                return (
                  <div className={`uc-step ${cls}`} key={label}>
                    {dotEl}
                    <span>{label}</span>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      ) : null}
    </>
  );

  return {
    button: {
      dot,
      ringOn: bgDownload,
      ringPct,
      hint,
      active: dialogOpen,
      onClick: openCenter,
    },
    overlays,
  };
}
