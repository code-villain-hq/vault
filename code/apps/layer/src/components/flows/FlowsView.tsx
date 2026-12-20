import { useEffect, useState } from "react";
import { api } from "../../lib/api";
import { copyAndSay } from "../../lib/clipboard";
import {
  askInFlowChat,
  askPrompt,
  redrawPrompt,
  routeSteps,
  toMermaid,
  useFlows,
} from "../../lib/flows";
import { ago } from "../../lib/time";
import type { Flow } from "../../lib/types-flows";
import { Confirm, ErrorMessage, useFailure } from "../ui";
import { FlowChat } from "./FlowChat";
import { FlowMap } from "./FlowMap";
import { FlowStepPanel } from "./FlowStepPanel";
import { ServiceMap } from "./ServiceMap";
import "./flows.css";

/**
 * Flows (§33): how a request goes through the services, step by step, as
 * an agent read it from the code. A list of the flows drawn on the left,
 * the open one in the middle, and its own chat on the right (FLOW-13); a
 * question at the top asks a new chat to draw one.
 */
export function FlowsView() {
  const flows = useFlows((s) => s.flows);
  const open = useFlows((s) => s.open);
  const show = useFlows((s) => s.show);
  const refresh = useFlows((s) => s.refresh);
  const chatShown = useFlows((s) => s.chatShown);
  const failure = useFailure();

  useEffect(() => {
    refresh().catch(failure.fail);
  }, [refresh, failure.fail]);

  // Until the list is read, the view's frame and its question field show,
  // and nothing claims there are no flows. It returned nothing at all, and
  // a launch's slow read looked like every flow was gone.
  const loading = flows === null;
  const list = flows ?? [];
  const flow = list.find((f) => f.id === open) ?? list[0];

  return (
    <div className="flows">
      <aside className="flows-list" aria-label="Flows">
        <AskField />
        {list.map((f) => (
          <button
            type="button"
            key={f.id}
            className={`flows-item${f.id === flow?.id ? " selected" : ""}`}
            onClick={() => show(f.id)}
          >
            <span className="flows-item-title">{f.title}</span>
            <span className="flow-muted">
              {f.steps.length === 0
                ? `Being drawn · asked ${ago(f.drawn_at)}`
                : f.map
                  ? `Map · ${f.services.length} services · ${f.steps.length} calls · ${ago(f.drawn_at)}`
                  : `${f.services.length} services · ${f.steps.length} steps · ${ago(f.drawn_at)}`}
              {f.stale.length > 0 && <span className="flow-warn"> · {f.stale.length} changed</span>}
            </span>
          </button>
        ))}
      </aside>
      <main className="flows-main">
        {flow ? (
          <OpenFlow key={flow.id} flow={flow} />
        ) : loading ? null : (
          <div className="empty">
            <h2>No flows yet</h2>
            <p>
              Ask how something goes through your services, such as "How does signing in work?", or
              how they hang together, such as "Which backend talks to which?". An agent reads the
              code of your repositories and draws it here: a request step by step, or a map of who
              calls whom.
            </p>
          </div>
        )}
        {failure.error && <ErrorMessage>{failure.error}</ErrorMessage>}
      </main>
      {chatShown && flow && <FlowChat key={flow.id} flow={flow} />}
    </div>
  );
}

/** Asks a new chat to draw a flow, which keeps that chat (FLOW-9, FLOW-13). */
function AskField() {
  const [q, setQ] = useState("");
  const failure = useFailure();
  const ask = () => {
    if (!q.trim()) return;
    failure.clear();
    askInFlowChat(null, askPrompt(q), q.trim())
      .then(() => setQ(""))
      .catch(failure.fail);
  };
  return (
    <div className="flows-ask">
      <input
        className="ui-field"
        value={q}
        placeholder="How does signing in work?"
        aria-label="Ask for a flow"
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && ask()}
      />
      <button
        type="button"
        className="ui-button ui-button-primary"
        disabled={!q.trim()}
        onClick={ask}
      >
        Ask
      </button>
      {failure.error && <ErrorMessage>{failure.error}</ErrorMessage>}
    </div>
  );
}

function OpenFlow({ flow }: { flow: Flow }) {
  const [route, setRoute] = useState(0);
  const [at, setAt] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const refresh = useFlows((s) => s.refresh);
  const chatShown = useFlows((s) => s.chatShown);
  const setChatShown = useFlows((s) => s.setChatShown);
  const failure = useFailure();
  const order = routeSteps(flow, route);
  const shown = Math.min(at, Math.max(0, order.length - 1));

  const go = (d: number) => setAt((a) => Math.max(0, Math.min(order.length - 1, a + d)));

  // ← and → step, unless a field has the keys (FLOW-6).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, select, [contenteditable]")) return;
      if (document.querySelector('[aria-modal="true"]')) return;
      if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        setPlaying(false);
        go(e.key === "ArrowRight" ? 1 : -1);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // Play steps on while the user watches; it stops at the end. A timer the
  // user started and stops, not a poll.
  useEffect(() => {
    if (!playing) return;
    if (shown >= order.length - 1) {
      setPlaying(false);
      return;
    }
    const t = setTimeout(() => setAt((k) => Math.min(order.length - 1, k + 1)), 900);
    return () => clearTimeout(t);
  }, [playing, shown, order.length]);

  const remove = async () => {
    failure.clear();
    try {
      await api.flowDelete(flow.id);
      await refresh();
    } catch (e) {
      failure.fail(e);
    }
  };

  return (
    <div className="flow">
      <header className="flow-head">
        <div>
          <h2>{flow.title}</h2>
          <span className="flow-muted">
            {flow.steps.length === 0
              ? `Asked ${ago(flow.drawn_at)}`
              : `Drawn ${ago(flow.drawn_at)} by ${flow.source}`}
            {flow.question && flow.question !== flow.title && ` · “${flow.question}”`}
          </span>
        </div>
        <div className="flow-actions">
          {flow.stale.length > 0 && (
            <button
              type="button"
              className="ui-button"
              onClick={() => askInFlowChat(flow.id, redrawPrompt(flow)).catch(failure.fail)}
            >
              Redraw
            </button>
          )}
          {order.length > 0 && (
            <button
              type="button"
              className="ui-button"
              title={
                flow.map
                  ? "As a Mermaid flowchart, for a pull request or a doc"
                  : "As a Mermaid sequence diagram, for a pull request or a doc"
              }
              onClick={() => copyAndSay(toMermaid(flow, route), "Mermaid")}
            >
              Copy as Mermaid
            </button>
          )}
          <button type="button" className="ui-button" onClick={() => setDeleting(true)}>
            Delete
          </button>
          <button
            type="button"
            className="ui-button"
            aria-pressed={chatShown}
            title={chatShown ? "Hide this flow's chat" : "Show this flow's chat"}
            onClick={() => setChatShown(!chatShown)}
          >
            Chat
          </button>
        </div>
      </header>

      {flow.steps.length === 0 ? (
        <div className="empty">
          <h2>Being drawn</h2>
          <p>
            The chat on the right reads the code of your repositories and draws it here: a request
            step by step, or a map of who calls whom. It can take a few minutes.
          </p>
        </div>
      ) : flow.map ? (
        <>
          <ServiceMap flow={flow} call={shown} pick={setAt} />
          <div className="map-legend flow-muted" aria-hidden="true">
            <span className="via-http">HTTP</span>
            <span className="via-grpc">gRPC</span>
            <span className="via-queue">queue</span>
            <span className="via-db">database</span>
            <span className="via-other">other</span>
            <span>
              Call {shown + 1} of {order.length} · ← → for the next
            </span>
          </div>
          <FlowStepPanel flow={flow} order={order} at={shown} />
        </>
      ) : (
        <Drawn
          flow={flow}
          order={order}
          shown={shown}
          route={route}
          playing={playing}
          setAt={setAt}
          setRoute={setRoute}
          setPlaying={setPlaying}
          go={go}
        />
      )}
      {failure.error && <ErrorMessage>{failure.error}</ErrorMessage>}

      {deleting && (
        <Confirm
          title={`Delete “${flow.title}”?`}
          body="Its notes and its chat go with it. An agent can draw it again from the code."
          confirmLabel="Delete flow"
          busyLabel="Deleting…"
          onConfirm={remove}
          onCancel={() => setDeleting(false)}
        />
      )}
    </div>
  );
}

/** A drawn flow: its controls, map, step marks and the step's panel. */
function Drawn({
  flow,
  order,
  shown,
  route,
  playing,
  setAt,
  setRoute,
  setPlaying,
  go,
}: {
  flow: Flow;
  order: number[];
  shown: number;
  route: number;
  playing: boolean;
  setAt: (at: number) => void;
  setRoute: (route: number) => void;
  setPlaying: (playing: boolean) => void;
  go: (by: number) => void;
}) {
  return (
    <>
      <div className="flow-controls">
        <button type="button" className="ui-button" aria-label="Step back" onClick={() => go(-1)}>
          ←
        </button>
        <button
          type="button"
          className="ui-button"
          onClick={() => {
            if (!playing && shown >= order.length - 1) setAt(0);
            setPlaying(!playing);
          }}
        >
          {playing ? "Pause" : "Play"}
        </button>
        <button type="button" className="ui-button" aria-label="Step on" onClick={() => go(1)}>
          →
        </button>
        <span className="flow-muted">
          Step {shown + 1} of {order.length}
        </span>
        {flow.routes.length > 1 && (
          <select
            className="ui-field flow-route"
            aria-label="Route"
            value={route}
            onChange={(e) => {
              setRoute(Number(e.target.value));
              setAt(0);
              setPlaying(false);
            }}
          >
            {flow.routes.map((r, i) => (
              <option key={r} value={i}>
                {r}
              </option>
            ))}
          </select>
        )}
      </div>

      <FlowMap
        flow={flow}
        order={order}
        at={shown}
        pick={(k) => {
          setPlaying(false);
          setAt(k);
        }}
      />

      <div className="flow-ticks">
        {order.map((i, k) => (
          <button
            type="button"
            key={i}
            title={flow.steps[i].title}
            aria-label={`Step ${k + 1}: ${flow.steps[i].title}`}
            className={`flow-tick${k < shown ? " done" : ""}${k === shown ? " current" : ""}${flow.stale.includes(i) && k !== shown ? " stale" : ""}`}
            onClick={() => {
              setPlaying(false);
              setAt(k);
            }}
          />
        ))}
      </div>

      {order.length > 0 && <FlowStepPanel flow={flow} order={order} at={shown} />}
    </>
  );
}
