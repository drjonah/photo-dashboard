// Where every photo of a pile goes. The whole pile is laid out at once, so scrolling can jump
// anywhere, and only what is on screen is drawn.
import type { Grid } from "./api";

export const GAP = 4;
const HEAD = 38;
const BETWEEN = 18;

export type Head = { x: number; y: number; w: number; day: string; places: string; from: number; count: number };
export type Layout = { x: Float64Array; y: Float64Array; w: Float32Array; h: Float32Array; heads: Head[]; height: number };

/** Stands in for the day of photos that only look like what was searched for. */
export const ALSO = "also";

/** One grid after another, with a heading of its own. */
export const withAlso = (a: Grid, b: Grid): Grid => ({
  ids: [...a.ids, ...b.ids],
  src: [...a.src, ...b.src],
  ratio: [...a.ratio, ...b.ratio],
  flags: [...a.flags, ...b.flags],
  color: [...a.color, ...b.color],
  secs: { ...a.secs, ...b.secs },
  days: [...a.days, [ALSO, b.ids.length, ""]],
  bytes: a.bytes + b.bytes,
});

/** A day too short for a whole row, waiting for others to share one with. */
type Short = { day: string; places: string; from: number; count: number; ratios: number };

/** How much taller than asked a shared row may get to reach the edge. */
const STRETCH = 1.5;
/** Room for the date above a day with one narrow photo. */
const NARROW = 150;

/** Rows that fill the width, as close to the wanted height as they can be. Short days share one. */
export function layOut(grid: Grid, width: number, target: number, byDay: boolean): Layout {
  const n = grid.ids.length;
  const out: Layout = { x: new Float64Array(n), y: new Float64Array(n), w: new Float32Array(n), h: new Float32Array(n), heads: [], height: 0 };
  if (!n || width < 50) return out;
  const head = byDay ? HEAD : 0;
  const ratio = (i: number) => grid.ratio[i] / 100;
  let y = 0;

  const row = (from: number, to: number, left: number, top: number, h: number) => {
    for (let i = from; i < to; i++) {
      const w = ratio(i) * h;
      out.x[i] = left;
      out.y[i] = top;
      out.w[i] = w;
      out.h[i] = h;
      left += w + GAP;
    }
  };

  let shelf: Short[] = [];
  const wide = (s: Short, h: number) => Math.max(s.ratios * h + (s.count - 1) * GAP, byDay ? NARROW : 0);
  const taken = (days: Short[], h: number) => days.reduce((sum, s) => sum + wide(s, h), (days.length - 1) * BETWEEN);
  const closeShelf = () => {
    if (!shelf.length) return;
    const ratios = shelf.reduce((sum, s) => sum + s.ratios, 0);
    const gaps = shelf.reduce((sum, s) => sum + (s.count - 1) * GAP, (shelf.length - 1) * BETWEEN);
    const full = (width - gaps) / ratios;
    const h = full <= target * STRETCH && taken(shelf, full) < width + 1 ? full : target;
    let left = 0;
    for (const s of shelf) {
      const w = wide(s, h);
      if (byDay) out.heads.push({ x: left, y, w, day: s.day, places: s.places, from: s.from, count: s.count });
      row(s.from, s.from + s.count, left, y + head, h);
      left += w + BETWEEN;
    }
    y += head + h + BETWEEN;
    shelf = [];
  };

  const days: [string, number, string][] = byDay ? grid.days : [["", n, ""]];
  let from = 0;
  for (const [day, count, places] of days) {
    let ratios = 0;
    for (let i = from; i < from + count; i++) ratios += ratio(i);
    const short = { day, places, from, count, ratios };
    const rows = (ratios * target + (count - 1) * GAP) / width;
    if (rows <= 1) {
      if (shelf.length && taken([...shelf, short], target) > width) closeShelf();
      shelf.push(short);
    } else {
      closeShelf();
      if (byDay) out.heads.push({ x: 0, y, w: width, day, places, from, count });
      y += head;
      // One row more or one less: whichever keeps the photos nearer the wanted size.
      const less = Math.floor(rows);
      const k = Math.min(count, rows * rows < less * (less + 1) ? less : less + 1);
      let start = from;
      let sum = 0;
      let sofar = 0;
      for (let r = 1, i = from; i < from + count; i++) {
        sum += ratio(i);
        sofar += ratio(i);
        const last = i === from + count - 1;
        // End the row where its share of the day is reached, to the nearest photo.
        if (last || (r < k && sofar + ratio(i + 1) / 2 >= (ratios * r) / k)) {
          const h = Math.min((width - (i - start) * GAP) / sum, target * 2);
          row(start, i + 1, 0, y, h);
          y += h + GAP;
          start = i + 1;
          sum = 0;
          r++;
        }
      }
      y += BETWEEN - GAP;
    }
    from += count;
  }
  closeShelf();
  out.height = y - BETWEEN;
  return out;
}

/** First index whose value is at least `v`. `a` goes up. */
export function lower(a: ArrayLike<number>, v: number): number {
  let lo = 0;
  let hi = a.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (a[mid] < v) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}
