// Where every photo of a pile goes. The whole pile is laid out at once, so scrolling can jump
// anywhere, and only what is on screen is drawn.
import type { Grid } from "./api";

export const GAP = 4;
const HEAD = 42;
const BETWEEN = 22;

export type Head = { x: number; y: number; w: number; day: string; places: string; from: number; count: number };
export type Layout = { x: Float64Array; y: Float64Array; w: Float32Array; h: Float32Array; heads: Head[]; height: number };

/** Rows of even height that fill the width. Days sit side by side when they are short. */
export function layOut(grid: Grid, width: number, target: number, byDay: boolean): Layout {
  const n = grid.ids.length;
  const out: Layout = { x: new Float64Array(n), y: new Float64Array(n), w: new Float32Array(n), h: new Float32Array(n), heads: [], height: 0 };
  if (!n || width < 50) return out;
  const ratio = (i: number) => grid.ratio[i] / 100;
  let y = 0; // top of the current shelf
  let x = 0; // how much of it is taken; 0 means it is empty

  const row = (from: number, to: number, left: number, top: number, h: number) => {
    for (let i = from; i < to; i++) {
      out.x[i] = left;
      out.y[i] = top;
      out.w[i] = ratio(i) * h;
      out.h[i] = h;
      left += ratio(i) * h + GAP;
    }
  };

  const days: [string, number, string][] = byDay ? grid.days : [["", n, ""]];
  let from = 0;
  for (const [day, count, places] of days) {
    const head = byDay ? HEAD : 0;
    let natural = -GAP;
    for (let i = from; i < from + count; i++) natural += ratio(i) * target + GAP;
    if (natural <= width) {
      const need = Math.max(natural, byDay ? 150 : 0);
      if (x > 0 && x + BETWEEN + need > width) {
        y += head + target + BETWEEN;
        x = 0;
      }
      const left = x > 0 ? x + BETWEEN : 0;
      if (byDay) out.heads.push({ x: left, y, w: need, day, places, from, count });
      row(from, from + count, left, y + head, target);
      x = left + need;
    } else {
      if (x > 0) {
        y += head + target + BETWEEN;
        x = 0;
      }
      if (byDay) out.heads.push({ x: 0, y, w: width, day, places, from, count });
      let top = y + head;
      let start = from;
      let sum = 0;
      for (let i = from; i < from + count; i++) {
        sum += ratio(i);
        const gaps = (i - start) * GAP;
        if (sum * target + gaps >= width) {
          const h = (width - gaps) / sum;
          row(start, i + 1, 0, top, h);
          top += h + GAP;
          start = i + 1;
          sum = 0;
        }
      }
      if (start < from + count) {
        row(start, from + count, 0, top, target);
        top += target + GAP;
      }
      y = top - GAP + BETWEEN;
    }
    from += count;
  }
  out.height = x > 0 ? y + (byDay ? HEAD : 0) + target : y - BETWEEN;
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
