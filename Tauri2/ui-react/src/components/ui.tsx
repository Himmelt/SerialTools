import { useEffect, useState } from 'react';
import * as SelectPrimitive from '@radix-ui/react-select';
import * as SwitchPrimitive from '@radix-ui/react-switch';
import * as DialogPrimitive from '@radix-ui/react-dialog';

export interface Option {
  value: string;
  label: string;
  /** 悬停提示，例如 VID/PID、厂商、序列号 */
  title?: string;
}

export function Select({
  value,
  onChange,
  options,
  placeholder,
  disabled,
}: {
  value: string;
  onChange: (v: string) => void;
  options: Option[];
  placeholder?: string;
  disabled?: boolean;
}) {
  return (
    <SelectPrimitive.Root value={value} onValueChange={onChange} disabled={disabled}>
      <SelectPrimitive.Trigger className="select-trigger" type="button">
        {/* Radix 的 Value 会丢掉 className，所以用外层 span 承担 flex 布局 */}
        <span className="v">
          <SelectPrimitive.Value placeholder={placeholder} />
        </span>
        <SelectPrimitive.Icon className="chev" asChild>
          <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
            <path
              d="M2.75 4.5 6 7.75 9.25 4.5"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content className="select-content" position="popper" sideOffset={4}>
          <SelectPrimitive.Viewport>
            {options.map((o) => (
              <SelectPrimitive.Item
                key={o.value}
                value={o.value}
                className="select-item"
                title={o.title}
              >
                <SelectPrimitive.ItemText>{o.label}</SelectPrimitive.ItemText>
                <SelectPrimitive.ItemIndicator className="tick">
                  <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
                    <path
                      d="M2.5 6.25 5 8.75 9.5 3.75"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.6"
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    />
                  </svg>
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}

export function Stepper({
  value,
  min = 0,
  max = 1e9,
  step = 1,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  onChange: (n: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const clamp = (n: number) => Math.min(max, Math.max(min, Math.round(n)));
  return (
    <div className="stepper">
      <button type="button" aria-label="减少" onClick={() => onChange(clamp(value - step))}>
        −
      </button>
      <input
        value={text}
        inputMode="numeric"
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          const n = Number(text);
          onChange(Number.isFinite(n) && text.trim() !== '' ? clamp(n) : value);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') (e.target as HTMLInputElement).blur();
        }}
      />
      <button type="button" aria-label="增加" onClick={() => onChange(clamp(value + step))}>
        +
      </button>
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
}) {
  return (
    <div className="sw">
      <span className="lbl" onClick={() => onChange(!checked)}>
        {label}
      </span>
      <SwitchPrimitive.Root className="switch" checked={checked} onCheckedChange={onChange}>
        <SwitchPrimitive.Thumb className="thumb" />
      </SwitchPrimitive.Root>
    </div>
  );
}

export interface ShortcutRow {
  label: string;
  /** 每个元素是一组按键，如 ['Ctrl', 'P']；多组之间显示「或」 */
  combos: string[][];
}

export function ShortcutsDialog({
  open,
  onClose,
  rows,
}: {
  open: boolean;
  onClose: () => void;
  rows: ShortcutRow[];
}) {
  return (
    <DialogPrimitive.Root
      open={open}
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
    >
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="dlg-overlay" />
        <DialogPrimitive.Content className="dlg-content scdlg">
          <DialogPrimitive.Title asChild>
            <h5 className="sc-title">快捷键指引</h5>
          </DialogPrimitive.Title>
          <DialogPrimitive.Description asChild>
            <p className="sc-sub">常用快捷键帮你减少来回找按钮的时间。</p>
          </DialogPrimitive.Description>
          <div className="sc-rows">
            {rows.map((r) => (
              <div key={r.label} className="sc-row">
                <span className="sc-label">{r.label}</span>
                <span className="sc-keys">
                  {r.combos.map((combo, i) => (
                    <span key={i} className="sc-keyset">
                      {i > 0 && <span className="sc-or">或</span>}
                      {combo.map((key, j) => (
                        <span key={j} className="sc-keyset">
                          {j > 0 && <span className="sc-plus">+</span>}
                          <span className="kbd">{key}</span>
                        </span>
                      ))}
                    </span>
                  ))}
                </span>
              </div>
            ))}
          </div>
          <div className="sc-foot">
            <DialogPrimitive.Close asChild>
              <button type="button" className="btn sm" onClick={onClose}>
                知道了
              </button>
            </DialogPrimitive.Close>
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

export function ConfirmDialog({
  open,
  title,
  description,
  confirmText = '确定',
  cancelText = '取消',
  danger,
  onConfirm,
  onCancel,
}: {
  open: boolean;
  title: string;
  description: string;
  confirmText?: string;
  cancelText?: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <DialogPrimitive.Root
      open={open}
      onOpenChange={(o) => {
        if (!o) onCancel();
      }}
    >
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="dlg-overlay" />
        <DialogPrimitive.Content className="dlg-content">
          <DialogPrimitive.Title asChild>
            <h5>{title}</h5>
          </DialogPrimitive.Title>
          <DialogPrimitive.Description asChild>
            <p>{description}</p>
          </DialogPrimitive.Description>
          <div className="dlg-actions">
            <DialogPrimitive.Close asChild>
              <button type="button" className="btn sm ghost" onClick={onCancel}>
                {cancelText}
              </button>
            </DialogPrimitive.Close>
            <button
              type="button"
              className={`btn sm ${danger ? 'danger' : 'primary'}`}
              onClick={onConfirm}
              autoFocus
            >
              {confirmText}
            </button>
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
