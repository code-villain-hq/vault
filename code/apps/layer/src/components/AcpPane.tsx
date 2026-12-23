import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type ReactNode,
} from "react";
import { suggestedCommands } from "../lib/acpCommands";
import { foldRuns, layerSaid } from "../lib/acpEntries";
import {
  heldConversation,
  heldDraft,
  onDraftOffered,
  holdConversation,
  holdDraft,
  pruneConversations,
} from "../lib/acpPool";
import { onAcpUpdate } from "../lib/acpUpdates";
import { replied } from "../lib/answering";
import { api } from "../lib/api";
import { appendAttachmentPaths, useChatDrop } from "../lib/chatDrop";
import type { IssueKeys } from "../lib/issue-keys";
import { pastedImages, Reading, type PastedImage } from "../lib/pastedImage";
import type { AcpEntry, AcpView, PaneInfo } from "../lib/types";
import { useStore } from "../store";
import { SentImages } from "./AcpSentImages";
import { Thought, Tool, ToolRun } from "./AcpTool";
import { useIssueKeys } from "./IssueKeyLink";
import { Markdown } from "./Markdown";
import { TerminalPane } from "./Terminal";
import { ErrorMessage, useFailure } from "./ui";

/** How many entries a conversation draws until asked for more. */
const DRAWN_AT_FIRST = 200;

/* oxlint-disable react/no-array-index-key -- what an agent sent, in order: its plan's steps and pasted images have no ids */

/**
 * Where a pane is shown: a conversation for an agent over ACP (§20), its
 * terminal otherwise. Memoised: the store keeps a pane's object until it
 * changes, so one agent's activity redraws its own pane and not the others.
 */
export const PaneView = memo(function PaneView({
  pane,
  visible,
  head,
  ask,
}: {
  pane: PaneInfo;
  visible: boolean;
  /** Above the conversation, scrolled with it: the Henchman's title and counts (HEN-5). */
  head?: ReactNode;
  /** The message box's hint while it takes a message. */
  ask?: string;
}) {
  return pane.acp ? (
    // Keyed: what it holds is seeded from the pools for one pane.
    <AcpPane key={pane.id} pane={pane} visible={visible} head={head} ask={ask} />
  ) : (
    <TerminalPane pane={pane} visible={visible} />
  );
});

/**
 * An agent over ACP, drawn as its conversation rather than a terminal: what
 * it said, the tools it ran with their diffs, its plan, and its permission
 * questions as buttons (ACP-5). Told of changes while on screen and caught up
 * when it comes back (ACP-7), as a terminal is.
 */
function AcpPane({
  pane,
  visible,
  head,
  ask,
}: {
  pane: PaneInfo;
  visible: boolean;
  head?: ReactNode;
  ask?: string;
}) {
  const appActive = useStore((s) => s.appActive);
  // What is sent, answered or set here fails under the message box, just
  // above it for a question answered in the log (NOTE-6).
  const failure = useFailure();
  const fail = failure.fail;
  const dropFailure = useFailure();
  const keys = useIssueKeys();
  const shown = visible && appActive;

  // Started from what the pane held when last on screen (`acpPool.ts`), so
  // coming back draws at once and asks only for what changed since.
  const [view, setView] = useState<AcpView | null>(() => heldConversation(pane.id).view);
  const [entries, setEntries] = useState<AcpEntry[]>(() => heldConversation(pane.id).entries);
  // A pane keeps up to 2000 entries, and drawing them all made every update
  // slow: only the latest are drawn, and the button shows more.
  const [drawn, setDrawn] = useState(DRAWN_AT_FIRST);
  const items = useMemo(() => foldRuns(entries.slice(-drawn)), [entries, drawn]);
  const pulling = useRef(false);
  const again = useRef(false);

  /** What changed since the last look. One at a time; a telling meanwhile asks once more. */
  const pull = useCallback(async () => {
    if (pulling.current) {
      again.current = true;
      return;
    }
    pulling.current = true;
    try {
      do {
        again.current = false;
        const v = await api.acpView(pane.id, heldConversation(pane.id).rev);
        const held = holdConversation(pane.id, v);
        setEntries(held.entries);
        setView(held.view);
      } while (again.current);
    } catch {
      // Closed under us: the pane list drops it next.
    } finally {
      pulling.current = false;
    }
  }, [pane.id]);

  useEffect(() => {
    if (!shown) return;
    // Not throttled here: the backend gathers a burst into one event
    // (`UPDATE_GATHER`), and a pull already running takes the next one in.
    // Throttling to animation frames stopped pulls while the window was
    // hidden, where WebKit runs none.
    const off = onAcpUpdate(pane.id, () => void pull());
    void pull();
    return () => {
      off();
      void api.ptyDetach(pane.id).catch(() => {});
    };
  }, [pane.id, shown, pull]);

  // Held at the bottom while it is there; left alone once scrolled up to read.
  const scroller = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  }, [entries, shown]);

  // Kept in `acpPool.ts` too, so leaving the pane and coming back finds
  // what was typed (ACP-21).
  const [draft, setDraft] = useState(() => heldDraft(pane.id).text);
  const [images, setImages] = useState<PastedImage[]>(() => heldDraft(pane.id).images);
  const reading = useRef(new Reading());
  useEffect(() => holdDraft(pane.id, { text: draft, images }), [pane.id, draft, images]);
  // Put here unsent by the Review tab, to finish before sending (REVW-21).
  useEffect(() => onDraftOffered(pane.id, setDraft), [pane.id]);
  const over = !pane.running || (view?.exited ?? false);
  const { dragging, setDragging, saving, savingRef, drop } = useChatDrop(
    pane.id,
    over,
    (paths) => setDraft((now) => appendAttachmentPaths(now, paths)),
    dropFailure.fail,
    dropFailure.clear,
  );
  const send = async () => {
    if (savingRef.current) return;
    const text = draft.trim();
    const shown = images;
    setDraft("");
    // An image pasted a moment ago may still be reading; it goes with these words.
    const late = await reading.current.rest();
    const sent = [...shown, ...late.filter((i) => !shown.includes(i))];
    if (!text && sent.length === 0) return;
    setImages((now) => now.filter((i) => !sent.includes(i)));
    atBottom.current = true;
    failure.clear();
    try {
      await api.acpPrompt(
        pane.id,
        text,
        sent.map(({ mimeType, data }) => ({ mimeType, data })),
      );
      if (!text.startsWith("/")) replied(pane.id);
    } catch (e) {
      setDraft((now) => text + (now ? `\n${now}` : ""));
      setImages((now) => [...sent, ...now]);
      fail(e);
    }
  };
  const paste = (e: ClipboardEvent) => {
    const files = pastedImages(e.clipboardData);
    if (files.length === 0) return;
    // Not the link that came with it (ACP-16).
    e.preventDefault();
    failure.clear();
    if (!view?.images) {
      fail(`${view?.agent ?? "This agent"} doesn't take images.`);
      return;
    }
    void reading.current
      .start(files)
      .then((read) => setImages((now) => [...now, ...read]))
      .catch(fail);
  };
  const attempt = (work: () => Promise<unknown>) => {
    failure.clear();
    void work().catch(fail);
  };
  const stop = () => attempt(() => api.acpCancel(pane.id));
  const answer = (entry: number, option: string) =>
    attempt(() => api.acpAnswer(pane.id, entry, option));
  const set = (setting: string, value: string) =>
    attempt(() => api.acpSet(pane.id, setting, value));

  const busy = view?.busy ?? false;
  const commands = suggestedCommands(view?.commands ?? [], draft);

  return (
    // oxlint-disable-next-line jsx-a11y/no-static-element-interactions -- not a control: it hears Esc from anything in the pane
    <div
      className={`acp${visible ? "" : " hidden"}`}
      onKeyDown={(e) => {
        // Esc stops the turn, as it does in a terminal (ACP-6).
        if (e.key === "Escape" && busy) {
          e.preventDefault();
          stop();
        }
      }}
    >
      <div
        className="acp-log"
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        <div className="acp-col">
          {head}
          {entries.length === 0 && (
            <div className="acp-empty">
              <div className="acp-empty-title">{pane.title}</div>
              <div>{view?.ready ? "Ask it anything. Type / for its commands." : "Starting…"}</div>
            </div>
          )}
          {entries.length > drawn && (
            <button className="ui-button" onClick={() => setDrawn((n) => n + DRAWN_AT_FIRST)}>
              Show earlier ({entries.length - drawn})
            </button>
          )}
          {items.map((item) =>
            item.kind === "run" ? (
              <ToolRun key={item.key} run={item} />
            ) : (
              <Entry key={item.entry.index} entry={item.entry} keys={keys} onAnswer={answer} />
            ),
          )}
          {busy && (
            <div className="acp-working">
              <span className="dot live" /> Working · Esc to stop
            </div>
          )}
        </div>
      </div>

      <div className="acp-compose">
        <div className="acp-col">
          {commands.length > 0 && (
            <div className="acp-commands">
              {commands.map((c) => (
                <button
                  key={c.name}
                  className="acp-command"
                  onClick={() => setDraft(`/${c.name} `)}
                >
                  <span className="mono">/{c.name}</span>{" "}
                  <span className="muted">{c.hint ?? c.description}</span>
                </button>
              ))}
            </div>
          )}
          <div
            className={`ui-field acp-box${dragging ? " acp-box-dragging" : ""}`}
            onDragOver={(e) => {
              if (!over && e.dataTransfer.types.includes("Files")) {
                e.preventDefault();
                setDragging(true);
              }
            }}
            onDragLeave={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
            }}
            onDrop={drop}
          >
            {images.length > 0 && (
              <div className="acp-images">
                {images.map((img, i) => (
                  <div key={i} className="acp-image">
                    <img src={img.url} alt={`Pasted ${i + 1}`} />
                    <button
                      className="acp-image-remove"
                      title="Remove"
                      aria-label={`Remove pasted image ${i + 1}`}
                      onClick={() => setImages((now) => now.filter((_, j) => j !== i))}
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            )}
            <textarea
              className="ui-field"
              rows={3}
              value={draft}
              disabled={over}
              placeholder={
                over
                  ? "The agent has exited."
                  : busy
                    ? "Sent when this turn ends…"
                    : (ask ?? "Message the agent · Enter to send, Shift-Enter for a new line")
              }
              onChange={(e) => setDraft(e.target.value)}
              onPaste={paste}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void send();
                }
              }}
            />
            <div className="acp-bar">
              {(view?.settings ?? []).map((s) => (
                <label
                  key={s.id}
                  className="acp-setting"
                  title={s.options.find((o) => o.value === s.current)?.description ?? s.name}
                >
                  <span>{s.name}</span>
                  <select
                    className="ui-field"
                    value={s.current}
                    disabled={over}
                    onChange={(e) => set(s.id, e.target.value)}
                  >
                    {s.options.map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.name}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
              <span className="spacer" />
              {view?.usage && (
                <span className="muted" title="Context used, of the model's window">
                  {kilo(view.usage.used)} / {kilo(view.usage.size)}
                  {view.usage.cost ? ` · ${view.usage.cost}` : ""}
                </span>
              )}
              {view?.agent && <span className="muted">{view.agent}</span>}
              {busy ? (
                <button className="ui-button" onClick={stop}>
                  Stop
                </button>
              ) : (
                <button
                  className={`ui-button${over || (!draft.trim() && images.length === 0) ? "" : " ui-button-primary"}`}
                  disabled={over || saving || (!draft.trim() && images.length === 0)}
                  onClick={() => void send()}
                >
                  Send
                </button>
              )}
            </div>
          </div>
          <ErrorMessage>{failure.error}</ErrorMessage>
          <ErrorMessage>{dropFailure.error}</ErrorMessage>
        </div>
      </div>
    </div>
  );
}

// A pane that has left the list has been closed, and what it held goes with
// it, as its terminal would (`Terminal.tsx`).
const unsubscribe = useStore.subscribe((s, prev) => {
  if (s.panes !== prev.panes) pruneConversations(s.panes.map((p) => p.id));
});
import.meta.hot?.dispose(unsubscribe);

function kilo(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1000)}k` : String(n);
}

/** One entry. Redrawn only when it changed: a reply streams in token by token. */
const Entry = memo(
  function Entry({
    entry,
    keys,
    onAnswer,
  }: {
    entry: AcpEntry;
    /** Which ticket keys are links (ACP-18). */
    keys: IssueKeys;
    onAnswer: (entry: number, option: string) => void;
  }) {
    switch (entry.kind) {
      case "user": {
        // Layer's own notes, folded to their first line (ACP-19).
        const layer = layerSaid(entry.text);
        if (layer) {
          const head = (
            <>
              <span className="acp-layer-tag">{layer.tag ? `Layer · ${layer.tag}` : "Layer"}</span>
              {layer.first}
            </>
          );
          return layer.rest ? (
            <details className="acp-layer">
              <summary>{head}</summary>
              <div>{layer.rest}</div>
            </details>
          ) : (
            <div className="acp-layer">{head}</div>
          );
        }
        return (
          <div className={`acp-user${entry.dropped ? " dropped" : ""}`}>
            {entry.images.length > 0 && <SentImages images={entry.images} />}
            {entry.text.trim() && <div className="acp-user-text">{entry.text}</div>}
            {entry.queued && <div className="muted">Waiting for the turn before it to end</div>}
            {entry.dropped && <div className="muted">Not sent: the turn before it was stopped</div>}
          </div>
        );
      }
      case "agent":
        return (
          <div className="acp-agent">
            <Markdown text={entry.text} keys={keys} />
          </div>
        );
      case "thought":
        return <Thought text={entry.text} />;
      case "tool":
        return <Tool entry={entry} />;
      case "plan":
        return (
          <div className="acp-plan">
            <div className="acp-label">Plan</div>
            {entry.steps.map((s, i) => (
              <div key={i} className={`acp-step ${s.status}`}>
                <span className="mark">
                  {s.status === "completed" ? "✓" : s.status === "in_progress" ? "◐" : "○"}
                </span>
                {s.content}
              </div>
            ))}
          </div>
        );
      case "question": {
        const chosen = entry.options.find((o) => o.id === entry.answer);
        return (
          <div className={`acp-question${entry.answer ? " answered" : ""}`}>
            <div className="acp-label">Allow {entry.title}?</div>
            {entry.answer ? (
              <div className="muted">
                → {chosen?.name ?? (entry.answer === "cancelled" ? "Stopped" : entry.answer)}
              </div>
            ) : (
              <div className="row">
                {entry.options.map((o) => (
                  <button
                    key={o.id}
                    className={`ui-button${o.kind === "allow_once" ? " ui-button-primary" : o.kind.startsWith("reject") ? " ui-button-danger" : ""}`}
                    onClick={() => onAnswer(entry.index, o.id)}
                  >
                    {o.name}
                  </button>
                ))}
              </div>
            )}
          </div>
        );
      }
      case "note":
        return <div className={`acp-note${entry.error ? " error" : ""}`}>{entry.text}</div>;
    }
  },
  (a, b) => a.entry === b.entry && a.keys === b.keys,
);
