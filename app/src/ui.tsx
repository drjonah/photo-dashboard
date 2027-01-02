import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";

// ---- icons, drawn on a 20 x 20 grid ----

const paths = {
  library: "M3 4.5h5.5v5H3zM11.5 4.5H17v11h-5.5zM3 12.5h5.5v3H3z",
  heart: "M10 16.2S3.2 12.3 3.2 7.7A3.6 3.6 0 0 1 10 6a3.6 3.6 0 0 1 6.8 1.7c0 4.6-6.8 8.5-6.8 8.5z",
  album: "M3.5 6.5h13v10h-13zM5.5 4h9",
  trip: "M10 17.2s5.2-5 5.2-9a5.2 5.2 0 0 0-10.4 0c0 4 5.2 9 5.2 9zM10 10.1a1.9 1.9 0 1 0 0-3.8 1.9 1.9 0 0 0 0 3.8z",
  person: "M10 9.4a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4zM3.8 16.8c.3-3.3 2.9-5.2 6.2-5.2s5.9 1.9 6.2 5.2",
  calendar: "M3.5 5h13v11.5h-13zM3.5 8.7h13M7 3v3.4M13 3v3.4",
  map: "M3 5.2l4.7-1.7 4.6 1.7L17 3.5v11.3l-4.7 1.7-4.6-1.7L3 16.5zM7.7 3.5v11.3M12.3 5.2v11.3",
  copies: "M7 7h9.5v9.5H7zM13 7V3.5H3.5V13H7",
  similar: "M7.5 15a5 5 0 1 0 0-10 5 5 0 0 0 0 10zM12.5 15a5 5 0 1 0 0-10 5 5 0 0 0 0 10z",
  phone: "M6 2h8v12H6zM9 4.2h2M10 14v4",
  screen: "M6 2.8h8v14.4H6zM9 15h2",
  idea: "M7.5 14.3h5M8.3 17h3.4M7.6 14.3c0-1.9-2.4-2.8-2.4-6a4.8 4.8 0 0 1 9.6 0c0 3.2-2.4 4.1-2.4 6",
  rest: "M3.5 3.5h5v5h-5zM11.5 3.5h5v5h-5zM3.5 11.5h5v5h-5zM11.5 11.5h5v5h-5z",
  later: "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM10 6v4.2l2.8 1.7",
  trash: "M4 5.5h12M8 5.3V3.5h4v1.8M5.5 5.5l.8 11h7.4l.8-11M8.5 8.5v5M11.5 8.5v5",
  drive: "M3 11h14v5H3zM3 11l2.3-6.5h9.4L17 11M13.7 13.5h.1",
  gear: "M8.8 4.7L8.9 2.8L11.1 2.8L11.2 4.7L12.9 5.4L14.3 4.1L15.9 5.7L14.6 7.1L15.3 8.8L17.2 8.9L17.2 11.1L15.3 11.2L14.6 12.9L15.9 14.3L14.3 15.9L12.9 14.6L11.2 15.3L11.1 17.2L8.9 17.2L8.8 15.3L7.1 14.6L5.7 15.9L4.1 14.3L5.4 12.9L4.7 11.2L2.8 11.1L2.8 8.9L4.7 8.8L5.4 7.1L4.1 5.7L5.7 4.1L7.1 5.4zM10 12.3a2.3 2.3 0 1 0 0-4.6 2.3 2.3 0 0 0 0 4.6z",
  search: "M9 14.5a5.5 5.5 0 1 0 0-11 5.5 5.5 0 0 0 0 11zM13 13l4 4",
  close: "M5 5l10 10M15 5L5 15",
  back: "M12.5 4.5L7 10l5.5 5.5",
  next: "M7.5 4.5L13 10l-5.5 5.5",
  down: "M5.5 8l4.5 4.5L14.5 8",
  filter: "M3.5 6h13M6 10h8M8.5 14h3",
  broom: "M11.5 9L16.5 3.5M8 8.2l4 3.6M8 8.2L3.5 11.5c1.2 2.6 3 4.3 5.7 5.3L12 11.8M6.3 14l1.6-1.5",
  sort: "M7 4.5v11M4.2 12.7L7 15.5l2.8-2.8M13 15.5v-11M10.2 7.3L13 4.5l2.8 2.8",
  check: "M4.5 10.5l3.7 3.7 7.3-8",
  info: "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM10 9v4.5M10 6.4v.1",
  undo: "M7.5 4L4 7.5 7.5 11M4 7.5h7.5a4.2 4.2 0 0 1 0 8.5H8",
  play: "M7 4.5v11l8.5-5.5z",
  plus: "M10 4v12M4 10h12",
  more: "M4.8 10h.1M10 10h.1M15.1 10h.1",
  grip: "M7.5 5h.1M12.4 5h.1M7.5 10h.1M12.4 10h.1M7.5 15h.1M12.4 15h.1",
  lock: "M5 9h10v7.5H5zM7 9V6.8a3 3 0 0 1 6 0V9",
  folder: "M3 5h5l1.6 2H17v9H3z",
  reveal: "M8 4H4v12h12v-4M11 4h5v5M16 4l-7 7",
  copyout: "M10 3v9.5M6.3 9L10 12.7 13.7 9M4 16.5h12",
  live: "M10 11.6a1.6 1.6 0 1 0 0-3.2 1.6 1.6 0 0 0 0 3.2zM10 14.4a4.4 4.4 0 1 0 0-8.8 4.4 4.4 0 0 0 0 8.8zM10 17.3a7.3 7.3 0 1 0 0-14.6 7.3 7.3 0 0 0 0 14.6z",
  compare: "M3 4.5h6v11H3zM11 4.5h6v11h-6z",
  one: "M3.5 4.5h13v9h-13zM7 16.5h6",
  pause: "M7 4.5v11M13 4.5v11",
  warn: "M10 3.5l7.2 12.7H2.8zM10 8.3v3.6M10 14v.1",
} as const;
export type IconName = keyof typeof paths;

export function Icon({ name, size = 18, fill = false }: { name: IconName; size?: number; fill?: boolean }) {
  const dots = name === "more" || name === "grip";
  return (
    <svg width={size} height={size} viewBox="0 0 20 20" fill={fill ? "currentColor" : "none"} stroke="currentColor" strokeWidth={dots ? 2.2 : 1.4} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={paths[name]} />
    </svg>
  );
}

export function IconButton({ icon, label, onClick, on, fill, disabled }: { icon: IconName; label: string; onClick?: () => void; on?: boolean; fill?: boolean; disabled?: boolean }) {
  return (
    <button className={`icon-btn${on ? " on" : ""}`} aria-label={label} title={label} onClick={onClick} disabled={disabled}>
      <Icon name={icon} fill={fill} />
    </button>
  );
}

/** The logo: an aperture, open. */
export const Mark = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
    <circle cx="12" cy="12" r="10.1" fill="none" stroke="var(--accent)" strokeWidth="1.8" />
    <circle cx="12" cy="12" r="4.6" fill="var(--accent)" />
  </svg>
);

// ---- menus ----

/** A button that opens a small panel next to itself. Closes on Escape or a click elsewhere. */
export function Menu({ label, children, className = "chip", on, align = "left", up, title }: {
  label: ReactNode;
  children: (close: () => void) => ReactNode;
  className?: string;
  on?: boolean;
  align?: "left" | "right";
  /** Open above the button, for ones at the bottom of the window. */
  up?: boolean;
  title?: string;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    addEventListener("pointerdown", away, true);
    addEventListener("keydown", key, true);
    return () => {
      removeEventListener("pointerdown", away, true);
      removeEventListener("keydown", key, true);
    };
  }, [open]);
  return (
    <div className="menu-wrap" ref={box}>
      <button className={`${className}${on ? " on" : ""}${open ? " open" : ""}`} onClick={() => setOpen(!open)} aria-expanded={open} title={title} aria-label={title}>
        {label}
      </button>
      {open && <div className={`menu ${align}${up ? " up" : ""}`}>{children(() => setOpen(false))}</div>}
    </div>
  );
}

export function MenuItem({ children, onClick, on, note, danger }: { children: ReactNode; onClick: () => void; on?: boolean; note?: ReactNode; danger?: boolean }) {
  return (
    <button className={`menu-item${on ? " on" : ""}${danger ? " danger" : ""}`} onClick={onClick}>
      <span>{children}</span>
      {note !== undefined && <small>{note}</small>}
      {on && <Icon name="check" size={14} />}
    </button>
  );
}

// ---- small pieces ----

export const Switch = ({ on, label, onChange }: { on: boolean; label: string; onChange: (on: boolean) => void }) => (
  <button className="switch" role="switch" aria-checked={on} aria-label={label} onClick={() => onChange(!on)} />
);

export function Segments<T extends string>({ value, options, onChange }: { value: T; options: [T, ReactNode][]; onChange: (v: T) => void }) {
  return (
    <div className="segments" role="tablist">
      {options.map(([v, label]) => (
        <button key={v} role="tab" aria-selected={v === value} className={v === value ? "on" : ""} onClick={() => onChange(v)}>
          {label}
        </button>
      ))}
    </div>
  );
}

export function Empty({ icon, title, children }: { icon: IconName; title: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <Icon name={icon} size={34} />
      <h2>{title}</h2>
      {children && <div>{children}</div>}
    </div>
  );
}

/** A button that asks once more in place, also when its key `hot` is pressed, before doing something that can't be taken back. */
export function Confirm({ children, ask, yes, onYes, or, className = "btn", disabled, hot, title }: {
  children: ReactNode;
  ask: string;
  yes: string;
  onYes: () => void;
  /** A smaller answer, next to the full one. */
  or?: { label: string; onYes: () => void };
  className?: string;
  disabled?: boolean;
  hot?: string;
  title?: string;
}) {
  const [asking, setAsking] = useState(false);
  // The answer appears under the pointer, so a double click must not give it.
  const [ready, setReady] = useState(false);
  const no = useRef<HTMLButtonElement>(null);
  useKeys((e) => {
    if (e.key !== hot || e.metaKey || e.ctrlKey || asking || disabled) return;
    setAsking(true);
    return true;
  }, !!hot);
  useLayoutEffect(() => {
    if (!asking) return;
    no.current?.focus();
    setReady(false);
    const t = setTimeout(() => setReady(true), 600);
    return () => clearTimeout(t);
  }, [asking]);
  if (!asking) {
    return (
      <button className={className} disabled={disabled} title={title} onClick={() => setAsking(true)}>
        {children}
      </button>
    );
  }
  const answer = (f: () => void) => () => ready && (setAsking(false), f());
  return (
    <span className="confirm" onKeyDown={(e) => e.key === "Escape" && setAsking(false)}>
      <span>{ask}</span>
      <button className="btn danger" onClick={answer(onYes)}>{yes}</button>
      {or && <button className="btn" onClick={answer(or.onYes)}>{or.label}</button>}
      <button className="btn" ref={no} onClick={() => setAsking(false)}>
        Cancel
      </button>
    </span>
  );
}

/** Text that becomes a field when clicked. `hint` stands in while there is no text yet, and `known`
 *  is offered while typing. */
export function Editable({ value, onSave, label, hint, known }: { value: string; onSave: (v: string) => void; label: string; hint?: string; known?: string[] }) {
  const list = useId();
  const [draft, setDraft] = useState<string | null>(null);
  if (draft === null) {
    return (
      <button className={`editable${value ? "" : " hint"}`} title={label} onClick={() => setDraft(value)}>
        {value || hint}
      </button>
    );
  }
  const save = () => {
    if (draft.trim() && draft.trim() !== value) onSave(draft.trim());
    setDraft(null);
  };
  return (
    <>
      <input
        className="editable"
        list={known?.length ? list : undefined}
        aria-label={label}
        autoFocus
        value={draft}
        maxLength={60}
        onFocus={(e) => e.target.select()}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={save}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") save();
          if (e.key === "Escape") setDraft(null);
        }}
      />
      {known && known.length > 0 && <datalist id={list}>{known.map((k) => <option key={k} value={k} />)}</datalist>}
    </>
  );
}

export const typing = (e: KeyboardEvent) => {
  const t = e.target as HTMLElement;
  return t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName);
};

/** Keys for the page on screen. Never fires while someone is typing. */
export function useKeys(on: (e: KeyboardEvent) => boolean | void, enabled = true) {
  const now = useRef(on);
  now.current = on;
  useEffect(() => {
    if (!enabled) return;
    const f = (e: KeyboardEvent) => {
      if (!typing(e) && !e.defaultPrevented && now.current(e)) e.preventDefault();
    };
    addEventListener("keydown", f);
    return () => removeEventListener("keydown", f);
  }, [enabled]);
}

export function useSize<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [size, set] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => set((s) => (s.w === el.clientWidth && s.h === el.clientHeight ? s : { w: el.clientWidth, h: el.clientHeight }));
    read();
    const o = new ResizeObserver(read);
    o.observe(el);
    return () => o.disconnect();
  }, []);
  return [ref, size] as const;
}
