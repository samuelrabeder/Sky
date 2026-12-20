import { useId, type InputHTMLAttributes, type ReactNode, type Ref, type TextareaHTMLAttributes } from "react";
import { cx } from "./cx";

const control =
  "w-full rounded-md border bg-surface px-2.5 text-sm text-fg placeholder:text-subtle transition-colors duration-100 " +
  "focus-visible:border-accent disabled:opacity-50 aria-[invalid=true]:border-danger";

interface FieldProps {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  /** Visually hide the label but keep it for assistive technology. */
  hideLabel?: boolean;
}

function describedBy(id: string, hint: ReactNode, error?: string | null) {
  const ids = [error ? `${id}-err` : null, hint ? `${id}-hint` : null].filter(Boolean).join(" ");
  return ids || undefined;
}

function FieldShell({ id, label, hint, error, hideLabel, children }: FieldProps & { id: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className={cx("text-xs font-medium text-fg", hideLabel && "sr-only")}>
        {label}
      </label>
      {children}
      {hint && !error && (
        <p id={`${id}-hint`} className="text-2xs text-muted">
          {hint}
        </p>
      )}
      {error && (
        <p id={`${id}-err`} role="alert" className="text-2xs text-danger">
          {error}
        </p>
      )}
    </div>
  );
}

interface TextFieldProps extends FieldProps, Omit<InputHTMLAttributes<HTMLInputElement>, "id" | "aria-label"> {
  ref?: Ref<HTMLInputElement>;
  leading?: ReactNode;
}

export function TextField({ label, hint, error, hideLabel, leading, className, ref, ...rest }: TextFieldProps) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} error={error} hideLabel={hideLabel}>
      <div className="relative">
        {leading && <span className="pointer-events-none absolute inset-y-0 left-2.5 grid place-items-center text-subtle">{leading}</span>}
        <input
          id={id}
          ref={ref}
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy(id, hint, error)}
          className={cx(control, "h-8", error ? "border-danger" : "border-control", leading ? "pl-8" : "", className)}
          {...rest}
        />
      </div>
    </FieldShell>
  );
}

interface TextAreaProps extends FieldProps, Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "id" | "aria-label"> {
  ref?: Ref<HTMLTextAreaElement>;
}

export function TextArea({ label, hint, error, hideLabel, className, ref, ...rest }: TextAreaProps) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} error={error} hideLabel={hideLabel}>
      <textarea
        id={id}
        ref={ref}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy(id, hint, error)}
        className={cx(control, "min-h-16 resize-y py-1.5 leading-relaxed", error ? "border-danger" : "border-control", className)}
        {...rest}
      />
    </FieldShell>
  );
}

/** Native select: keeps platform behaviour (type-ahead, touch, screen readers) for free. */
export function SelectField({
  label,
  hideLabel,
  options,
  value,
  onChange,
  hint,
}: FieldProps & { options: { value: string; label: string }[]; value: string; onChange: (value: string) => void }) {
  const id = useId();
  return (
    <FieldShell id={id} label={label} hint={hint} hideLabel={hideLabel}>
      <select
        id={id}
        value={value}
        aria-describedby={describedBy(id, hint)}
        onChange={(e) => {
          onChange(e.target.value);
        }}
        className={cx(control, "h-8 border-control pr-6")}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    </FieldShell>
  );
}

/** A labelled on/off switch. Space and Enter toggle; state is exposed as `aria-checked`. */
export function Switch({
  checked,
  onChange,
  label,
  description,
  disabled,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  description?: string;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className="flex items-start justify-between gap-4">
      <div className="min-w-0">
        <label htmlFor={id} className="text-sm font-medium">
          {label}
        </label>
        {description && (
          <p id={`${id}-d`} className="text-xs text-muted">
            {description}
          </p>
        )}
      </div>
      <button
        id={id}
        type="button"
        role="switch"
        aria-checked={checked}
        aria-describedby={description ? `${id}-d` : undefined}
        disabled={disabled}
        onClick={() => {
          onChange(!checked);
        }}
        className={cx(
          "relative mt-0.5 h-5 w-9 shrink-0 rounded-full border transition-colors duration-150 disabled:opacity-40",
          checked ? "border-accent bg-accent" : "border-control bg-sunken",
        )}
      >
        <span
          aria-hidden="true"
          className={cx(
            "absolute top-1/2 size-3.5 -translate-y-1/2 rounded-full transition-all duration-150",
            checked ? "left-[18px] bg-accent-fg" : "left-0.5 bg-control",
          )}
        />
      </button>
    </div>
  );
}
