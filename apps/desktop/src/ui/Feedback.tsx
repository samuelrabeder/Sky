import type { ReactNode } from "react";
import { cx } from "./cx";
import { IconAlert, IconCheck, IconInfo } from "./icons";

export function Spinner({ size = 16, label }: { size?: number; label?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2.4}
      strokeLinecap="round"
      className="sky-spin shrink-0"
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    >
      <circle cx="12" cy="12" r="9" opacity={0.2} />
      <path d="M12 3a9 9 0 0 1 9 9" />
    </svg>
  );
}

/** Placeholder block while content loads. Decorative; announce loading through the container. */
export function Skeleton({ className }: { className?: string }) {
  return <div aria-hidden="true" className={cx("sky-skeleton rounded-md", className)} />;
}

export type Tone = "neutral" | "accent" | "danger" | "warn" | "ok";

const tones: Record<Tone, string> = {
  neutral: "bg-sunken text-muted",
  accent: "bg-accent-soft text-accent",
  danger: "bg-danger-soft text-danger",
  warn: "bg-warn-soft text-warn",
  ok: "bg-ok-soft text-ok",
};

export function Badge({ tone = "neutral", children, title }: { tone?: Tone; children: ReactNode; title?: string }) {
  return (
    <span
      title={title}
      className={cx("inline-flex items-center rounded-full px-1.5 py-px text-2xs leading-4 font-medium whitespace-nowrap", tones[tone])}
    >
      {children}
    </span>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex min-w-5 items-center justify-center rounded border border-line border-b-control bg-surface px-1 font-mono text-2xs leading-4 text-muted">
      {children}
    </kbd>
  );
}

const bannerIcon = { info: IconInfo, warn: IconAlert, danger: IconAlert, ok: IconCheck } as const;
const bannerTone = {
  info: "bg-accent-soft text-fg",
  warn: "bg-warn-soft text-fg",
  danger: "bg-danger-soft text-fg",
  ok: "bg-ok-soft text-fg",
} as const;
const bannerIconTone = { info: "text-accent", warn: "text-warn", danger: "text-danger", ok: "text-ok" } as const;

/**
 * Inline message. Errors use `role="alert"` (announced at once), the rest `role="status"`.
 * Colour is never the only signal: every tone has its own icon and the text says what happened.
 */
export function Banner({
  tone = "info",
  title,
  children,
  action,
}: {
  tone?: keyof typeof bannerTone;
  title?: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  const Icon = bannerIcon[tone];
  return (
    <div
      role={tone === "danger" ? "alert" : "status"}
      className={cx("flex items-start gap-2.5 rounded-lg px-3 py-2.5 text-xs leading-relaxed", bannerTone[tone])}
    >
      <Icon className={cx("mt-px shrink-0", bannerIconTone[tone])} />
      <div className="min-w-0 flex-1 break-words">
        {title && <p className="font-semibold">{title}</p>}
        {children && <div className={title ? "text-muted" : undefined}>{children}</div>}
      </div>
      {action && <div className="shrink-0">{action}</div>}
    </div>
  );
}

/** Determinate when `value` (0..1) is given, indeterminate otherwise. */
export function Progress({ value, label, tone = "accent" }: { value?: number | null; label: string; tone?: "accent" | "ok" | "warn" | "danger" }) {
  const pct = value === null || value === undefined ? null : Math.round(Math.min(Math.max(value, 0), 1) * 100);
  const fill = { accent: "bg-accent", ok: "bg-ok", warn: "bg-warn", danger: "bg-danger" }[tone];
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct ?? undefined}
      className="h-1.5 w-full overflow-hidden rounded-full bg-sunken"
    >
      <div
        className={cx("h-full rounded-full transition-[width] duration-200", fill, pct === null && "sky-skeleton w-1/3")}
        style={pct === null ? undefined : { width: `${pct}%` }}
      />
    </div>
  );
}

export function EmptyState({ title, children, action, icon }: { title: string; children?: ReactNode; action?: ReactNode; icon?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-2 px-6 py-10 text-center">
      {icon && <div className="mb-1 grid size-10 place-items-center rounded-full bg-sunken text-muted">{icon}</div>}
      <p className="text-base font-semibold">{title}</p>
      {children && <p className="max-w-xs text-xs text-muted">{children}</p>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}
