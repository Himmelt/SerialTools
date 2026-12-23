import { useEffect, useState } from 'react';
import { api, type HistoryFile } from '../ipc';
import { useStore } from '../store';
import { errText } from '../utils';
import { ExportDialog, defaultExportOptions, formToExportOptions, type ExportForm } from './ExportDialog';

const fmtSize = (n: number) =>
  n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;

const fmtTime = (ms: number) => (ms ? new Date(ms).toLocaleString() : '');

export function HistoryPage() {
  const { toast } = useStore();
  const [files, setFiles] = useState<HistoryFile[]>([]);
  const [busy, setBusy] = useState(false);
  const [exportFile, setExportFile] = useState<HistoryFile | null>(null);

  const load = async () => {
    setBusy(true);
    try {
      setFiles(await api.historyList());
    } catch {
      setFiles([]);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    void load();
  }, []);

  const openFile = async (f: HistoryFile) => {
    try {
      await api.historyOpen(f.path, defaultExportOptions('utf-8'));
    } catch (e) {
      toast(errText(e));
    }
  };

  const exportFileTo = async (form: ExportForm, dest: string) => {
    if (!exportFile) return;
    try {
      const out = await api.exportRawFile(exportFile.path, dest, formToExportOptions(form));
      toast(`已导出 ${(out.bytes / 1024).toFixed(1)} KB（${out.records} 条）`);
    } catch (e) {
      toast(`导出失败：${errText(e)}`);
    }
  };

  const remove = async (f: HistoryFile) => {
    if (!window.confirm(`确定删除「${f.name}」？`)) return;
    try {
      await api.historyDelete(f.path);
      await load();
    } catch (e) {
      toast(`删除失败：${errText(e)}`);
    }
  };

  const clearAll = async () => {
    if (!window.confirm('确定清空全部历史日志和录制文件？此操作不可恢复。')) return;
    try {
      const n = await api.historyClear();
      toast(`已清理 ${n} 个文件`);
      await load();
    } catch (e) {
      toast(`清空失败：${errText(e)}`);
    }
  };

  const logCount = files.filter((f) => f.kind === 'log').length;
  const recordCount = files.length - logCount;

  return (
    <section className="card cfg-card history-card">
      <div className="card-h">
        <h4>历史日志</h4>
        <span className="card-sub">自动记录与录制文件</span>
      </div>

      <div className="history-body">
        <div className="history-toolbar">
          <span className="history-summary">
            共 {files.length} 个文件 · {logCount} 个日志 · {recordCount} 个录制
          </span>
          <div className="cfg-actions">
            <button type="button" className="btn sm ghost" onClick={() => void load()} disabled={busy}>
              刷新
            </button>
            <button type="button" className="btn sm danger" onClick={() => void clearAll()}>
              一键清空
            </button>
          </div>
        </div>

        <div className="history-list">
          {files.map((f) => (
            <div className="history-row" key={f.path}>
              <span className={`history-kind ${f.kind}`}>{f.kind === 'log' ? '日志' : '录制'}</span>
              <div className="history-main">
                <b title={f.path}>{f.name}</b>
                <span className="hint">
                  {fmtSize(f.size)} · {fmtTime(f.modified)}
                </span>
              </div>
              <button type="button" className="btn sm ghost" onClick={() => void openFile(f)}>
                打开
              </button>
              <button type="button" className="btn sm ghost" onClick={() => setExportFile(f)}>
                导出
              </button>
              <button type="button" className="btn sm ghost" onClick={() => void remove(f)}>
                删除
              </button>
            </div>
          ))}
          {!files.length && <div className="hint history-empty">{busy ? '正在读取…' : '暂无历史文件。'}</div>}
        </div>
      </div>

      <ExportDialog
        open={!!exportFile}
        onClose={() => setExportFile(null)}
        defaultName={exportFile ? `${exportFile.name.replace(/\.db$/i, '')}.log` : 'history.log'}
        initialEncoding="utf-8"
        onConfirm={exportFileTo}
      />
    </section>
  );
}
