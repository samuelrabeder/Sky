import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { cx } from "./cx";

export interface TabDef {
  id: string;
  label: string;
  icon?: ReactNode;
}

/**
 * Tabs with automatic activation: arrow keys move focus and select, Home/End jump. Only the
 * selected tab is in the tab order (roving tabindex), so Tab leaves the tab list for the panel.
 * Render the panel yourself with `role="tabpanel"` and `aria-labelledby={tabId(listId, id)}`.
 */
export function Tabs({
  tabs,
  value,
  onChange,
  label,
  orientation = "horizontal",
  listId,
}: {
  tabs: TabDef[];
  value: string;
  onChange: (id: string) => void;
  label: string;
  orientation?: "horizontal" | "vertical";
  /** Stable id prefix, so panels can reference their tab. */
  listId: string;
}) {
  const refs = useRef<Record<string, HTMLButtonElement | null>>({});
  const vertical = orientation === "vertical";
  const onKeyDown = (e: KeyboardEvent) => {
    const prev = vertical ? "ArrowUp" : "ArrowLeft";
    const next = vertical ? "ArrowDown" : "ArrowRight";
    const i = tabs.findIndex((t) => t.id === value);
    let target = -1;
    if (e.key === next) target = (i + 1) % tabs.length;
    else if (e.key === prev) target = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") target = 0;
    else if (e.key === "End") target = tabs.length - 1;
    const tab = tabs[target];
    if (!tab) return;
    e.preventDefault();
    onChange(tab.id);
    refs.current[tab.id]?.focus();
  };
  return (
    <div role="tablist" aria-label={label} aria-orientation={orientation} onKeyDown={onKeyDown} className={cx("flex gap-0.5", vertical ? "flex-col" : "items-center")}>
      {tabs.map((t) => (
        <button
          key={t.id}
          ref={(el) => {
            refs.current[t.id] = el;
          }}
          id={tabId(listId, t.id)}
          type="button"
          role="tab"
          aria-selected={t.id === value}
          aria-controls={`${tabId(listId, t.id)}-panel`}
          tabIndex={t.id === value ? 0 : -1}
          onClick={() => {
            onChange(t.id);
          }}
          className={cx(
            "flex items-center gap-2 rounded-md px-2.5 py-1.5 text-sm font-medium whitespace-nowrap transition-colors duration-100",
            t.id === value ? "bg-sunken text-fg" : "text-muted hover:bg-sunken/60 hover:text-fg",
          )}
        >
          {t.icon}
          {t.label}
        </button>
      ))}
    </div>
  );
}

export function tabId(listId: string, id: string): string {
  return `${listId}-${id}`;
}

export function TabPanel({ listId, id, children, className }: { listId: string; id: string; children: ReactNode; className?: string }) {
  return (
    <div role="tabpanel" id={`${tabId(listId, id)}-panel`} aria-labelledby={tabId(listId, id)} tabIndex={0} className={className}>
      {children}
    </div>
  );
}

/** Convenience for components that need a unique tab-list id. */
export function useTabsId(): string {
  return useId();
}
