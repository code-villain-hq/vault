import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Flow } from "../../lib/types-flows";
import {
  along,
  type Cam,
  clamp,
  contentSize,
  fit,
  follow,
  laneMid,
  laneWidth,
  laneX,
  linkPath,
  STEP,
  TOP,
  zoomAt,
} from "./camera";

/** The map is as tall as its steps, between these; a longer flow scrolls in it. */
const MIN_H = 320;
/** `.flow-heads`' height, over the map. */
const HEADS_H = 50;

/**
 * The map (FLOW-5): services as lanes, the route's steps down them, linked
 * by curves. Drag, two-finger scroll, pinch or ⌘ + wheel, double-click and
 * the buttons move the camera; the camera is written straight onto the
 * `<g>`, not through React, so a drag never re-renders the map.
 */
export function FlowMap({
  flow,
  order,
  at,
  pick,
}: {
  flow: Flow;
  /** The route's steps, by index into `flow.steps`. */
  order: number[];
  /** Which of `order` is the current step. */
  at: number;
  pick: (at: number) => void;
}) {
  const svg = useRef<SVGSVGElement>(null);
  const layer = useRef<SVGGElement>(null);
  const zoomLabel = useRef<HTMLSpanElement>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const cam = useRef<Cam>({ x: 0, y: 0, k: 1 });
  const viewW = useRef(700);
  const anim = useRef(0);
  const glide = useRef(0);
  const moved = useRef(false);
  const [width, setWidth] = useState(700);
  const [height, setHeight] = useState(MIN_H);
  const [hover, setHover] = useState(-1);
  const [dragging, setDragging] = useState(false);
  const [packet, setPacket] = useState<{ x: number; y: number; label: string } | null>(null);

  const viewH = height;
  const viewHRef = useRef(viewH);
  viewHRef.current = viewH;
  const lane = laneWidth(flow.services.length, width);
  const content = contentSize(flow.services.length, order.length, viewH, lane);
  const pos = order.map((i, k) => ({ x: laneMid(flow.steps[i].service, lane), y: TOP + k * STEP }));
  const view = useCallback(() => ({ w: viewW.current, h: viewHRef.current }), []);
  const contentRef = useRef(content);
  contentRef.current = content;

  const laneRef = useRef(lane);
  laneRef.current = lane;
  const heads = useRef<(HTMLDivElement | null)[]>([]);

  const apply = useCallback(() => {
    cam.current = clamp(cam.current, view(), contentRef.current);
    const c = cam.current;
    layer.current?.setAttribute("transform", `translate(${c.x} ${c.y}) scale(${c.k})`);
    // The service names stay pinned at the top, over their lanes, however
    // far the map is zoomed or moved down: without them a step deep in a
    // long flow belongs to a column you can no longer name.
    const l = laneRef.current;
    heads.current.forEach((el, k) => {
      if (!el) return;
      // A lane half off the view keeps its name over the half you see.
      const from = Math.max(0, laneX(k, l) * c.k + c.x);
      const to = Math.min(viewW.current, (laneX(k, l) + l) * c.k + c.x);
      el.style.left = `${from}px`;
      el.style.width = `${Math.max(0, to - from)}px`;
      el.style.visibility = to - from > 24 ? "visible" : "hidden";
    });
    if (zoomLabel.current) zoomLabel.current.textContent = `${Math.round(c.k * 100)}%`;
  }, [view]);

  const animateTo = useCallback(
    (to: Cam) => {
      cancelAnimationFrame(anim.current);
      const from = { ...cam.current };
      const t0 = performance.now();
      const frame = (t: number) => {
        const u = 1 - (1 - Math.min(1, (t - t0) / 420)) ** 3;
        cam.current = {
          x: from.x + (to.x - from.x) * u,
          y: from.y + (to.y - from.y) * u,
          k: from.k + (to.k - from.k) * u,
        };
        apply();
        if (u < 1) anim.current = requestAnimationFrame(frame);
      };
      anim.current = requestAnimationFrame(frame);
    },
    [apply],
  );

  // The view is as wide and as tall as the window gives it, under the
  // service names: its own coordinates are pixels, so a drag moves the map
  // exactly under the pointer. The step below takes only what it needs.
  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const measure = () => {
      viewW.current = Math.max(320, el.clientWidth);
      viewHRef.current = Math.max(MIN_H, el.clientHeight - HEADS_H);
      setWidth(viewW.current);
      setHeight(viewHRef.current);
      apply();
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [apply]);

  // A new flow or route starts fitted.
  const fitKey = `${flow.id}:${order.join(",")}`;
  useLayoutEffect(() => {
    cam.current = fit(view(), contentRef.current);
    apply();
  }, [fitKey, apply, view]);

  // The lanes widen with the window; unless you zoomed in, it stays fitted.
  useLayoutEffect(() => {
    if (cam.current.k <= 1) cam.current = fit(view(), contentRef.current);
    apply();
  }, [width, apply, view]);

  // The camera keeps the current step in view, zoomed in or on a flow
  // taller than the map.
  const current = pos[at];
  useEffect(() => {
    if (!current) return;
    const to = follow(cam.current, view(), contentRef.current, current.x, current.y);
    if (to) animateTo(clamp(to, view(), contentRef.current));
  }, [at, current?.x, current?.y, animateTo, view]); // eslint-disable-line react-hooks/exhaustive-deps

  // The data moves along the link when stepping forward by one (FLOW-6).
  const last = useRef(at);
  useEffect(() => {
    const prev = last.current;
    last.current = at;
    if (at !== prev + 1 || at < 1 || !pos[at - 1] || !pos[at]) return;
    const a = pos[at - 1];
    const b = pos[at];
    const data = flow.steps[order[at]].data;
    const label = data.length ? data[0] + (data.length > 1 ? ` +${data.length - 1}` : "") : "";
    if (!label) return;
    let raf = 0;
    const t0 = performance.now();
    const frame = (t: number) => {
      const v = Math.min(1, (t - t0) / 600);
      const u = v < 0.5 ? 2 * v * v : 1 - (-2 * v + 2) ** 2 / 2;
      if (v < 1) {
        setPacket({ ...along(a, b, u), label });
        raf = requestAnimationFrame(frame);
      } else setPacket(null);
    };
    raf = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(raf);
      setPacket(null);
    };
  }, [at]); // eslint-disable-line react-hooks/exhaustive-deps

  // Wheel: pan, or zoom with a pinch (ctrlKey) or ⌘. Not passive, so the
  // page itself doesn't scroll under the map.
  useEffect(() => {
    const el = svg.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      cancelAnimationFrame(anim.current);
      cancelAnimationFrame(glide.current);
      const b = el.getBoundingClientRect();
      if (e.ctrlKey || e.metaKey) {
        const f = Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.002));
        cam.current = zoomAt(cam.current, f, e.clientX - b.left, e.clientY - b.top);
      } else {
        cam.current = { ...cam.current, x: cam.current.x - e.deltaX, y: cam.current.y - e.deltaY };
      }
      apply();
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [apply]);

  const drag = useRef<{
    id: number;
    x: number;
    y: number;
    cx: number;
    cy: number;
    lx: number;
    ly: number;
    lt: number;
    vx: number;
    vy: number;
  } | null>(null);

  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    cancelAnimationFrame(anim.current);
    cancelAnimationFrame(glide.current);
    moved.current = false;
    const c = cam.current;
    drag.current = {
      id: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      cx: c.x,
      cy: c.y,
      lx: e.clientX,
      ly: e.clientY,
      lt: performance.now(),
      vx: 0,
      vy: 0,
    };
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    // A click that wobbles a little is still a click on a step.
    if (!moved.current && Math.hypot(dx, dy) < 4) return;
    if (!moved.current) {
      moved.current = true;
      svg.current?.setPointerCapture(d.id);
      setDragging(true);
      setHover(-1);
    }
    cam.current = { ...cam.current, x: d.cx + dx, y: d.cy + dy };
    const now = performance.now();
    const dt = Math.max(1, now - d.lt);
    d.vx = 0.8 * ((e.clientX - d.lx) / dt) + 0.2 * d.vx;
    d.vy = 0.8 * ((e.clientY - d.ly) / dt) + 0.2 * d.vy;
    d.lx = e.clientX;
    d.ly = e.clientY;
    d.lt = now;
    apply();
  };
  const endDrag = () => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    setDragging(false);
    if (moved.current) {
      // It glides on a little and slows down, as a page scrolled by hand.
      let vx = d.vx * 16;
      let vy = d.vy * 16;
      const frame = () => {
        vx *= 0.92;
        vy *= 0.92;
        cam.current = { ...cam.current, x: cam.current.x + vx, y: cam.current.y + vy };
        apply();
        if (Math.hypot(vx, vy) > 0.3) glide.current = requestAnimationFrame(frame);
      };
      if (Math.hypot(vx, vy) > 1) glide.current = requestAnimationFrame(frame);
    }
    setTimeout(() => (moved.current = false), 0);
  };
  const onDoubleClick = (e: React.MouseEvent) => {
    if ((e.target as Element).closest(".flow-step")) return;
    const b = svg.current?.getBoundingClientRect();
    if (!b) return;
    animateTo(zoomAt(cam.current, 1.8, e.clientX - b.left, e.clientY - b.top));
  };
  const zoomBy = (f: number) => animateTo(zoomAt(cam.current, f, viewW.current / 2, viewH / 2));

  const stale = new Set(flow.stale);
  const notes = new Set(flow.notes.map((n) => n.step));
  const currentService = flow.steps[order[at]]?.service;
  const lastLane = flow.services.length - 1;

  return (
    <div ref={wrap} className={`flow-map${dragging ? " dragging" : ""}`}>
      <div className="flow-heads" aria-hidden="true">
        {flow.services.map((s, k) => (
          <div
            key={s.name}
            ref={(el) => {
              heads.current[k] = el;
            }}
            className={`flow-head-lane${k === currentService ? " on" : ""}`}
          >
            <span className="flow-head-name">{s.name}</span>
            <span className="flow-head-sub">{s.repo ?? s.kind}</span>
          </div>
        ))}
      </div>
      <svg
        ref={svg}
        width={width}
        height={viewH}
        role="img"
        aria-label={`${flow.title}: the services as lanes and the steps down them`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onLostPointerCapture={endDrag}
        onDoubleClick={onDoubleClick}
      >
        <g ref={layer}>
          {flow.services.map((s, k) => (
            <g key={s.name}>
              <rect
                className={`flow-lane${k === currentService ? " on" : ""}${k === hover ? " hover" : ""}`}
                x={laneX(k, lane)}
                y={6}
                width={lane}
                height={content.h - 12}
                rx={10}
                onPointerEnter={() => !dragging && setHover(k)}
                onPointerLeave={() => setHover(-1)}
              />
            </g>
          ))}
          {pos.slice(1).map((b, k) => (
            <path
              key={`${order[k]}-${order[k + 1]}`}
              className={`flow-link${k < at ? " done" : ""}${k === at - 1 ? " last" : ""}`}
              d={linkPath(pos[k], b)}
            />
          ))}
          {order.map((i, k) => {
            const step = flow.steps[i];
            const p = pos[k];
            const right = step.service < lastLane || lastLane === 0;
            const cls = [
              "flow-step",
              k < at && "done",
              k === at && "current",
              stale.has(i) && "stale",
              hover >= 0 && step.service !== hover && "faded",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <g
                key={i}
                className={cls}
                role="button"
                tabIndex={-1}
                aria-label={step.title}
                onClick={() => !moved.current && pick(k)}
              >
                <circle className="flow-hit" cx={p.x} cy={p.y} r={14} />
                {step.end && <circle className={`flow-end ${step.end}`} cx={p.x} cy={p.y} r={11} />}
                <circle className="flow-dot" cx={p.x} cy={p.y} r={k === at ? 8 : 5.5} />
                <text
                  className="flow-label"
                  x={p.x + (right ? 14 : -14)}
                  y={p.y + 4}
                  textAnchor={right ? "start" : "end"}
                >
                  {step.title}
                  {notes.has(i) ? " ·" : ""}
                </text>
              </g>
            );
          })}
          {packet && (
            <g className="flow-packet" transform={`translate(${packet.x} ${packet.y})`}>
              <rect
                x={-Math.min(110, 24 + packet.label.length * 7) / 2}
                y={-10}
                width={Math.min(110, 24 + packet.label.length * 7)}
                height={20}
                rx={10}
              />
              <text x={0} y={4} textAnchor="middle">
                {packet.label}
              </text>
            </g>
          )}
        </g>
      </svg>
      <div className="flow-zoom">
        <span ref={zoomLabel} className="flow-zoom-label" />
        <button
          type="button"
          className="ui-button"
          aria-label="Zoom in"
          onClick={() => zoomBy(1.4)}
        >
          +
        </button>
        <button
          type="button"
          className="ui-button"
          aria-label="Zoom out"
          onClick={() => zoomBy(1 / 1.4)}
        >
          −
        </button>
        <button
          type="button"
          className="ui-button"
          onClick={() => animateTo(clamp(fit(view(), content), view(), content))}
        >
          Fit
        </button>
      </div>
      <div className="flow-hint">
        Drag or scroll to move, pinch or ⌘ + scroll to zoom, double-click to zoom in, ← → to step
      </div>
    </div>
  );
}
