import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { read, write } from "../lib/persist";
import { prPermalinkIdentity } from "../lib/pr-permalink";
import type { FeedbackEntry, FeedbackSent, RepoFeedback, TaskView } from "../lib/types";
import { useStore } from "../store";
import { AgentTargetFields, useAgentTarget } from "./AgentTarget";
import { ChevronIcon, ExternalIcon } from "./icons";
import { Markdown } from "./Markdown";
import { PrCodeExcerpt } from "./PrCodeExcerpt";
import { ErrorMessage, Modal, useFailure } from "./ui";

/* oxlint-disable react/no-array-index-key -- diff lines and a thread's comments, in order, with no ids */

/** An icon button has no room for a failure of its own: the top bar says it. */
const NO_BROWSER = "Couldn't open the browser. Try again.";

/**
 * What was sent before was this window's to remember, per task. The backend
 * keeps it now, for what Layer sends by itself (NEWS-4), and takes this over.
 */
const sentKey = (taskId: string) => `feedbackSent.${taskId}`;

async function handOverSent(taskId: string) {
  const old = read<string[]>(sentKey(taskId), []);
  if (old.length === 0) return;
  await api.feedbackSent(taskId, null, [], old);
  write(sentKey(taskId), []);
}

const REVIEW_VERB: Record<string, string> = {
  CHANGES_REQUESTED: "requested changes",
  APPROVED: "approved",
  COMMENTED: "reviewed",
};

function EntryRow({
  entry,
  on,
  onToggle,
}: {
  entry: FeedbackEntry;
  on: boolean;
  onToggle: () => void;
}) {
  const item = entry.item;
  const [open, setOpen] = useState(!entry.resolved);
  let head: string;
  let content: ReactNode;
  // All of it, as GitHub shows it: choosing what to send means reading it,
  // and a two-line preview behind "more" was a click per comment.
  if (item.kind === "thread") {
    const range =
      item.start_line && item.line && item.start_line < item.line
        ? `${item.start_line}-${item.line}`
        : item.line;
    head = range ? `${item.path}:${range}` : item.path;
    content = (
      <>
        {item.code.length > 0 && <PrCodeExcerpt lines={item.code} />}
        {item.comments.map((c, n) => (
          <div key={n} className="fb-comment">
            <div className="fb-author">{c.author}</div>
            <Markdown text={c.body} />
          </div>
        ))}
      </>
    );
  } else if (item.kind === "review") {
    head = `${item.author} ${REVIEW_VERB[item.state ?? ""] ?? "reviewed"}`;
    content = item.body && <Markdown text={item.body} />;
  } else if (item.kind === "comment") {
    head = `${item.author} commented`;
    content = item.body && <Markdown text={item.body} />;
  } else {
    head = `${item.name} — ${item.conclusion.replace(/_/g, " ")}`;
    content = (
      <>
        {item.summary && <Markdown text={item.summary} />}
        {item.log && <pre className="fb-log">{item.log}</pre>}
        {!item.summary && !item.log && (
          <div className="fb-body">No report or log could be read.</div>
        )}
      </>
    );
  }
  const url = item.url;

  return (
    <div className={`fb-box${on ? " on" : ""}`}>
      {/*
        The heading picks the item; the body is for reading, selecting and
        following links. Each item is its own box: drawn as rows split by a
        hairline, a long review's tables and rules ran into the next one and
        there was no telling where one reviewer stopped and the next began.
      */}
      {/* oxlint-disable-next-line jsx-a11y/no-static-element-interactions, jsx-a11y/click-events-have-key-events -- a wider target for the checkbox, which the keyboard reaches */}
      <div className="row fb-pick" onClick={onToggle}>
        <input
          type="checkbox"
          checked={on}
          onChange={onToggle}
          onClick={(e) => e.stopPropagation()}
        />
        {entry.resolved && (
          <button
            className="ui-button ui-icon-button fb-fold"
            title={open ? "Hide the thread" : "Show the thread"}
            aria-expanded={open}
            onClick={(e) => {
              e.stopPropagation();
              setOpen((o) => !o);
            }}
          >
            <span className={`chev${open ? " open" : ""}`}>
              <ChevronIcon />
            </span>
          </button>
        )}
        <span
          className={item.kind === "thread" || item.kind === "check" ? "fb-head mono" : "fb-head"}
        >
          {head}
        </span>
        {entry.why.map((w) => (
          <span key={w} className="ui-chip">
            {w}
          </span>
        ))}
        <div className="spacer" />
        {url && (
          <button
            className="ui-button ui-icon-button"
            title="Open on GitHub"
            onClick={(e) => {
              e.stopPropagation();
              void openUrl(url).catch(() => useStore.getState().fail(NO_BROWSER));
            }}
          >
            <ExternalIcon />
          </button>
        )}
      </div>
      {open && content && <div className="fb-content">{content}</div>}
    </div>
  );
}

/**
 * What reviewers and CI said on a task's open pull requests, picked through
 * and handed to an agent in one go.
 *
 * The same move as notes in the Diff tab, for feedback that did not come from
 * you: copying eight inline comments and a failing log out of the browser was
 * the step between a review landing and the agent starting on it.
 *
 * One pull request is shown at a time, `first` to begin with, and a task with
 * several switches between them. Listed one under another they read as one
 * long page, and nothing said which PR a comment halfway down belonged to.
 * The picks are kept across them and sent together: two sends a moment apart
 * write the same `PR_FEEDBACK.md`, and the second would replace the first
 * before the agent had read it.
 */
export function PrFeedback({
  task,
  first: { checkoutId, number, permalink },
  onClose,
}: {
  task: TaskView;
  first: { checkoutId: string; number: number; permalink: string | null };
  onClose: () => void;
}) {
  // Reading fails where the list would be, sending above the buttons (NOTE-6).
  const reading = useFailure();
  const sending = useFailure();
  const { clear: clearReading, fail: failReading } = reading;
  const at = useAgentTarget(task);

  const [rows, setRows] = useState<RepoFeedback[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [shown, setShown] = useState(checkoutId);

  const built = useMemo(
    () =>
      (rows ?? []).map((row) => {
        // `open` leaves out the resolved threads: what "All" picks.
        const open = row.items.filter((e) => !e.resolved);
        return { row, list: row.items, open, resolved: row.items.length - open.length };
      }),
    [rows],
  );

  useEffect(() => {
    let stop = false;
    setRows(null);
    clearReading();
    handOverSent(task.id)
      .then(() => api.githubPrFeedback(task.id))
      .then((r) => {
        if (stop) return;
        // This read can discover a replacement before the task listing does.
        const matches = r.filter((row) => row.checkout_id === checkoutId);
        const [target] = matches;
        if (
          matches.length !== 1 ||
          target?.number !== number ||
          !permalink ||
          prPermalinkIdentity(target.url) !== permalink ||
          target.error
        ) {
          const reason = target?.error
            ? `Couldn't read feedback for pull request #${number}: ${target.error}`
            : `Couldn't verify feedback for pull request #${number}.`;
          failReading(`${reason} Refresh Pull requests, then open Feedback → agent again.`);
          return;
        }
        setRows(r);
        const next = new Set<string>();
        for (const row of r) for (const e of row.items) if (e.why.length === 0) next.add(e.key);
        setPicked(next);
      })
      .catch((e) => {
        if (!stop) failReading(e);
      });
    return () => {
      stop = true;
    };
  }, [task.id, checkoutId, number, permalink, clearReading, failReading]);

  // Layer may send some of it by itself while this is open (NEWS-4).
  useEffect(() => {
    const p = listen<FeedbackSent>("prs:sent", ({ payload }) => {
      if (payload.task_id !== task.id) return;
      const sent = new Set(payload.keys);
      setPicked((was) => new Set([...was].filter((key) => !sent.has(key))));
      setRows(
        (was) =>
          was?.map((row) => ({
            ...row,
            items: row.items.map((e) =>
              sent.has(e.key) && !e.why.includes("sent before")
                ? { ...e, why: [...e.why, "sent before"] }
                : e,
            ),
          })) ?? null,
      );
    });
    return () => {
      void p.then((un) => un());
    };
  }, [task.id]);

  const chosen = built.flatMap((b) => b.list.filter((e) => picked.has(e.key)));
  const current = built.find((b) => b.row.checkout_id === shown);
  const title =
    built.length === 1 && current
      ? `Feedback on ${current.row.repo}${current.row.source ? ` · ${current.row.source}` : ""} #${current.row.number}`
      : "Feedback on the pull requests";

  function toggle(set: Set<string>, key: string): Set<string> {
    const next = new Set(set);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    return next;
  }

  async function send() {
    if (chosen.length === 0) return;
    setBusy(true);
    sending.clear();
    try {
      const items = chosen.map((e) => e.item);
      const pane = await at.send((paneId, scope) =>
        api.sendPrFeedback(task.id, paneId, scope, items),
      );
      const keys = chosen.map((e) => e.key);
      await api.feedbackSent(task.id, pane.id, items, keys);
      onClose();
    } catch (e) {
      sending.fail(e);
    } finally {
      setBusy(false);
    }
  }

  const noAgent = at.running.length === 0;
  // Picks on a PR not in view are still sent, so the button says so.
  const prsPicked = new Set(chosen.map((e) => e.item.checkout_id)).size;
  const footer = (
    <>
      {built.some((b) => b.list.length > 0) && (
        <AgentTargetFields task={task} at={at} disabled={busy} />
      )}
      <div className="spacer" />
      <div className="foot-buttons">
        <button className="ui-button" onClick={onClose} disabled={busy}>
          Cancel
        </button>
        <button
          className="ui-button ui-button-primary"
          disabled={busy || chosen.length === 0 || at.stuck}
          title={at.stuck ? "Install an agent CLI first" : undefined}
          onClick={() => void send()}
        >
          {busy
            ? "Sending…"
            : `${noAgent ? "Start & send" : "Send"} ${chosen.length || ""}${
                prsPicked > 1 ? ` from ${prsPicked} PRs` : ""
              }`.trim()}
        </button>
      </div>
    </>
  );

  const tabs = built.length > 1 && (
    <div className="ui-tabs fb-tabs" role="tablist">
      {built.map(({ row, list }) => {
        const n = list.filter((e) => picked.has(e.key)).length;
        return (
          <button
            key={row.checkout_id}
            type="button"
            className="ui-tab"
            role="tab"
            aria-selected={row.checkout_id === current?.row.checkout_id}
            title={row.title || undefined}
            onClick={() => setShown(row.checkout_id)}
          >
            <span style={{ color: "var(--muted)" }}>
              {row.repo}
              {row.source ? ` · ${row.source}` : ""}
            </span>
            {row.number > 0 && ` #${row.number}`}
            <span className="ui-tab-count" title={`${n} of ${list.length} picked`}>
              {n}/{list.length}
            </span>
          </button>
        );
      })}
    </div>
  );

  return (
    <Modal
      title={title}
      wide
      tall
      onClose={() => !busy && onClose()}
      footer={footer}
      toolbar={tabs || undefined}
    >
      <ErrorMessage>{reading.error}</ErrorMessage>
      {current && (
        <PrItems
          key={current.row.checkout_id}
          {...current}
          picked={picked}
          onToggle={(key) => setPicked((p) => toggle(p, key))}
          onAll={(keys, on) =>
            setPicked((p) => {
              const next = new Set(p);
              for (const k of keys) {
                if (on) next.add(k);
                else next.delete(k);
              }
              return next;
            })
          }
        />
      )}
      {built.some((b) => b.list.length > 0) && (
        <div className="muted fb-note" style={{ marginTop: 10, lineHeight: 1.5 }}>
          The picked items are written to a file in the task folder, and the agent is told to work
          through it and say what it did about each. Nothing is posted to GitHub.
        </div>
      )}
      <ErrorMessage>{sending.error}</ErrorMessage>
    </Modal>
  );
}

/** One pull request's feedback: its title, then every item in its own box. */
function PrItems({
  row,
  list,
  open,
  resolved,
  picked,
  onToggle,
  onAll,
}: {
  row: RepoFeedback;
  list: FeedbackEntry[];
  open: FeedbackEntry[];
  resolved: number;
  picked: Set<string>;
  onToggle: (key: string) => void;
  onAll: (keys: string[], on: boolean) => void;
}) {
  const all = open.every((e) => picked.has(e.key));
  // Keyed per PR, so this runs on each switch. The dialog's body is one
  // scroller for all of them: without it, the next PR opened as far down as
  // the last had been read.
  const top = useRef<HTMLDivElement>(null);
  useEffect(() => {
    top.current?.closest(".modal-body")?.scrollTo(0, 0);
  }, []);
  return (
    <div className="fb-repo" ref={top}>
      <div className="row fb-pr">
        <h3>
          <span style={{ color: "var(--muted)" }}>
            {row.repo}
            {row.source ? ` · ${row.source}` : ""}
          </span>
          {row.number > 0 && ` #${row.number} ${row.title}`}
        </h3>
        <div className="spacer" />
        {open.length > 1 && (
          <button
            className="ui-button"
            onClick={() =>
              onAll(
                open.map((e) => e.key),
                !all,
              )
            }
          >
            {all ? "None" : "All"}
          </button>
        )}
        {row.url && (
          <button
            className="ui-button ui-icon-button"
            title="Open the pull request on GitHub"
            onClick={() => void openUrl(row.url).catch(() => useStore.getState().fail(NO_BROWSER))}
          >
            <ExternalIcon />
          </button>
        )}
      </div>
      {row.error && (
        <div className="muted" style={{ color: "var(--status-danger-ink)" }}>
          {row.error}
        </div>
      )}
      {!row.error && list.length > 0 && list.length === resolved && (
        <div className="muted fb-note">
          Nothing to answer here: every review thread has been resolved.
        </div>
      )}
      {list.map((e) => (
        <EntryRow key={e.key} entry={e} on={picked.has(e.key)} onToggle={() => onToggle(e.key)} />
      ))}
      {!row.error && list.length === 0 && (
        <div className="muted fb-note">Nothing said here yet, and no check is failing.</div>
      )}
    </div>
  );
}
