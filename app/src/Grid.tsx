import { memo, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ALIKE, CLIP, COPIES, FAV, KEPT, LIVE, MARKED, PROTECTED, VIDEO, pic, type Grid } from "./api";
import { day, month, num, seconds } from "./format";
import { HeaderHeight } from "./Page";
import { ALSO, layOut, lower, type Head } from "./layout";
import { decide, favorite, lastSeen, look, noun, viewing } from "./store";
import { Icon, useKeys, useSize } from "./ui";

/** Where each page was scrolled to, so that coming back lands in the same spot. */
const places = new Map<string, number>();

type TileProps = {
  id: number; i: number; x: number; y: number; w: number; h: number;
  flags: number; color: string; secs?: number; selected: boolean; picking: boolean; cursor: boolean; wait: boolean; seen: boolean;
  onOpen: (i: number, e: React.MouseEvent) => void;
  onPick: (i: number, shift: boolean) => void;
};

const Tile = memo(function Tile({ id, i, x, y, w, h, flags, color, secs, selected, picking, cursor, wait, seen, onOpen, onPick }: TileProps) {
  const [state, set] = useState<"" | "in" | "none">("");
  const marked = flags & MARKED;
  return (
    <div
      data-photo={id}
      className={`tile${selected ? " sel" : ""}${picking ? " picking" : ""}${cursor ? " cursor" : ""}${marked ? " marked" : ""}${seen ? " seen" : ""}`}
      style={{ transform: `translate(${x}px, ${y}px)`, width: w, height: h, background: color ? `#${color}` : undefined }}
    >
      <button className="tile-open" tabIndex={-1} aria-label={`Open photo ${i + 1}`} onClick={(e) => onOpen(i, e)}>
        {!wait && state !== "none" && <img src={pic(id)} alt="" draggable={false} decoding="async" className={state} onLoad={() => set("in")} onError={() => set("none")} />}
      </button>
      <button className="tile-pick" tabIndex={-1} aria-label={selected ? "Deselect" : "Select"} onClick={(e) => onPick(i, e.shiftKey)}>
        <Icon name="check" size={13} />
      </button>
      <span className="tile-marks">
        {marked ? <i className="bad"><Icon name="trash" size={13} /></i> : null}
        {flags & KEPT ? <i className="good"><Icon name="check" size={13} /></i> : null}
        {flags & PROTECTED ? <i><Icon name="lock" size={13} /></i> : null}
        {flags & COPIES && w > 90 ? <i><Icon name="copies" size={13} /></i> : null}
        {flags & ALIKE && w > 120 ? <i><Icon name="similar" size={13} /></i> : null}
        {flags & FAV ? <i><Icon name="heart" size={13} fill /></i> : null}
      </span>
      {flags & CLIP ? <span className="tile-time"><Icon name="live" size={13} />{secs === undefined ? "" : seconds(secs)}</span> : flags & VIDEO ? <span className="tile-time">{secs === undefined ? <Icon name="play" size={12} fill /> : seconds(secs)}</span> : null}
      {flags & LIVE ? <span className="tile-time"><Icon name="live" size={13} /></span> : null}
    </div>
  );
});

export function PhotoGrid({ grid, page, size, byDay, selected, onSelect, next, plain, under }: {
  grid: Grid; page: string; size: number; byDay: boolean;
  selected: Set<number>; onSelect: (s: Set<number>) => void;
  /** Going through a pile: the viewer moves on after each decision. */
  next?: boolean;
  /** Everything here is marked, so it needn't be shown on each photo. */
  plain?: boolean;
  /** The header comes right before the grid, so the photos scroll on beneath it. */
  under?: boolean;
}) {
  const header = useContext(HeaderHeight);
  const pad = under ? header : 0;
  const [box, { w: full, h: whole }] = useSize<HTMLDivElement>();
  // A long library gets its years down the side, in a margin of their own.
  const long = byDay && grid.ids.length > 80;
  const tall = whole - pad;
  // Room to scroll the last photos out from under the actions for the selected ones.
  const end = selected.size ? 84 : 28;
  const width = Math.max(0, full - 24 - (long ? 60 : 24));
  const plan = useMemo(() => layOut(grid, width, size, byDay), [grid, width, size, byDay]);
  const [top, setTop] = useState(0);
  const [fast, setFast] = useState(false);
  const [cursor, setCursor] = useState<number | null>(null);
  const calm = useRef(0);
  const anchor = useRef<number | null>(null);
  const ready = width > 50;

  // Come back to where this page was, and keep the same photo in view when sizes change.
  const held = useRef<{ plan: typeof plan; id: number; off: number } | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || !ready) return;
    const old = held.current;
    if (!old) {
      el.scrollTop = places.get(page) ?? 0;
    } else if (old.plan !== plan) {
      const i = grid.ids.indexOf(old.id);
      if (i >= 0 && el.scrollTop > 0) el.scrollTop = plan.y[i] - old.off;
    }
    setTop(el.scrollTop);
    remember(el.scrollTop);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [plan, ready]);

  const remember = (y: number) => {
    places.set(page, y);
    const i = Math.min(lower(plan.y, y), grid.ids.length - 1);
    held.current = i >= 0 ? { plan, id: grid.ids[i], off: plan.y[i] - y } : { plan, id: -1, off: 0 };
  };

  const onScroll = () => {
    const y = box.current!.scrollTop;
    // Flying past: wait with the pictures until it slows down.
    if (Math.abs(y - top) > tall * 1.5) {
      setFast(true);
      clearTimeout(calm.current);
      calm.current = window.setTimeout(() => setFast(false), 90);
    }
    setTop(y);
    remember(y);
  };
  useEffect(() => () => clearTimeout(calm.current), []);

  const show = useCallback((i: number) => {
    const el = box.current;
    if (!el || i < 0 || i >= plan.y.length) return;
    const [a, b] = [plan.y[i] - 50, plan.y[i] + plan.h[i] + 12];
    if (a < el.scrollTop) el.scrollTop = a;
    else if (b > el.scrollTop + el.clientHeight - pad) el.scrollTop = b - el.clientHeight + pad;
  }, [plan, box, pad]);

  // Back from the viewer: show where the last photo is.
  const [seen, setSeen] = useState<number | null>(null);
  useEffect(() => lastSeen.sub(() => {
    const id = lastSeen.get();
    if (id === null) return;
    const i = grid.ids.indexOf(id);
    if (i < 0) return;
    show(i);
    setCursor(i);
    setSeen(id);
    setTimeout(() => setSeen((s) => (s === id ? null : s)), 900);
  }), [grid, show]);

  const pick = useCallback((i: number, shift: boolean) => {
    const s = new Set(selected);
    if (shift && anchor.current !== null) {
      const [a, b] = [Math.min(anchor.current, i), Math.max(anchor.current, i)];
      for (let k = a; k <= b; k++) s.add(grid.ids[k]);
    } else {
      if (!s.delete(grid.ids[i])) s.add(grid.ids[i]);
      anchor.current = i;
    }
    setCursor(i);
    onSelect(s);
  }, [grid, selected, onSelect]);

  const open = useCallback((i: number, e: React.MouseEvent) => {
    if (e.metaKey || e.shiftKey || selected.size) return pick(i, e.shiftKey);
    look(grid.ids, i, next);
  }, [grid, selected, pick, next]);

  const pickDay = (h: Head) => {
    const ids = grid.ids.slice(h.from, h.from + h.count);
    const s = new Set(selected);
    const all = ids.every((id) => s.has(id));
    ids.forEach((id) => (all ? s.delete(id) : s.add(id)));
    onSelect(s);
  };

  useKeys((e) => {
    if (viewing.get()) return;
    const n = grid.ids.length;
    const at = cursor !== null && cursor < n ? cursor : null;
    const to = (i: number) => {
      i = Math.max(0, Math.min(n - 1, i));
      setCursor(i);
      show(i);
      return true;
    };
    const line = (dir: 1 | -1) => {
      if (at === null) return to(lower(plan.y, top));
      const mid = plan.x[at] + plan.w[at] / 2;
      let i = at;
      while (i >= 0 && i < n && plan.y[i] === plan.y[at]) i += dir;
      if (i < 0 || i >= n) return true;
      const row = plan.y[i];
      let best = i;
      for (; i >= 0 && i < n && plan.y[i] === row; i += dir) {
        if (Math.abs(plan.x[i] + plan.w[i] / 2 - mid) < Math.abs(plan.x[best] + plan.w[best] / 2 - mid)) best = i;
      }
      return to(best);
    };
    if (e.metaKey && e.key === "a") {
      onSelect(new Set(grid.ids));
      return true;
    }
    if (e.metaKey || e.ctrlKey || e.altKey || !n) return;
    const ids = selected.size ? [...selected] : at !== null ? [grid.ids[at]] : [];
    switch (e.key) {
      case "ArrowRight": return at === null ? to(lower(plan.y, top)) : to(at + 1);
      case "ArrowLeft": return at === null ? to(lower(plan.y, top)) : to(at - 1);
      case "ArrowDown": return line(1);
      case "ArrowUp": return line(-1);
      case "Enter": case " ":
        if (at !== null) look(grid.ids, at, next);
        return true;
      case "x": if (at !== null) pick(at, false); return true;
      case "Escape":
        if (!selected.size) return;
        onSelect(new Set());
        return true;
    }
    // Photos on a phone aren't in the library, so they can't be marked or kept there.
    if (grid.ids[0] < 0) return;
    switch (e.key) {
      case "d": case "Backspace": case "Delete":
        if (ids.length) decide(ids, "delete").then(() => onSelect(new Set()));
        return true;
      case "k":
        if (ids.length) decide(ids, "keep").then(() => onSelect(new Set()));
        return true;
      case "l":
        if (ids.length && noun() !== "clip") decide(ids, "later").then(() => onSelect(new Set()));
        return true;
      case "f":
        if (ids.length) favorite(ids, !ids.every((id) => grid.flags[grid.ids.indexOf(id)] & FAV));
        return true;
    }
  });

  const from = lower(plan.y, top - size * 2.4 - 200);
  const to = lower(plan.y, top + tall + 500);
  const tiles = [];
  for (let i = from; i < to; i++) {
    const id = grid.ids[i];
    tiles.push(
      <Tile key={id} id={id} i={i} x={plan.x[i]} y={plan.y[i]} w={plan.w[i]} h={plan.h[i]} flags={grid.flags[i]} color={grid.color[i]}
        secs={grid.secs[id]} selected={selected.has(id)} picking={selected.size > 0} cursor={cursor === i} seen={seen === id} wait={fast} onOpen={open} onPick={pick} />,
    );
  }
  const heads = plan.heads.filter((h) => h.y > top - 400 && h.y < top + tall + 400);

  return (
    <div className={`grid-wrap${plain ? " plain" : ""}${long ? " long" : ""}`} style={{ marginTop: -pad, "--pad": `${pad}px` } as React.CSSProperties}>
      <div className="grid-scroll" ref={box} onScroll={onScroll} tabIndex={-1}>
        <div className="grid-in" style={{ height: plan.height + end, width }}>
          {heads.map((h) => (
            <div key={h.from} className="day" style={{ transform: `translate(${h.x}px, ${h.y}px)`, width: h.w }}>
              <button onClick={() => pickDay(h)} title={`Select ${num(h.count)}`}>{h.day === ALSO ? "Also looks like this" : h.day ? day(h.day) : "No date"}</button>
              {h.w > 260 && <small>{h.places}</small>}
            </div>
          ))}
          {tiles}
        </div>
      </div>
      {long && plan.height > tall && <Scrubber heads={plan.heads} height={plan.height + end} tall={tall} top={top} onJump={(y) => box.current && (box.current.scrollTop = y)} />}
    </div>
  );
}

/** Years down the side. Drag to fly through the whole library. */
function Scrubber({ heads, height, tall, top, onJump }: { heads: Head[]; height: number; tall: number; top: number; onJump: (y: number) => void }) {
  const [at, setAt] = useState<number | null>(null);
  const [drag, setDrag] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const ys = useMemo(() => heads.map((h) => h.y), [heads]);
  const years = useMemo(() => {
    const out: { year: string; y: number }[] = [];
    let last = "";
    for (const h of heads) {
      const year = h.day.slice(0, 4) || "?";
      if (year !== last) out.push({ year, y: h.y });
      last = year;
    }
    let prev = -99;
    return out.filter((o) => {
      const px = (o.y / height) * tall;
      if (px - prev < 20 || o.year === "?" || o.year === ALSO) return false;
      prev = px;
      return true;
    });
  }, [heads, height, tall]);
  const share = (e: React.PointerEvent) => {
    const r = ref.current!.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientY - r.top) / r.height));
  };
  const head = heads[Math.max(0, lower(ys, (at ?? 0) * height + 1) - 1)];
  return (
    <div
      className={`scrub${drag ? " drag" : ""}`}
      ref={ref}
      aria-hidden="true"
      onPointerMove={(e) => {
        const s = share(e);
        setAt(s);
        if (drag) onJump(s * (height - tall));
      }}
      onPointerLeave={() => !drag && setAt(null)}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        setDrag(true);
        onJump(share(e) * (height - tall));
      }}
      onPointerUp={() => (setDrag(false), setAt(null))}
      onPointerCancel={() => (setDrag(false), setAt(null))}
    >
      {years.map((y) => <span key={y.year + y.y} style={{ top: `${(y.y / height) * 100}%` }}>{y.year}</span>)}
      <i style={{ top: `${Math.min(99.5, (top / Math.max(1, height - tall)) * 100)}%` }} />
      {at !== null && head && <b style={{ top: `${Math.max(2, Math.min(97, at * 100))}%` }}>{head.day === ALSO ? "Also looks like this" : head.day ? month(head.day) : "No date"}</b>}
    </div>
  );
}
