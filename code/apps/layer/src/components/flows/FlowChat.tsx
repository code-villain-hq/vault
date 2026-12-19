import { useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { CHAT_TASK_ID } from "../../lib/derive";
import { dragGrip, gripMove } from "../../lib/drag";
import { aboutPrompt, askInFlowChat, roomOf, useFlows } from "../../lib/flows";
import { read, write } from "../../lib/persist";
import type { Flow } from "../../lib/types-flows";
import { useStore } from "../../store";
import { PaneView } from "../AcpPane";
import { CloseIcon } from "../icons";
import { PaneExited, useRestart } from "../Restart";
import { ErrorMessage, useFailure } from "../ui";

/**
 * A flow's own chat, on the right of it (FLOW-13): one agent in the flow's
 * room, which asks about its steps, redraws it, and answers questions about
 * it. With no flow, the chat asked for a new one, until it draws it.
 */
export function FlowChat({ flow }: { flow: Flow | undefined }) {
  const drawing = useFlows((s) => s.drawing);
  const setChatShown = useFlows((s) => s.setChatShown);
  const room = drawing ?? flow?.chat ?? null;
  const panes = useStore(
    useShallow((s) =>
      room ? s.panes.filter((p) => p.task_id === CHAT_TASK_ID && roomOf(p.cwd) === room) : [],
    ),
  );
  // The one running, else the last: an exited one says so and offers Resume.
  const pane = panes.find((p) => p.running) ?? panes[panes.length - 1];
  const { restart, restarting } = useRestart(() => {});
  // Its share of the page, dragged as the epic's chat is (EPIC-11).
  const [share, setShare] = useState(() => read<number>("flowChatShare", 0.3));
  const sideRef = useRef<HTMLDivElement>(null);
  const keep = (next: number) => {
    setShare(next);
    write("flowChatShare", next);
  };

  return (
    <>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the flow's chat"
        aria-valuenow={Math.round(share * 100)}
        aria-valuemin={20}
        aria-valuemax={70}
        tabIndex={0}
        className="diff-grip"
        title="Drag to resize"
        onKeyDown={(e) => {
          const by = gripMove(e);
          const width = e.currentTarget.parentElement?.clientWidth;
          if (by === null || !width) return;
          // The side is right of the edge: moving it left widens the side.
          keep(Math.min(0.7, Math.max(0.2, share - by / width)));
        }}
        onMouseDown={(e) => {
          const box = e.currentTarget.parentElement?.getBoundingClientRect();
          if (!box) return;
          let next = share;
          // Only the column's style changes while dragging, and it is kept on the drop.
          dragGrip(
            e,
            (m) => {
              next = Math.min(0.7, Math.max(0.2, (box.right - m.clientX) / box.width));
              if (sideRef.current) sideRef.current.style.flexBasis = `${next * 100}%`;
            },
            () => keep(next),
          );
        }}
      />
      <aside
        className="flow-chat"
        ref={sideRef}
        style={{ flexBasis: `${share * 100}%` }}
        aria-label="Flow chat"
      >
        <div className="flow-chat-head">
          <b>Flow chat</b>
          <span className="flow-muted">
            {drawing ? "drawing a new flow" : flow ? flow.title : ""}
          </span>
          <button
            type="button"
            className="ui-button ui-icon-button"
            aria-label="Hide the flow's chat"
            title="Hide the chat"
            onClick={() => setChatShown(false)}
          >
            <CloseIcon />
          </button>
        </div>
        {pane ? (
          <>
            <PaneExited pane={pane} busy={restarting.has(pane.id)} onResume={restart} />
            <div className="pane-stack">
              <PaneView pane={pane} visible />
            </div>
          </>
        ) : flow ? (
          <Ask flow={flow} />
        ) : (
          <p className="flow-chat-empty flow-muted">
            Ask for a flow on the left: the chat that draws it opens here.
          </p>
        )}
      </aside>
    </>
  );
}

/** The chat before it has started: a question about the flow starts it. */
function Ask({ flow }: { flow: Flow }) {
  const [q, setQ] = useState("");
  const [asking, setAsking] = useState(false);
  const failure = useFailure();
  const ask = async () => {
    if (!q.trim() || asking) return;
    failure.clear();
    setAsking(true);
    try {
      await askInFlowChat(flow.id, aboutPrompt(flow, q));
      setQ("");
    } catch (e) {
      failure.fail(e);
    } finally {
      setAsking(false);
    }
  };
  return (
    <div className="flow-chat-empty">
      <p className="flow-muted">
        Ask about this flow: why a step is there, what a service does with the data, what would
        break. The chat reads the code and stays with this flow.
      </p>
      <textarea
        className="ui-field"
        rows={3}
        value={q}
        placeholder="Why does the token go through Auth twice?"
        aria-label="Ask about this flow"
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            void ask();
          }
        }}
      />
      <button
        type="button"
        className="ui-button ui-button-primary"
        disabled={!q.trim() || asking}
        onClick={() => void ask()}
      >
        {asking ? "Starting…" : "Ask"}
      </button>
      <ErrorMessage>{failure.error}</ErrorMessage>
    </div>
  );
}
