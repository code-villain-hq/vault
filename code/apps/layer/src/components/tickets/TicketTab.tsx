import { openUrl } from "@tauri-apps/plugin-opener";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, failureText } from "../../lib/api";
import type { JiraTransition, TaskView } from "../../lib/types";
import type { JiraPerson, TicketDetail } from "../../lib/types-ticket";
import { useStore } from "../../store";
import { Ago } from "../Ago";
import { Markdown } from "../Markdown";
import { ContextMenu, Floating } from "../menu";
import { ErrorMessage, Modal, useFailure } from "../ui";
import { statusClass } from "./status";
import "./ticket-tab.css";

type At = { x: number; y: number };

const below = (e: { currentTarget: HTMLElement }): At => {
  const r = e.currentTarget.getBoundingClientRect();
  return { x: r.left, y: r.bottom + 4 };
};

/**
 * Any Jira ticket listed in Layer with no task of its own, read whole with
 * its workflow, over the list (EPIC-14): an epic's tickets were only keys and
 * summaries, and reading one meant the browser.
 */
export function TicketReader({ ticketKey, onClose }: { ticketKey: string; onClose: () => void }) {
  return (
    <Modal title={ticketKey} wide tall onClose={onClose}>
      <TicketTab ticketKey={ticketKey} />
    </Modal>
  );
}

/**
 * A task's Jira ticket, read whole, with its workflow (TKT-25, TKT-26): so
 * the ticket is read and moved where the work is, not in the browser.
 * Under a task's header it does not repeat the task's title; read with no
 * task (`TicketReader`), it heads with the ticket's summary.
 */
export function TicketTab({ task, ticketKey }: { task?: TaskView; ticketKey: string }) {
  const refreshIssues = useStore((s) => s.refreshIssues);
  const [detail, setDetail] = useState<TicketDetail | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [transitions, setTransitions] = useState<JiraTransition[]>([]);
  // Each control's failure shows under it (behaviour.md, "Errors").
  const workflow = useFailure();
  const [busy, setBusy] = useState(false);
  const [statusAt, setStatusAt] = useState<At | null>(null);
  const [assignAt, setAssignAt] = useState<At | null>(null);

  const load = useCallback(async () => {
    try {
      const d = await api.jiraTicket(ticketKey);
      setDetail(d);
      setLoadError(null);
    } catch (e) {
      setLoadError(failureText(e));
    }
  }, [ticketKey]);

  useEffect(() => {
    setDetail(null);
    setLoadError(null);
    void load();
  }, [load]);

  // Asked again whenever the status changes: which moves Jira offers
  // depends on where the ticket is now.
  const status = detail?.status;
  useEffect(() => {
    let current = true;
    setTransitions([]);
    if (status == null) return;
    api
      .jiraTransitions(ticketKey)
      .then((t) => current && setTransitions(t))
      .catch(() => current && setTransitions([]));
    return () => {
      current = false;
    };
  }, [ticketKey, status]);

  /** One change to the ticket: its failure under the chips, its success read back from Jira. */
  async function change(run: () => Promise<void>) {
    setBusy(true);
    workflow.clear();
    try {
      await run();
      await load();
      // The header's status pill (TKT-10) follows.
      void refreshIssues({ quiet: true });
    } catch (e) {
      workflow.fail(e);
    } finally {
      setBusy(false);
    }
  }

  if (loadError)
    return (
      <div className="ticket-tab">
        <ErrorMessage>{`Couldn't read ${ticketKey}. ${loadError}`}</ErrorMessage>
      </div>
    );
  // Content appears when it is ready, with no spinner (behaviour.md).
  if (!detail) return <div className="ticket-tab" />;

  const mine = detail.assignee?.account_id === detail.me;
  const start = transitions.find((t) => t.to_category === "indeterminate");
  const assignMe = () => change(() => api.jiraAssign(ticketKey, detail.me));
  const move = (t: JiraTransition) => change(() => api.jiraTransition(ticketKey, t.id));
  // Lead with the one action this state needs, or none (principles 1).
  const lead = !detail.assignee
    ? { text: "Nobody has this ticket yet.", primary: "Assign to me", run: assignMe }
    : mine && detail.status_category === "new" && start
      ? { text: "It's yours and not started.", primary: "Start progress", run: () => move(start) }
      : null;

  const name = task && (task.details?.display_name ?? task.name);

  return (
    <div className="ticket-tab">
      {!name?.includes(detail.summary) && <h2 className="ticket-tab-title">{detail.summary}</h2>}
      <div className="chips ticket-tab-chips">
        <button
          className={`ui-status status-pill ${statusClass(detail.status_category)}`}
          disabled={busy || transitions.length === 0}
          title={transitions.length ? "Move this ticket" : "Jira offers no move from here"}
          onClick={(e) => setStatusAt(below(e))}
        >
          {detail.status}
          {transitions.length > 0 && " ▾"}
        </button>
        {detail.issue_type && <span className="ui-chip">{detail.issue_type}</span>}
        {detail.priority && <span className="ui-chip">{detail.priority}</span>}
        <button
          className="ui-chip ticket-tab-chip-button"
          disabled={busy}
          title="Give this ticket to someone"
          onClick={(e) => setAssignAt(below(e))}
        >
          {mine ? "You" : (detail.assignee?.name ?? "Unassigned")} ▾
        </button>
        {detail.epic_key && <span className="ui-chip">epic {detail.epic_key}</span>}
      </div>
      <ErrorMessage>{workflow.error}</ErrorMessage>

      {lead && (
        <div className="ticket-tab-lead">
          <p>{lead.text}</p>
          <button
            className="ui-button ui-button-primary"
            disabled={busy}
            onClick={() => void lead.run()}
          >
            {lead.primary}
          </button>
          {!detail.assignee && detail.status_category === "new" && start && (
            <button className="ui-button" disabled={busy} onClick={() => void move(start)}>
              Start progress
            </button>
          )}
        </div>
      )}

      {detail.description.trim() ? (
        <Markdown text={detail.description} />
      ) : (
        <p className="ticket-tab-hint">This ticket has no description.</p>
      )}

      <h3 className="ticket-tab-section">
        {detail.comments.length === 0
          ? "No comments yet."
          : `Comments · ${detail.comments.length + detail.comments_more}`}
      </h3>
      {detail.comments.map((c) => (
        <div key={c.id} className="ticket-tab-comment">
          <div className="ticket-tab-who">
            <b>{c.author}</b>
            {c.created && (
              <span title={new Date(c.created).toLocaleString()}>
                <Ago since={c.created} everyMs={60_000} />
              </span>
            )}
          </div>
          <Markdown text={c.body} />
        </div>
      ))}
      {detail.comments_more > 0 && (
        <button className="ui-link" onClick={() => void openUrl(detail.url).catch(() => {})}>
          {detail.comments_more} more on the website ↗
        </button>
      )}
      <CommentBox ticketKey={ticketKey} onSent={load} />

      {statusAt && (
        <ContextMenu
          x={statusAt.x}
          y={statusAt.y}
          items={transitions.map((t) => ({
            label: t.name === t.to_status ? t.name : `${t.name} → ${t.to_status}`,
            onSelect: () => void move(t),
          }))}
          onClose={() => setStatusAt(null)}
        />
      )}
      {assignAt && (
        <AssignMenu
          at={assignAt}
          ticketKey={ticketKey}
          detail={detail}
          onPick={(id) => {
            setAssignAt(null);
            void change(() => api.jiraAssign(ticketKey, id));
          }}
          onClose={() => setAssignAt(null)}
        />
      )}
    </div>
  );
}

/** Assign to me, Unassigned, and the people Jira says can have it, by name. */
function AssignMenu({
  at,
  ticketKey,
  detail,
  onPick,
  onClose,
}: {
  at: At;
  ticketKey: string;
  detail: TicketDetail;
  onPick: (accountId: string | null) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [people, setPeople] = useState<JiraPerson[]>([]);
  const [error, setError] = useState<string | null>(null);
  // Focused once Floating has placed it: autoFocus ran first, while the
  // comment box still had the focus, and the typing went there.
  const find = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const t = setTimeout(() => find.current?.focus(), 0);
    return () => clearTimeout(t);
  }, []);

  // Asked a moment after typing stops, not on every key.
  useEffect(() => {
    let current = true;
    const timer = setTimeout(() => {
      api
        .jiraAssignable(ticketKey, query)
        .then((p) => {
          if (!current) return;
          setPeople(p);
          setError(null);
        })
        .catch((e) => current && setError(failureText(e)));
    }, 250);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [ticketKey, query]);

  const others = people.filter(
    (p) => p.account_id !== detail.me && p.account_id !== detail.assignee?.account_id,
  );
  return (
    <Floating
      x={at.x}
      y={at.y}
      onClose={onClose}
      measureKey={people.length}
      className="ui-menu ctx-menu ticket-tab-assign"
    >
      <input
        className="ui-control"
        ref={find}
        placeholder="Find a person…"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {detail.assignee?.account_id !== detail.me && (
        <button className="ctx-item ui-option" onClick={() => onPick(detail.me)}>
          Assign to me
        </button>
      )}
      {detail.assignee && (
        <button className="ctx-item ui-option" onClick={() => onPick(null)}>
          Unassigned
        </button>
      )}
      {others.map((p) => (
        <button
          key={p.account_id}
          className="ctx-item ui-option"
          onClick={() => onPick(p.account_id)}
        >
          {p.name}
        </button>
      ))}
      {error && <p className="ticket-tab-menu-note">{error}</p>}
      {!error && query.trim() && others.length === 0 && (
        <p className="ticket-tab-menu-note">Nobody by that name can have this ticket.</p>
      )}
    </Floating>
  );
}

/** Posts a comment, a paragraph per line (TKT-26). ⌘↩ sends. */
function CommentBox({ ticketKey, onSent }: { ticketKey: string; onSent: () => Promise<void> }) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const failure = useFailure();

  async function send() {
    if (!text.trim() || sending) return;
    setSending(true);
    failure.clear();
    try {
      await api.jiraComment(ticketKey, text);
      setText("");
      await onSent();
    } catch (e) {
      failure.fail(e);
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="ticket-tab-compose">
      <textarea
        className="ui-control"
        placeholder={`Comment on ${ticketKey}…`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && e.metaKey) {
            e.preventDefault();
            void send();
          }
        }}
      />
      <ErrorMessage>{failure.error}</ErrorMessage>
      <div className="row">
        <button
          className="ui-button"
          disabled={sending || !text.trim()}
          onClick={() => void send()}
        >
          {sending ? "Commenting…" : "Comment"}
        </button>
        <span className="ticket-tab-hint">⌘↩ sends</span>
      </div>
    </div>
  );
}
