import assert from "node:assert/strict";
import { test } from "node:test";
import type { Grid } from "../src/api.ts";
import { ALSO, GAP, layOut, lower, withAlso } from "../src/layout.ts";

const grid = (days: number[][]): Grid => {
  const ratio = days.flat();
  return { ids: ratio.map((_, i) => i + 1), ratio, days: days.map((d, i) => [`2024-01-${i + 1}`, d.length, ""]) } as unknown as Grid;
};
const random = (n: number, seed: number) => Array.from({ length: n }, () => [133, 75, 178, 100, 56][(seed = (seed * 16807) % 2147483647) % 5]);

test("long days fill every row, at about the wanted size", () => {
  for (let n = 9; n < 120; n += 7) {
    const g = grid([random(n, n)]);
    const p = layOut(g, 1100, 190, true);
    for (let i = 0; i < n; i++) {
      const ends = i === n - 1 || p.y[i + 1] > p.y[i];
      if (ends) assert.ok(Math.abs(p.x[i] + p.w[i] - 1100) < 0.5, `row ending at ${i} of ${n} stops at ${p.x[i] + p.w[i]}`);
      assert.ok(p.h[i] > 190 * 0.55 && p.h[i] < 190 * 1.8, `height ${p.h[i]} in ${n}`);
    }
  }
});

test("nothing overlaps or leaves the page, whatever the days are", () => {
  for (let seed = 1; seed < 60; seed++) {
    const days = random(25, seed).map((r, i) => random(1 + (r * (i + seed)) % 13, seed + i + 1));
    const g = grid(days);
    const width = 500 + seed * 13;
    const p = layOut(g, width, 160, true);
    for (let i = 0; i < g.ids.length; i++) {
      assert.ok(p.x[i] >= 0 && p.x[i] + p.w[i] <= width + 1, `photo ${i} is cut off`);
      assert.ok(p.y[i] + p.h[i] <= p.height + 0.5);
      if (!i) continue;
      assert.ok(p.y[i] >= p.y[i - 1], "rows go down the page, which finding them relies on");
      if (p.y[i] === p.y[i - 1]) assert.ok(p.x[i] >= p.x[i - 1] + p.w[i - 1] + GAP - 0.5);
      else assert.ok(p.y[i] >= p.y[i - 1] + p.h[i - 1] + GAP - 0.5);
    }
  }
});

test("finding a row", () => {
  assert.deepEqual([0, 1, 2, 5, 9].map((v) => lower([1, 2, 2, 5], v)), [0, 0, 1, 3, 4]);
});

test("photos that only look like the words come last, under a heading of their own", () => {
  const fill = (g: Grid): Grid => ({ ...g, src: [], flags: [], color: [], secs: {}, bytes: 5 });
  const more = { ...fill(grid([[100, 75]])), ids: [8, 9] };
  const g = withAlso(fill(grid([[133], [178, 56]])), more);
  assert.deepEqual(g.ids, [1, 2, 3, 8, 9]);
  const p = layOut(g, 300, 190, true);
  const last = p.heads.at(-1)!;
  assert.deepEqual([last.day, last.from, last.count, g.bytes], [ALSO, 3, 2, 10]);
});
