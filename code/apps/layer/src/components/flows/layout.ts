/**
 * A map's geometry (FLOW-14), pure so it can be tested: services in rows,
 * callers above what they call, each call a curve from one box to another.
 */

import type { Flow } from "../../lib/types-flows";

export const BOX_W = 168;
export const BOX_H = 46;
const COL_GAP = 36;
const ROW_GAP = 70;
const PAD = 24;

export interface Box {
  x: number;
  y: number;
  row: number;
}

/**
 * Each service's row: how few calls it is from a service nothing calls, so
 * a service many call (sign-in, a database) sits under its first caller
 * rather than at the bottom, and a line rarely skips a row through a box.
 * A cycle with no way in starts from its first service.
 */
export function rows(services: number, calls: [number, number][]): number[] {
  const out = Array.from<number>({ length: services }).fill(-1);
  const called = Array.from<boolean>({ length: services }).fill(false);
  const next: number[][] = Array.from({ length: services }, () => []);
  for (const [a, b] of calls) {
    if (a === b) continue;
    next[a].push(b);
    called[b] = true;
  }
  const walk = (from: number[]) => {
    let q = from.filter((s) => out[s] < 0);
    for (const s of q) out[s] = 0;
    while (q.length) {
      const more: number[] = [];
      for (const s of q)
        for (const t of next[s])
          if (out[t] < 0) {
            out[t] = out[s] + 1;
            more.push(t);
          }
      q = more;
    }
  };
  walk([...Array(services).keys()].filter((s) => !called[s]));
  for (let s = 0; s < services; s++) if (out[s] < 0) walk([s]);
  return out;
}

/**
 * Where each service's box sits. In a row, a box sits under the middle of
 * what calls it, a few passes over, so lines cross less; the rows are
 * centred on one another.
 */
export function layout(flow: Pick<Flow, "services" | "steps">): {
  boxes: Box[];
  w: number;
  h: number;
} {
  const n = flow.services.length;
  const calls = flow.steps
    .filter((s) => s.to != null)
    .map((s) => [s.service, s.to as number] as [number, number]);
  const row = rows(n, calls);
  const depth = Math.max(0, ...row);
  const inRow: number[][] = Array.from({ length: depth + 1 }, () => []);
  for (let s = 0; s < n; s++) inRow[row[s]].push(s);
  const place = Array.from<number>({ length: n }).fill(0);
  const orderRow = (r: number[]) => r.forEach((s, i) => (place[s] = i));
  inRow.forEach(orderRow);
  const near = (s: number) =>
    calls.filter(([a, b]) => a === s || b === s).map(([a, b]) => (a === s ? b : a));
  for (let pass = 0; pass < 4; pass++) {
    for (const r of pass % 2 ? [...inRow].reverse() : inRow) {
      const at = (s: number) => {
        const others = near(s);
        return others.length ? others.reduce((t, o) => t + place[o], 0) / others.length : place[s];
      };
      const key = new Map(r.map((s) => [s, at(s)]));
      r.sort((a, b) => (key.get(a) ?? 0) - (key.get(b) ?? 0) || a - b);
      orderRow(r);
    }
  }
  const widest = Math.max(1, ...inRow.map((r) => r.length));
  const w = PAD * 2 + widest * BOX_W + (widest - 1) * COL_GAP;
  const boxes: Box[] = [];
  inRow.forEach((r, k) => {
    const rowW = r.length * BOX_W + (r.length - 1) * COL_GAP;
    const left = (w - rowW) / 2;
    r.forEach((s, i) => {
      boxes[s] = { x: left + i * (BOX_W + COL_GAP), y: PAD + k * (BOX_H + ROW_GAP), row: k };
    });
  });
  return { boxes, w, h: PAD * 2 + (depth + 1) * BOX_H + depth * ROW_GAP };
}

/**
 * The curve of a call from box `a` to box `b`. Down a row it leaves the
 * bottom and enters the top; in the same row it bows below them; back up it
 * goes round the side. `bend` moves a call off another between the same two
 * boxes (the way back, or another means).
 */
export function callPath(a: Box, b: Box, bend = 0): { d: string; mid: { x: number; y: number } } {
  const ax = a.x + BOX_W / 2 + bend;
  const bx = b.x + BOX_W / 2 + bend;
  if (b.row > a.row) {
    const y1 = a.y + BOX_H;
    const y2 = b.y;
    const c = (y2 - y1) / 2;
    return {
      d: `M${ax} ${y1} C${ax} ${y1 + c} ${bx} ${y2 - c} ${bx} ${y2}`,
      mid: { x: (ax + bx) / 2, y: (y1 + y2) / 2 },
    };
  }
  if (b.row === a.row) {
    const y = a.y + BOX_H;
    const dip = 30 + Math.abs(bx - ax) * 0.12 + Math.abs(bend);
    return {
      d: `M${ax} ${y} C${ax} ${y + dip} ${bx} ${y + dip} ${bx} ${y}`,
      mid: { x: (ax + bx) / 2, y: y + dip * 0.75 },
    };
  }
  // Up: out of the side facing it, into the other's bottom.
  const right = b.x >= a.x;
  const sx = right ? a.x + BOX_W : a.x;
  const sy = a.y + BOX_H / 2 + bend / 3;
  const ey = b.y + BOX_H;
  const out = right ? 60 : -60;
  return {
    d: `M${sx} ${sy} C${sx + out} ${sy} ${bx} ${ey + 60} ${bx} ${ey}`,
    mid: { x: (sx + bx) / 2, y: (sy + ey) / 2 },
  };
}

/** The whole map in the view, at most at 100%, centred both ways. */
export function fitBoth(view: { w: number; h: number }, content: { w: number; h: number }) {
  // The hint and the zoom buttons take the last 40px.
  const h = Math.max(1, view.h - 40);
  const k = Math.max(0.2, Math.min(1, view.w / content.w, h / content.h));
  return {
    k,
    x: (view.w - content.w * k) / 2,
    y: Math.max(0, (h - content.h * k) / 2),
  };
}
