import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Modal } from "../ui";
import { useUiPrefs } from "../useUiPrefs";
import "./flow.css";

type Mermaid = typeof import("mermaid").default;
let loading: Promise<Mermaid> | null = null;

/** Mermaid is large: loaded the first time a review has a diagram to draw. */
function mermaid(): Promise<Mermaid> {
  loading ??= import("mermaid").then((m) => m.default);
  return loading;
}

/** The theme's colours as Mermaid's, read from the page as it is drawn now. */
function colours() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return {
    background: v("--bg"),
    primaryColor: v("--surface"),
    primaryTextColor: v("--fg"),
    primaryBorderColor: v("--line"),
    lineColor: v("--muted"),
    textColor: v("--fg"),
    actorBkg: v("--surface"),
    actorBorder: v("--line"),
    actorTextColor: v("--fg"),
    actorLineColor: v("--line"),
    signalColor: v("--muted"),
    signalTextColor: v("--fg"),
    noteBkgColor: v("--panel"),
    noteBorderColor: v("--line"),
    noteTextColor: v("--muted"),
    activationBkgColor: v("--hover"),
    activationBorderColor: v("--line"),
    fontFamily: v("--font-reading") || "inherit",
  };
}

/** Which theme the page is drawn in; changes as Settings or the Mac switch it. */
function useDrawnTheme(): string {
  const [theme, setTheme] = useState(() => document.documentElement.dataset.theme ?? "");
  useEffect(() => {
    const seen = new MutationObserver(() => setTheme(document.documentElement.dataset.theme ?? ""));
    seen.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => seen.disconnect();
  }, []);
  return theme;
}

/**
 * How the change flows (REVW-27), as the reviewer drew it in Mermaid, in the
 * theme's colours. The reviewer's text is someone else's: Mermaid's strict
 * mode strips scripts and links from it. One it cannot draw shows as text.
 */
export function Flow({ source }: { source: string }) {
  const id = `rv-flow-${useId().replace(/[^\w-]/g, "")}`;
  const theme = useDrawnTheme();
  const [svg, setSvg] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [large, setLarge] = useState(false);
  const open = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let gone = false;
    setFailed(false);
    void mermaid()
      .then(async (m) => {
        m.initialize({
          startOnLoad: false,
          securityLevel: "strict",
          theme: "base",
          themeVariables: colours(),
          sequence: { useMaxWidth: true, mirrorActors: false },
        });
        const drawn = await m.render(id, source);
        if (!gone) setSvg(drawn.svg);
      })
      .catch(() => {
        // Mermaid leaves its error drawing in the page under the id.
        document.getElementById(`d${id}`)?.remove();
        if (!gone) setFailed(true);
      });
    return () => {
      gone = true;
    };
  }, [id, source, theme]);

  // Mermaid's strict mode has stripped scripts and links from it.
  useLayoutEffect(() => {
    if (open.current) open.current.innerHTML = svg ?? "";
  }, [svg]);

  if (failed) {
    return (
      <div className="rv-flow">
        <p className="rv-flow-note">The reviewer's diagram could not be drawn. As it wrote it:</p>
        <pre className="rv-flow-text">{source}</pre>
      </div>
    );
  }
  return (
    <>
      <button
        ref={open}
        type="button"
        className="rv-flow rv-flow-open"
        aria-label="How the change flows. Open it large"
        title="Open large"
        disabled={!svg}
        onClick={() => setLarge(true)}
      />
      {large && svg && <LargeFlow svg={svg} onClose={() => setLarge(false)} />}
    </>
  );
}

const STEPS = [0.25, 0.33, 0.5, 0.67, 0.8, 1, 1.25, 1.5, 2, 2.5, 3, 4];

/**
 * The diagram over the window, to read and zoom (REVW-27): − and + or ⌘ and
 * the wheel or a pinch zoom, the wheel or a drag moves it, Fit shows it whole.
 */
function LargeFlow({ svg, onClose }: { svg: string; onClose: () => void }) {
  const view = useRef<HTMLDivElement>(null);
  const size = useRef({ width: 0, height: 0 });
  const [zoom, setZoom] = useState<number | null>(null);

  const fit = useCallback(() => {
    const box = view.current;
    const { width, height } = size.current;
    if (!box || !width || !height) return 1;
    return Math.min(4, (box.clientWidth - 32) / width, (box.clientHeight - 32) / height);
  }, []);

  // The drawing's own size, from its viewBox: Mermaid sizes it to its box.
  useLayoutEffect(() => {
    if (!view.current) return;
    view.current.innerHTML = svg;
    const drawing = view.current.querySelector("svg");
    const vb = drawing?.viewBox.baseVal;
    if (!drawing || !vb) return;
    size.current = { width: vb.width, height: vb.height };
    drawing.removeAttribute("width");
    drawing.removeAttribute("height");
    drawing.style.maxWidth = "none";
    setZoom(fit());
  }, [svg, fit]);

  useLayoutEffect(() => {
    const drawing = view.current?.querySelector("svg");
    if (!drawing || zoom === null) return;
    drawing.style.width = `${size.current.width * zoom}px`;
    drawing.style.height = `${size.current.height * zoom}px`;
  }, [zoom]);

  const step = useCallback((by: 1 | -1) => {
    setZoom((z) => {
      const now = z ?? 1;
      const next =
        by > 0
          ? STEPS.find((s) => s > now + 0.001)
          : [...STEPS].reverse().find((s) => s < now - 0.001);
      return next ?? now;
    });
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "+" || e.key === "=") step(1);
      else if (e.key === "-") step(-1);
      else if (e.key === "0") setZoom(fit());
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [step, fit]);

  // ⌘ or Ctrl with the wheel, and a trackpad pinch (which WebKit sends as
  // the wheel with Ctrl), zoom; passive: false, so the page does not zoom.
  useEffect(() => {
    const box = view.current;
    if (!box) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      setZoom((z) => Math.min(4, Math.max(0.25, (z ?? 1) * Math.exp(-e.deltaY / 200))));
    };
    box.addEventListener("wheel", onWheel, { passive: false });
    return () => box.removeEventListener("wheel", onWheel);
  }, []);

  const drag = useRef<{ x: number; y: number; left: number; top: number } | null>(null);
  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const box = view.current;
    if (!box || e.button !== 0) return;
    drag.current = { x: e.clientX, y: e.clientY, left: box.scrollLeft, top: box.scrollTop };
    box.setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const box = view.current;
    const from = drag.current;
    if (!box || !from) return;
    box.scrollLeft = from.left - (e.clientX - from.x);
    box.scrollTop = from.top - (e.clientY - from.y);
  };
  const onPointerUp = () => {
    drag.current = null;
  };

  return (
    <Modal
      title="How it flows"
      className="rv-flow-large"
      onClose={onClose}
      toolbar={
        <div className="rv-flow-zoom">
          <button
            type="button"
            className="btn"
            onClick={() => step(-1)}
            title="Smaller (−)"
            aria-label="Smaller"
          >
            −
          </button>
          <span className="rv-flow-zoom-at">
            {zoom === null ? "" : `${Math.round(zoom * 100)}%`}
          </span>
          <button
            type="button"
            className="btn"
            onClick={() => step(1)}
            title="Larger (+)"
            aria-label="Larger"
          >
            +
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => setZoom(fit())}
            title="Show it whole (0)"
          >
            Fit
          </button>
          <span className="rv-flow-zoom-hint">⌘ and scroll or pinch to zoom, drag to move</span>
        </div>
      }
    >
      <div
        ref={view}
        className="rv-flow-view"
        role="img"
        aria-label="How the change flows"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      />
    </Modal>
  );
}

/**
 * Draw a diagram (REVW-27), beside Review: remembered in the app's prefs, so
 * the reviews after a push follow it too.
 */
export function DrawDiagram({ disabled }: { disabled: boolean }) {
  const { ui, saveUi, failedUnder } = useUiPrefs<"diagram">();
  if (!ui) return null;
  return (
    <>
      <label
        className="rv-diagram-toggle"
        title="The reviewer also draws how the change flows, here and in the pull request"
      >
        <input
          type="checkbox"
          style={{ width: "auto" }}
          checked={ui.review_diagram}
          disabled={disabled}
          onChange={(e) => void saveUi({ review_diagram: e.target.checked }, "diagram")}
        />
        Draw a diagram
      </label>
      {failedUnder("diagram")}
    </>
  );
}
