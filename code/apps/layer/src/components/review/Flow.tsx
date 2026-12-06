import { useEffect, useId, useRef, useState } from "react";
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
  const box = useRef<HTMLDivElement>(null);
  const [failed, setFailed] = useState(false);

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
        const { svg } = await m.render(id, source);
        if (!gone && box.current) box.current.innerHTML = svg;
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

  if (failed) {
    return (
      <div className="rv-flow">
        <p className="rv-flow-note">The reviewer's diagram could not be drawn. As it wrote it:</p>
        <pre className="rv-flow-text">{source}</pre>
      </div>
    );
  }
  return <div className="rv-flow" ref={box} aria-label="How the change flows" role="img" />;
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
