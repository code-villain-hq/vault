/**
 * The Flows map's geometry and camera (FLOW-5), pure so it can be tested:
 * services are lanes side by side, steps go down in the order of the route.
 */

export const LANE = 128;
export const GAP = 10;
export const STEP = 40;
/** Where the first step sits; the service names are in a band above the map. */
export const TOP = 36;
export const MIN_K = 0.4;
export const MAX_K = 4;
/** How far past its content the map may be pulled. */
const MARGIN = 80;

export interface Cam {
  x: number;
  y: number;
  k: number;
}

/**
 * How wide each lane is: the lanes share the view's width, so a flow with a
 * few services fills the window, but never narrower than `LANE`; a flow with
 * many services is wider than the view and fits zoomed out.
 */
export function laneWidth(services: number, viewW: number) {
  const n = Math.max(1, services);
  return Math.max(LANE, Math.floor((viewW - GAP * (n + 1)) / n));
}

export const laneX = (service: number, lane = LANE) => GAP + service * (lane + GAP);
export const laneMid = (service: number, lane = LANE) => laneX(service, lane) + lane / 2;

/** The map's own size for `services` lanes and `steps` steps on the route. */
export function contentSize(services: number, steps: number, viewH: number, lane = LANE) {
  return {
    w: Math.max(1, services) * (lane + GAP) + GAP,
    h: Math.max(viewH, TOP + 30 + steps * STEP),
  };
}

/** Keeps the map in view, give or take the margin, at any zoom. */
export function clamp(
  c: Cam,
  view: { w: number; h: number },
  content: { w: number; h: number },
): Cam {
  const w = content.w * c.k;
  const h = content.h * c.k;
  const minX = Math.min(0, view.w - w) - MARGIN;
  const maxX = Math.max(0, view.w - w) + MARGIN;
  const minY = Math.min(0, view.h - h) - MARGIN;
  const maxY = Math.max(0, view.h - h) + MARGIN;
  return {
    k: c.k,
    x: Math.min(maxX, Math.max(minX, c.x)),
    y: Math.min(maxY, Math.max(minY, c.y)),
  };
}

/** Zooms by `factor` keeping the point (px, py) of the view where it is. */
export function zoomAt(c: Cam, factor: number, px: number, py: number): Cam {
  const k = Math.max(MIN_K, Math.min(MAX_K, c.k * factor));
  const r = k / c.k;
  return { k, x: px - (px - c.x) * r, y: py - (py - c.y) * r };
}

/** The whole map in the view, at most at 100%, centred across. */
export function fit(view: { w: number; h: number }, content: { w: number; h: number }): Cam {
  const k = Math.max(MIN_K, Math.min(1, view.w / content.w));
  return { k, x: Math.max(0, (view.w - content.w * k) / 2), y: 0 };
}

/**
 * Where the camera goes so the point (x, y) of the map is in view, or null
 * when it already is. It moves only along an axis where the map is larger
 * than the view: a long flow scrolls even at 100%, so Play keeps the step
 * it is on in sight; a map that fits that way never moves.
 */
export function follow(
  c: Cam,
  view: { w: number; h: number },
  content: { w: number; h: number },
  x: number,
  y: number,
): Cam | null {
  const pad = 90;
  const sx = x * c.k + c.x;
  const sy = y * c.k + c.y;
  const outX = content.w * c.k > view.w && (sx < pad || sx > view.w - pad);
  const outY = content.h * c.k > view.h && (sy < pad || sy > view.h - pad);
  if (!outX && !outY) return null;
  // Centred, but never past the map's own edge: the first step of a long
  // flow centred left an empty band over the lanes, the margin `clamp`
  // allows for a drag.
  const within = (v: number, viewSize: number, size: number) =>
    Math.min(0, Math.max(viewSize - size * c.k, v));
  const to = {
    k: c.k,
    x: outX ? within(view.w / 2 - x * c.k, view.w, content.w) : c.x,
    y: outY ? within(view.h / 2 - y * c.k, view.h, content.h) : c.y,
  };
  return to.x === c.x && to.y === c.y ? null : to;
}

/** The link from one step to the next: down, across, down. */
export function linkPath(a: { x: number; y: number }, b: { x: number; y: number }): string {
  const m = (a.y + b.y) / 2;
  return `M${a.x} ${a.y} C${a.x} ${m} ${b.x} ${m} ${b.x} ${b.y}`;
}

/** The point at `u` (0–1) along `linkPath(a, b)`, for the moving packet. */
export function along(a: { x: number; y: number }, b: { x: number; y: number }, u: number) {
  const m = (a.y + b.y) / 2;
  const q = 1 - u;
  return {
    x: q * q * q * a.x + 3 * q * q * u * a.x + 3 * q * u * u * b.x + u * u * u * b.x,
    y: q * q * q * a.y + 3 * q * q * u * m + 3 * q * u * u * m + u * u * u * b.y,
  };
}
