import { useLayoutEffect, useRef, useState } from "react";
import type { AgentAnswer, ReviewFinding as Finding } from "../../lib/types-review";
import { ChevronIcon } from "../icons";
import { nowStep, StepLine, threadOf, ThreadRow } from "./ReviewThread";
import { awaiting } from "./sentFixes";

export const TIER: Record<Finding["tier"], { label: string; cls: string }> = {
  must_fix: { label: "Must fix", cls: "ui-status ui-status-danger" },
  should_fix: { label: "Worth a look", cls: "ui-status ui-status-warn" },
  could_fix: { label: "Could fix", cls: "ui-chip" },
};

/** Where it is, as one line: repository, file and line, category. */
export function place(f: Finding): string {
  const at = f.file
    ? `${f.repo ? `${f.repo}/` : ""}${f.file}${f.line ? `:${f.line}` : ""}`
    : (f.repo ?? "across repositories");
  const about = f.requirement ? `requirement ${f.requirement}` : f.category;
  return [at, about].filter(Boolean).join(" · ");
}

/** The reviewer's own words for what an agent should do. */
export function reviewersFix(f: Finding): string {
  return f.fix_prompt || f.detail;
}

/** A textarea as tall as what it holds. */
export function Grows({
  value,
  onChange,
  label = "What the agent will be asked",
}: {
  value: string;
  onChange: (v: string) => void;
  label?: string;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight + 2}px`;
  }, [value]);
  return (
    <textarea
      ref={ref}
      className="ui-field rv-ask"
      aria-label={label}
      rows={1}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

/**
 * One finding (REVW-5): its tier, title and place on one row. Opened, it
 * reads as a thread (REVW-19): where it stands, then who said what in the
 * order they said it (the reviewer, the verifier, you, the agent), and last
 * what is yours to do, in a box to edit (REVW-21). Code shows only here.
 */
export function ReviewFinding({
  f,
  open: startOpen = false,
  busy,
  edit,
  onEdit,
  onFix,
  onDraft,
  sendLabel,
  sendsTo,
  sentName = null,
  nameOf,
  onDismiss,
  pick,
}: {
  f: Finding;
  open?: boolean;
  busy: boolean;
  /** The user's words for the fix, when they changed it. */
  edit: string | undefined;
  /** A new text for the fix; `null` puts the reviewer's back. */
  onEdit: (text: string | null) => void;
  onFix: (() => void) | null;
  /** Put the fix in the agent's box, unsent; `null` with no agent running. */
  onDraft: (() => void) | null;
  sendLabel: string;
  /** Where Send goes, said beside the buttons. */
  sendsTo: string;
  /** The agent it was last sent to (REVW-22), as the picker names it now. */
  sentName?: string | null;
  /** The answering agent's name, as the picker names it now (REVW-23). */
  nameOf: (a: AgentAnswer) => string;
  onDismiss: () => void;
  /** Its box, to send several together (REVW-9); `can` false keeps the column empty. */
  pick?: { on: boolean; can: boolean; onChange: (on: boolean) => void };
}) {
  const [open, setOpen] = useState(startOpen);
  const answer = f.dismissed ? null : f.answer;
  // Sent and not answered since (REVW-22): nothing to send until it answers.
  const waiting = !f.dismissed && awaiting(f);
  const disputes = !waiting && answer?.answer === "disputes";
  // Answered fixed: the next review checks it, so it has nothing to dismiss (REVW-23).
  const fixedIn = !waiting && answer?.answer === "fixed" ? answer.commit : null;
  const tier = TIER[f.tier];
  const pill = fixedIn !== null ? { label: "Fixed", cls: "ui-status ui-status-ok" } : tier;
  const marks = [f.new && "new", f.pre_existing && "was there before"].filter(Boolean).join(" · ");
  const where =
    fixedIn !== null
      ? `in ${fixedIn} · was ${tier.label.toLowerCase()}`
      : `${place(f)}${marks ? ` · ${marks}` : ""}`;
  const dismiss = fixedIn === null && (
    <button className="ui-button" disabled={busy} onClick={onDismiss}>
      {f.dismissed ? "Restore" : disputes ? "Agree with the agent" : "Dismiss"}
    </button>
  );
  const row = (
    <div className={`rv-find${pick ? " rv-picks" : ""}`}>
      {pick &&
        (pick.can ? (
          <input
            type="checkbox"
            className="rv-pick"
            aria-label={`Pick ${f.title}`}
            checked={pick.on}
            onChange={(e) => pick.onChange(e.target.checked)}
          />
        ) : (
          <span />
        ))}
      <span className={`${pill.cls} rv-pill`}>{pill.label}</span>
      <button
        type="button"
        className="rv-what"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronIcon size={14} />
        <b>{f.title}</b>
        <span>{where}</span>
      </button>
      {/* Opened, the actions stand under what they send. */}
      {!open && (
        <span className="rv-acts">
          {fixedIn !== null ? null : waiting ? (
            <span className="rv-sent" title={`Sent to ${sentName ?? f.sent?.agent}`}>
              Sent
            </span>
          ) : disputes ? (
            <span className="rv-ans-chip rv-ans-dispute">Agent disputes</span>
          ) : (
            onFix &&
            !f.dismissed && (
              <button className="ui-button" disabled={busy} onClick={onFix}>
                Fix
              </button>
            )
          )}
          {dismiss}
        </span>
      )}
    </div>
  );
  if (!open)
    return <div className={`ui-row rv-row${pick?.can && pick.on ? " rv-on" : ""}`}>{row}</div>;
  const thread = threadOf(f, nameOf, sentName);
  // What's left to do is the user's: send, send back, or nothing while it waits.
  const yours = !f.dismissed && !waiting && fixedIn === null;
  const ask = yours ? (edit ?? reviewersFix(f)) : null;
  const again = !disputes && (f.sent !== null || answer !== null);
  return (
    <div className="rv-opened">
      {row}
      <StepLine steps={thread.map((s) => s.step)} now={nowStep(f, sentName)} />
      <div className="rv-thread">
        {thread.map((s, i) =>
          s.who === "reviewer" ? (
            <ThreadRow key="reviewer" who="reviewer" tone="accent">
              {f.detail ? (
                <p className="rv-read">{f.detail}</p>
              ) : (
                !f.quote && <p className="rv-th-head">Found it, with no more to say.</p>
              )}
              {f.quote && (
                <pre className="rv-code">
                  {f.quote.split("\n").map((text, n) => (
                    // oxlint-disable-next-line react/no-array-index-key -- quoted lines, in order, never reordered
                    <div key={n}>
                      {f.line ? <span className="rv-n">{f.line + n}</span> : null}
                      {text}
                    </div>
                  ))}
                </pre>
              )}
            </ThreadRow>
          ) : (
            // oxlint-disable-next-line react/no-array-index-key -- the thread, in the order it happened
            <ThreadRow key={i} who={s.who} tone={s.tone}>
              {s.body}
            </ThreadRow>
          ),
        )}
        {ask !== null && (
          <ThreadRow who="call" tone="primary">
            <span className="rv-lbl">
              {disputes
                ? "Agree with the agent, or send it back with this"
                : again
                  ? "Send it again with this"
                  : "The agent will be asked"}
            </span>
            <Grows
              value={ask}
              label={disputes ? "What the agent will be asked if you send it back" : undefined}
              onChange={(t) => onEdit(t === reviewersFix(f) ? null : t)}
            />
            <div className="rv-bar">
              {edit !== undefined ? (
                <span className="rv-hint rv-changed">
                  Changed ·{" "}
                  <button type="button" className="ui-link" onClick={() => onEdit(null)}>
                    Reset
                  </button>
                </span>
              ) : (
                <span className="rv-hint">
                  {disputes ? "or Review again to have the verifier judge its answer" : sendsTo}
                </span>
              )}
              {dismiss}
              {onDraft && (
                <button
                  className="ui-button"
                  disabled={busy || !ask.trim()}
                  title="Opens the agent with this in its box, not sent"
                  onClick={onDraft}
                >
                  Edit in chat
                </button>
              )}
              {onFix && (
                <button
                  className={`ui-button${again ? "" : " ui-button-primary"}`}
                  disabled={busy || !ask.trim()}
                  onClick={onFix}
                >
                  {disputes ? "Send back" : again ? "Send again" : sendLabel}
                </button>
              )}
            </div>
          </ThreadRow>
        )}
        {/* Waiting on the agent, or dismissed: only dismissing (or restoring) is left. */}
        {ask === null && dismiss && <div className="rv-bar rv-th-tail">{dismiss}</div>}
      </div>
    </div>
  );
}
