import { useEffect, useState, type ReactNode } from 'react';
import * as SelectPrimitive from '@radix-ui/react-select';
import * as SwitchPrimitive from '@radix-ui/react-switch';
import * as DialogPrimitive from '@radix-ui/react-dialog';

export interface Option {
  value: string;
  label: string;
  /** 标签前的小图标（如更新源的 GitHub / AtomGit 标记） */
  icon?: ReactNode;
  /**
   * 列表里跟在主文本后面的灰色说明（串口的设备友好名）。
   * 只出现在展开的列表里；选中后触发框里只显示 label。
   */
  desc?: string;
  /** 悬停提示，例如 VID/PID、厂商、序列号 */
  title?: string;
}

export function Select({
  value,
  onChange,
  options,
  placeholder = '请选择...',
  missingText,
  disabled,
}: {
  value: string;
  onChange: (v: string) => void;
  options: Option[];
  placeholder?: string;
  /** 当前值不在候选里时仍显示当前值，并在后面追加这段灰色提示（如「 (无效)」）。 */
  missingText?: string;
  disabled?: boolean;
}) {
  const missing = !!missingText && value !== '' && !options.some((o) => o.value === value);
  return (
    <SelectPrimitive.Root value={value} onValueChange={onChange} disabled={disabled}>
      <SelectPrimitive.Trigger className="select-trigger" type="button">
        {/* Radix 的 Value 会丢掉 className，所以用外层 span 承担 flex 布局 */}
        <span className="v">
          {missing ? (
            <>
              {value}
              <span className="invalid-tag">{missingText}</span>
            </>
          ) : (
            <SelectPrimitive.Value placeholder={placeholder} />
          )}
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
        {/* align="end"：弹层默认与下拉框右对齐（内容更长时向左展开）；
            左侧空间不够时 floating-ui 的 flip 会自动改成左对齐。 */}
        <SelectPrimitive.Content className="select-content" position="popper" sideOffset={4} align="end">
          <SelectPrimitive.Viewport>
            {options.length === 0 ? (
              /* 空列表：与 GPUI 的下拉一致，给一个空状态图标而不是一条扁边 */
              <div className="select-empty" role="presentation">
                <svg viewBox="0 0 24 24" width="28" height="28" aria-hidden="true">
                  <polyline
                    points="22 12 16 12 14 15 10 15 8 12 2 12"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                  <path
                    d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              </div>
            ) : (
              options.map((o) => (
                <SelectPrimitive.Item
                  key={o.value}
                  value={o.value}
                  className="select-item"
                  title={o.title}
                >
                  {/* 主文本放进 ItemText：Radix 只把它的内容复制进触发框，
                      灰色说明放在外面，于是选中后触发框里只剩主文本。 */}
                  <SelectPrimitive.ItemText>
                    <span className="opt-with-icon">
                      {o.icon}
                      <span>{o.label}</span>
                    </span>
                  </SelectPrimitive.ItemText>
                  {o.desc ? <span className="opt-sub">{o.desc}</span> : null}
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
              ))
            )}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}

/** 图标按钮：与下拉框同高，激活态（`active`）用主题色描边与图标色。 */
export function IconButton({
  icon,
  title,
  onClick,
  active,
  danger,
  disabled,
}: {
  icon: ReactNode;
  title: string;
  onClick: () => void;
  active?: boolean;
  danger?: boolean;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      className={`icon-btn${active ? ' on' : ''}${danger ? ' danger' : ''}`}
      title={title}
      onClick={onClick}
      disabled={disabled}
    >
      {icon}
    </button>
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

/**
 * 数字输入框：没有左右 ± 按钮，单位显示在框内右侧。
 *
 * 上下方向键仍可增减（键盘操作不受按钮影响）。
 */
export function NumberField({
  value,
  min = 0,
  max = 1e9,
  step = 1,
  unit,
  decimals = 0,
  onChange,
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  /** 允许的小数位数：0 表示只取整数（默认），>0 时保留对应位数 */
  decimals?: number;
  onChange: (n: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const factor = Math.pow(10, decimals);
  const clamp = (n: number) => Math.min(max, Math.max(min, Math.round(n * factor) / factor));
  return (
    <div className="numfield">
      <input
        className="input"
        value={text}
        inputMode={decimals > 0 ? 'decimal' : 'numeric'}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          const n = Number(text);
          onChange(Number.isFinite(n) && text.trim() !== '' ? clamp(n) : value);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') (e.target as HTMLInputElement).blur();
          if (e.key === 'ArrowUp') {
            e.preventDefault();
            onChange(clamp(value + step));
          }
          if (e.key === 'ArrowDown') {
            e.preventDefault();
            onChange(clamp(value - step));
          }
        }}
      />
      {unit && <span className="numfield-unit">{unit}</span>}
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  title,
  align,
  extra,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
  /** 悬浮气泡说明 */
  title?: string;
  /**
   * 开关在行内的位置：
   * - 不传：标签在左、开关紧跟其后（同组用 --sw-lbl 定宽对齐）
   * - 'end'：标签靠左、开关推到本行右端（右对齐到所在栏的右边缘）
   */
  align?: 'end';
  /**
   * 排在开关前面的附加按钮（如「自定义断帧」那一行的铅笔按钮）：
   * 它和开关一起靠行右端，点它不会切换开关。
   */
  extra?: ReactNode;
}) {
  return (
    <div className={align === 'end' ? 'sw end' : 'sw'} title={title}>
      <span className="lbl" onClick={() => onChange(!checked)}>
        {label}
      </span>
      {extra ? <span className="sw-extra">{extra}</span> : null}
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

/** 表单弹窗：标题 + 说明 + 若干表单行 + 操作按钮。 */
export function FormDialog({
  open,
  onClose,
  title,
  description,
  wide,
  cornerClose,
  dialogClassName,
  actions,
  children,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  /** 说明文字（Radix 要求弹窗带描述，缺了会告警） */
  description: string;
  /** 加宽：给十六进制标记这类长输入留位置 */
  wide?: boolean;
  /** 在右上角显示 X 关闭按钮 */
  cornerClose?: boolean;
  /** 额外附加到弹窗内容容器的类名 */
  dialogClassName?: string;
  /** 自定义底部操作按钮；不传时只放一个「关闭」 */
  actions?: ReactNode;
  children: ReactNode;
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
        <DialogPrimitive.Content
          className={`dlg-content${wide ? ' wide' : ''}${dialogClassName ? ` ${dialogClassName}` : ''}`}
        >
          {cornerClose ? (
            <DialogPrimitive.Close asChild>
              <button type="button" className="dlg-close" title="关闭" aria-label="关闭">
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                  <path
                    d="M3.5 3.5l9 9M12.5 3.5l-9 9"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                  />
                </svg>
              </button>
            </DialogPrimitive.Close>
          ) : null}
          <DialogPrimitive.Title asChild>
            <h5>{title}</h5>
          </DialogPrimitive.Title>
          <DialogPrimitive.Description asChild>
            <p>{description}</p>
          </DialogPrimitive.Description>
          {children}
          <div className="dlg-actions">
            {actions ?? (
              <DialogPrimitive.Close asChild>
                <button type="button" className="btn sm" onClick={onClose}>
                  关闭
                </button>
              </DialogPrimitive.Close>
            )}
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
