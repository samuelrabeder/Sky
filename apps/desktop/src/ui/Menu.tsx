import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { cx } from "./cx";
import { IconCheck } from "./icons";
import { firstEnabled, lastEnabled, nextEnabled, typeaheadBuffer } from "./menuNav";
import { placeAtPoint, placePopup } from "./placement";

export interface MenuItem {
  id: string;
  label: string;
  icon?: ReactNode;
  /** Shown right-aligned, for example a shortcut. */
  hint?: string;
  disabled?: boolean;
  danger?: boolean;
  /** Present: the item is a radio/checkbox style choice and shows a check when true. */
  checked?: boolean;
}

interface PanelProps {
  items: MenuItem[];
  label: string;
  onSelect: (id: string) => void;
  onClose: (restoreFocus: boolean) => void;
  /** Position in viewport coordinates, computed by the caller. */
  place: (size: { width: number; height: number }) => { left: number; top: number; maxHeight: number };
}

function MenuPanel({ items, label, onSelect, onClose, place }: PanelProps) {
  const root = useRef<HTMLDivElement>(null);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const [pos, setPos] = useState<{ left: number; top: number; maxHeight: number } | null>(null);
  const query = useRef({ text: "", at: 0 });
  const initial = Math.max(items.findIndex((i) => i.checked), firstEnabled(items));

  useLayoutEffect(() => {
    const el = root.current;
    if (!el) return;
    setPos(place({ width: el.offsetWidth, height: el.scrollHeight }));
  }, [place]);

  const focus = useCallback((i: number) => {
    refs.current[i]?.focus();
  }, []);

  useEffect(() => {
    if (pos) focus(initial);
    // Focus the first (or checked) item once, when the menu is positioned.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pos === null]);

  useEffect(() => {
    const away = (e: PointerEvent) => {
      if (root.current && !root.current.contains(e.target as Node)) onClose(false);
    };
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("blur", () => {
      onClose(false);
    });
    return () => {
      document.removeEventListener("pointerdown", away, true);
    };
  }, [onClose]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const current = refs.current.findIndex((b) => b === document.activeElement);
    let next = -1;
    switch (e.key) {
      case "ArrowDown":
        next = nextEnabled(items, current, 1);
        break;
      case "ArrowUp":
        next = nextEnabled(items, current, -1);
        break;
      case "Home":
        next = firstEnabled(items);
        break;
      case "End":
        next = lastEnabled(items);
        break;
      case "Escape":
        e.preventDefault();
        e.stopPropagation();
        onClose(true);
        return;
      case "Tab":
        onClose(false);
        return;
      default:
        if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
          const now = Date.now();
          const q = query.current;
          q.text = now - q.at > 700 ? e.key : q.text + e.key;
          q.at = now;
          next = typeaheadBuffer(items, current, q.text);
        }
        if (next < 0) return;
    }
    e.preventDefault();
    if (next >= 0) focus(next);
  };

  return createPortal(
    <div
      ref={root}
      role="menu"
      aria-label={label}
      onKeyDown={onKeyDown}
      style={{ position: "fixed", left: pos?.left ?? 0, top: pos?.top ?? 0, maxHeight: pos?.maxHeight, visibility: pos ? "visible" : "hidden" }}
      className="sky-root sky-pop z-50 min-w-44 overflow-y-auto rounded-lg border border-line bg-surface p-1 shadow-pop"
    >
      {items.map((item, i) => (
        <button
          key={item.id}
          ref={(el) => {
            refs.current[i] = el;
          }}
          type="button"
          role={item.checked === undefined ? "menuitem" : "menuitemradio"}
          aria-checked={item.checked}
          disabled={item.disabled}
          tabIndex={-1}
          onClick={() => {
            onSelect(item.id);
            onClose(true);
          }}
          className={cx(
            "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm transition-colors duration-75 outline-none",
            "hover:bg-sunken focus:bg-sunken focus-visible:outline-2 focus-visible:-outline-offset-2 disabled:opacity-40",
            item.danger ? "text-danger" : "text-fg",
          )}
        >
          <span className="grid size-4 shrink-0 place-items-center text-muted">{item.checked ? <IconCheck width={14} height={14} /> : item.icon}</span>
          <span className="min-w-0 flex-1 truncate">{item.label}</span>
          {item.hint && <span className="shrink-0 pl-3 text-xs text-muted">{item.hint}</span>}
        </button>
      ))}
    </div>,
    document.body,
  );
}

/** A button that opens a menu. Arrow keys, Home/End, type-ahead, Esc and Tab behave as in native menus. */
export function Dropdown({
  label,
  items,
  onSelect,
  trigger,
  align = "start",
}: {
  /** Accessible name of the menu. */
  label: string;
  items: MenuItem[];
  onSelect: (id: string) => void;
  trigger: (props: { open: boolean; props: Record<string, unknown>; ref: (el: HTMLButtonElement | null) => void }) => ReactNode;
  align?: "start" | "end";
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement | null>(null);
  const id = useId();
  const close = useCallback((restoreFocus: boolean) => {
    setOpen(false);
    if (restoreFocus) button.current?.focus();
  }, []);
  const place = useCallback(
    (size: { width: number; height: number }) => {
      const r = button.current?.getBoundingClientRect();
      if (!r) return { left: 0, top: 0, maxHeight: 400 };
      const p = placePopup({ left: r.left, top: r.top, width: r.width, height: r.height }, size, { width: window.innerWidth, height: window.innerHeight }, align);
      return { left: p.left, top: p.top, maxHeight: p.maxHeight };
    },
    [align],
  );

  return (
    <>
      {trigger({
        open,
        ref: (el) => {
          button.current = el;
        },
        props: {
          "aria-haspopup": "menu",
          "aria-expanded": open,
          "aria-controls": open ? id : undefined,
          onClick: () => {
            setOpen((o) => !o);
          },
          onKeyDown: (e: KeyboardEvent) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              setOpen(true);
            }
          },
        },
      })}
      {open && <MenuPanel items={items} label={label} onSelect={onSelect} onClose={close} place={place} />}
    </>
  );
}

/**
 * Context menu for a region: right click, the Menu key or Shift+F10 on the focused region.
 * The region is focusable (`tabIndex=0`) so keyboard users can reach it.
 */
export function ContextMenuArea({
  label,
  items,
  onSelect,
  children,
  className,
  focusable = true,
}: {
  /** Accessible name of the menu. */
  label: string;
  items: MenuItem[];
  onSelect: (id: string) => void;
  children: ReactNode;
  className?: string;
  /**
   * The region itself is a tab stop that opens the menu with the Menu key or Shift+F10. Set it
   * to false when the region already contains a focusable control: the key press then bubbles
   * up from that control, and the row has one tab stop instead of two.
   */
  focusable?: boolean;
}) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const area = useRef<HTMLDivElement>(null);
  const close = useCallback((restoreFocus: boolean) => {
    setAt(null);
    if (restoreFocus) (focusable ? area.current : area.current?.querySelector<HTMLElement>("button, [href], input, [tabindex]"))?.focus();
  }, [focusable]);
  const place = useCallback(
    (size: { width: number; height: number }) => (at ? placeAtPoint(at, size, { width: window.innerWidth, height: window.innerHeight }) : { left: 0, top: 0, maxHeight: 400 }),
    [at],
  );
  return (
    <>
      <div
        ref={area}
        tabIndex={focusable ? 0 : undefined}
        role={focusable ? "group" : undefined}
        aria-label={focusable ? label : undefined}
        className={className}
        onContextMenu={(e) => {
          e.preventDefault();
          setAt({ x: e.clientX, y: e.clientY });
        }}
        onKeyDown={(e) => {
          if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
            e.preventDefault();
            const r = e.currentTarget.getBoundingClientRect();
            setAt({ x: r.left + 16, y: r.top + 16 });
          }
        }}
      >
        {children}
      </div>
      {at && <MenuPanel items={items} label={label} onSelect={onSelect} onClose={close} place={place} />}
    </>
  );
}
