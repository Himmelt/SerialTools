import { useEffect, useState, type CSSProperties } from 'react';
import { api } from '../ipc';
import { errText, tzOffsetMinutes } from '../utils';
import { labelWidth, swLabelWidth } from '../layout';
import { useStore } from '../store';
import { FormDialog, Switch } from './ui';

export interface ExportForm {
  format: 'text' | 'hex';
  encoding: string;
  withTs: boolean;
  withKind: boolean;
  includeSys: boolean;
}

export const DEFAULT_EXPORT_FORM: ExportForm = {
  format: 'text',
  encoding: 'utf-8',
  withTs: true,
  withKind: true,
  includeSys: true,
};

/** 表单 → 后端导出选项；时区偏移取本机当前值（东八区为 +480） */
export function formToExportOptions(form: ExportForm): import('../ipc').ExportUiOptions {
  return {
    format: form.format,
    encoding: form.format === 'hex' ? 'utf-8' : form.encoding,
    withTs: form.withTs,
    withKind: form.withKind,
    includeSys: form.includeSys,
    tzOffsetMinutes: tzOffsetMinutes(),
  };
}

/** 默认导出选项：文本 + 指定编码 + 时间戳/方向/系统行全开 */
export function defaultExportOptions(encoding = 'utf-8') {
  return formToExportOptions({ ...DEFAULT_EXPORT_FORM, encoding });
}

const LBL = labelWidth(['格式', '编码']);
const SW_LBL = swLabelWidth(['包含时间戳', '包含方向标签', '包含系统提示（SYS）']);
const ENCODINGS: Array<[string, string]> = [
  ['utf-8', 'UTF8'],
  ['gbk', 'GBK'],
  ['ascii', 'ASCII'],
];

export function ExportDialog({
  open,
  onClose,
  defaultName,
  initialEncoding = 'utf-8',
  onConfirm,
}: {
  open: boolean;
  onClose: () => void;
  /** 点「导出」后弹另存为时用的默认文件名 */
  defaultName: string;
  initialEncoding?: string;
  onConfirm: (form: ExportForm, dest: string) => Promise<void>;
}) {
  const { toast } = useStore();
  const [form, setForm] = useState<ExportForm>({ ...DEFAULT_EXPORT_FORM, encoding: initialEncoding });
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open) {
      setForm({ ...DEFAULT_EXPORT_FORM, encoding: initialEncoding });
      setBusy(false);
    }
  }, [open, initialEncoding]);

  const submit = async () => {
    setBusy(true);
    try {
      const dest = await api.pickSavePath(defaultName);
      if (!dest) return;
      await onConfirm(form, dest);
      onClose();
    } catch (e) {
      toast(`导出失败：${errText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <FormDialog
      open={open}
      onClose={onClose}
      title="导出选项"
      description="把原始日志库按所选格式文本化导出。"
      actions={
        <>
          <button type="button" className="btn sm" onClick={onClose}>
            取消
          </button>
          <button type="button" className="btn sm primary" disabled={busy} onClick={() => void submit()}>
            导出
          </button>
        </>
      }
    >
      <div className="row" style={{ '--lbl-w': LBL } as CSSProperties}>
        <span>格式</span>
        <div className="chips">
          <button
            type="button"
            className={`chip ${form.format === 'text' ? 'on' : ''}`}
            onClick={() => setForm((f) => ({ ...f, format: 'text' }))}
          >
            文本
          </button>
          <button
            type="button"
            className={`chip ${form.format === 'hex' ? 'on' : ''}`}
            onClick={() => setForm((f) => ({ ...f, format: 'hex' }))}
          >
            HEX
          </button>
        </div>
      </div>
      {form.format === 'text' && (
        <div className="row" style={{ '--lbl-w': LBL } as CSSProperties}>
          <span>编码</span>
          <div className="chips">
            {ENCODINGS.map(([v, label]) => (
              <button
                key={v}
                type="button"
                className={`chip ${form.encoding === v ? 'on' : ''}`}
                onClick={() => setForm((f) => ({ ...f, encoding: v }))}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
      )}
      <div className="sw-grid" style={{ '--sw-lbl': SW_LBL } as CSSProperties}>
        <Switch
          checked={form.withTs}
          onChange={(v) => setForm((f) => ({ ...f, withTs: v }))}
          label="包含时间戳"
        />
        <Switch
          checked={form.withKind}
          onChange={(v) => setForm((f) => ({ ...f, withKind: v }))}
          label="包含方向标签"
        />
        <Switch
          checked={form.includeSys}
          onChange={(v) => setForm((f) => ({ ...f, includeSys: v }))}
          label="包含系统提示（SYS）"
        />
      </div>
    </FormDialog>
  );
}
