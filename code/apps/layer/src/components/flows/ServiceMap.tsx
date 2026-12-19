import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Flow } from "../../lib/types-flows";
import { type Cam, clamp } from "./camera";
import { BOX_H, BOX_W, callPath, fitBoth, layout } from "./layout";

const MIN_K = 0.2;
const MAX_K = 3;

function zoomAt(c: Cam, factor: number, px: number, py: number): Cam {
  const k = Math.max(MIN_K, Math.min(MAX_K, c.k * factor));
  const r = k / c.k;
  return { k, x: px - (px - c.x) * r, y: py - (py - c.y) * r };
}

/**
 * A map (FLOW-14): services as boxes, each call an arrow from caller to
 * what it reaches, drawn by how (`via`). Clicking a service keeps only its
 * calls lit; clicking a call opens it below. Drag, scroll, pinch or ⌘ +
 * scroll move the camera, written straight onto the `<g>` as in `FlowMap`,
 * so a drag never re-renders the map.
 */
export function ServiceMap({
  flow,
  call,
  pick,
}: {
  flow: Flow;
  /** The open call, by index into `flow.steps`. */
  call: number;
  pick: (call: number) => void;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const svg = useRef<SVGSVGElement>(null);
  const layer = useRef<SVGGElement>(null);
  const zoomLabel = useRef<HTMLSpanElement>(null);
  const cam = useRef<Cam>({ x: 0, y: 0, k: 1 });
  const viewRef = useRef({ w: 700, h: 400 });
  const anim = useRef(0);
  const moved = useRef(false);
  const [size, setSize] = useState({ w: 700, h: 400 });
  const [focus, setFocus] = useState(-1);
  const [dragging, setDragging] = useState(false);

  const { boxes, w, h } = layout(flow);
  const content = { w, h };
  const contentRef = useRef(content);
  contentRef.current = content;

  const apply = useCallback(() => {
    cam.current = clamp(cam.current, viewRef.current, contentRef.current);
    const c = cam.current;
    layer.current?.setAttribute("transform", `translate(${c.x} ${c.y}) scale(${c.k})`);
    if (zoomLabel.current) zoomLabel.current.textContent = `${Math.round(c.k * 100)}%`;
  }, []);

  const animateTo = useCallback(
    (to: Cam) => {
      cancelAnimationFrame(anim.current);
      const from = { ...cam.current };
      const t0 = performance.now();
      const frame = (t: number) => {
        const u = 1 - (1 - Math.min(1, (t - t0) / 380)) ** 3;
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

  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const measure = () => {
      viewRef.current = { w: Math.max(320, el.clientWidth), h: Math.max(300, el.clientHeight) };
      setSize(viewRef.current);
      apply();
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [apply]);

  // A new map, or one drawn again, starts whole in the view.
  const fitKey = `${flow.id}:${flow.drawn_at}:${size.w}x${size.h}`;
  useLayoutEffect(() => {
    cam.current = fitBoth(viewRef.current, contentRef.current);
    apply();
  }, [fitKey, apply]);

  // Not passive, so the page itself doesn't scroll under the map.
  useEffect(() => {
    const el = svg.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      cancelAnimationFrame(anim.current);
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

  const drag = useRef<{ id: number; x: number; y: number; cx: number; cy: number } | null>(null);
  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    cancelAnimationFrame(anim.current);
    moved.current = false;
    drag.current = {
      id: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      cx: cam.current.x,
      cy: cam.current.y,
    };
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    // A click that wobbles a little is still a click on a box or a call.
    if (!moved.current && Math.hypot(dx, dy) < 4) return;
    if (!moved.current) {
      moved.current = true;
      svg.current?.setPointerCapture(d.id);
      setDragging(true);
    }
    cam.current = { ...cam.current, x: d.cx + dx, y: d.cy + dy };
    apply();
  };
  const endDrag = () => {
    if (!drag.current) return;
    drag.current = null;
    setDragging(false);
    setTimeout(() => (moved.current = false), 0);
  };
  const zoomBy = (f: number) =>
    animateTo(zoomAt(cam.current, f, viewRef.current.w / 2, viewRef.current.h / 2));

  // Calls between the same two boxes are moved apart, so each can be clicked.
  const seen = new Map<string, number>();
  const bends = flow.steps.map((s) => {
    const key = [s.service, s.to ?? -1].sort((a, b) => a - b).join("-");
    const k = seen.get(key) ?? 0;
    seen.set(key, k + 1);
    return k === 0 ? 0 : (k % 2 ? 1 : -1) * Math.ceil(k / 2) * 14;
  });
  const stale = new Set(flow.stale);
  const lit = (from: number, to: number | undefined) => focus < 0 || from === focus || to === focus;
  const open = flow.steps[call];

  return (
    <div ref={wrap} className={`flow-map service-map${dragging ? " dragging" : ""}`}>
      <svg
        ref={svg}
        width={size.w}
        height={size.h}
        role="img"
        aria-label={`${flow.title}: the services as boxes and their calls as arrows`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={(e) => {
          // A click on the map itself, not a box or a call, lights every call.
          if (!moved.current && !(e.target as Element).closest(".map-box, .map-call")) setFocus(-1);
          endDrag();
        }}
        onPointerCancel={endDrag}
        onLostPointerCapture={endDrag}
        onDoubleClick={(e) => {
          if ((e.target as Element).closest(".map-box, .map-call")) return;
          const b = svg.current?.getBoundingClientRect();
          if (b) animateTo(zoomAt(cam.current, 1.8, e.clientX - b.left, e.clientY - b.top));
        }}
      >
        <defs>
          {["", "-on"].map((v) => (
            <marker
              key={v}
              id={`map-arrow${v}`}
              viewBox="0 0 10 10"
              refX="9"
              refY="5"
              markerWidth="7"
              markerHeight="7"
              orient="auto-start-reverse"
            >
              <path d="M0 0L10 5L0 10z" className={`map-arrow${v}`} />
            </marker>
          ))}
        </defs>
        <g ref={layer}>
          {flow.steps.map((s, i) => {
            if (s.to == null || !boxes[s.service] || !boxes[s.to]) return null;
            const { d } = callPath(boxes[s.service], boxes[s.to], bends[i]);
            const on = i === call;
            const cls = [
              "map-call",
              `via-${s.via ?? "other"}`,
              on && "on",
              stale.has(i) && "stale",
              !on && !lit(s.service, s.to) && "faded",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <g
                // A map has one call per caller, callee and means (FLOW-14).
                key={`${s.service}>${s.to}>${s.via}`}
                className={cls}
                role="button"
                tabIndex={-1}
                aria-label={`${s.title}, by ${s.via ?? "other"}`}
                onClick={() => !moved.current && pick(i)}
              >
                <path className="map-hit" d={d} />
                <path className="map-line" d={d} markerEnd={`url(#map-arrow${on ? "-on" : ""})`} />
              </g>
            );
          })}
          {flow.services.map((s, k) => {
            const b = boxes[k];
            if (!b) return null;
            const touches = open && (open.service === k || open.to === k);
            const cls = [
              "map-box",
              `kind-${s.kind}`,
              focus === k && "focus",
              touches && "on",
              focus >= 0 &&
                focus !== k &&
                !flow.steps.some(
                  (c) => (c.service === focus && c.to === k) || (c.to === focus && c.service === k),
                ) &&
                "faded",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <g
                key={s.name}
                className={cls}
                role="button"
                tabIndex={-1}
                aria-label={`${s.name}: show only its calls`}
                onClick={() => !moved.current && setFocus(focus === k ? -1 : k)}
              >
                <rect x={b.x} y={b.y} width={BOX_W} height={BOX_H} rx={8} />
                <text className="map-name" x={b.x + BOX_W / 2} y={b.y + 20} textAnchor="middle">
                  {short(s.name, 22)}
                </text>
                <text className="map-sub" x={b.x + BOX_W / 2} y={b.y + 35} textAnchor="middle">
                  {short(s.repo ?? s.kind, 26)}
                </text>
              </g>
            );
          })}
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
          onClick={() => animateTo(fitBoth(viewRef.current, content))}
        >
          Fit
        </button>
      </div>
      <div className="flow-hint">
        {focus >= 0
          ? `Only ${flow.services[focus]?.name}'s calls · click it again for all`
          : "Click a service for only its calls, a line for what it is · drag, scroll and pinch to move"}
      </div>
    </div>
  );
}

function short(text: string, max: number) {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}
