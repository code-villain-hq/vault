import { useLayoutEffect, useRef, useState } from "react";
import type { AgentAnswer, ReviewFinding as Finding } from "../../lib/types-review";
import { Ago } from "../Ago";
import { ChevronIcon } from "../icons";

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

/** What the verifier said (REVW-19): kept folds to a line; anything less shows. */
function checkLine(f: Finding): { label: string; note: string; folds: boolean } | null {
  switch (f.check) {
    case "confirmed":
      // Kept against an agent's dispute (REVW-23): its reason answers the agent's.
      if (f.disputed_before) {
        return {
          label: "Kept by the verifier, against the agent's answer",
          note: f.check_note,
          folds: false,
        };
      }
      return { label: "Kept by the verifier", note: f.check_note, folds: true };
    case "disputed":
      return {
        label: "Disputed by the verifier, so it doesn't block",
        note: f.check_note,
        folds: false,
      };
    case "unverified":
      return {
        label: "Not verified",
        note: "The verifier did not answer. It doesn't block.",
        folds: false,
      };
    default:
      return null;
  }
}

/** What an agent answered about a finding (REVW-23), where the argument is. */
function Says({ a, name }: { a: AgentAnswer; name: string }) {
  const when = <Ago since={new Date(a.at_ms).toISOString()} />;
  return (
    <div className={`rv-says rv-says-${a.answer}`}>
      <span className="rv-says-who">
        <b>{name}</b>{" "}
        {a.answer === "fixed" ? (
          <>
            fixed this in <code>{a.commit}</code>
          </>
        ) : (
          "disputes this"
        )}{" "}
        · {when}
      </span>
      {a.why && <p className="rv-read">{a.why}</p>}
    </div>
  );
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
 * reads in one order (REVW-19): the lines it quotes, what's wrong, and what
 * the agent will be asked, in a box to edit, with the actions under it
 * (REVW-21). Code shows only here, inside a finding.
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
  sentTo = null,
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
  /** The agent it was sent to from this review (REVW-22): Sent, not Fix. */
  sentTo?: string | null;
  /** The answering agent's name, as the picker names it now (REVW-23). */
  nameOf: (a: AgentAnswer) => string;
  onDismiss: () => void;
  /** Its box, to send several together (REVW-9); `can` false keeps the column empty. */
  pick?: { on: boolean; can: boolean; onChange: (on: boolean) => void };
}) {
  const [open, setOpen] = useState(startOpen);
  const [why, setWhy] = useState(false);
  const [before, setBefore] = useState(false);
  const answer = f.dismissed ? null : f.answer;
  const disputes = answer?.answer === "disputes";
  // Answered fixed: the next review checks it, so it has nothing to dismiss (REVW-23).
  const fixedIn = answer?.answer === "fixed" ? answer.commit : null;
  const tier = TIER[f.tier];
  const pill = fixedIn !== null ? { label: "Fixed", cls: "ui-status ui-status-ok" } : tier;
  const marks = [f.new && "new", f.pre_existing && "was there before"].filter(Boolean).join(" · ");
  const where =
    fixedIn !== null
      ? `in ${fixedIn} · was ${tier.label.toLowerCase()}`
      : `${place(f)}${marks ? ` · ${marks}` : ""}`;
  const dismiss = fixedIn === null && (
    <button className="ui-button" disabled={busy} onClick={onDismiss}>
      {f.dismissed ? "Restore" : disputes ? "Agree and dismiss" : "Dismiss"}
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
          {fixedIn !== null ? null : answer ? (
            <span className="rv-ans-chip rv-ans-dispute">Agent disputes</span>
          ) : sentTo && !f.dismissed ? (
            <span className="rv-sent" title={`Sent to ${sentTo}`}>
              Sent
            </span>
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
  const kept = checkLine(f);
  const ask = f.dismissed ? null : (edit ?? reviewersFix(f));
  return (
    <div className="rv-opened">
      {row}
      {f.quote && (
        <pre className="rv-code">
          {f.quote.split("\n").map((text, i) => (
            // oxlint-disable-next-line react/no-array-index-key -- quoted lines, in order, never reordered
            <div key={i}>
              {f.line ? <span className="rv-n">{f.line + i}</span> : null}
              {text}
            </div>
          ))}
        </pre>
      )}
      {(f.detail || kept) && (
        <div className="rv-why">
          <span className="rv-lbl">What's wrong</span>
          {f.detail && <p className="rv-read">{f.detail}</p>}
          {kept?.folds && (
            <p className="rv-kept">
              <span className="rv-kept-mark">✓</span> {kept.label}
              {kept.note && (
                <>
                  {" · "}
                  <button
                    type="button"
                    className="rv-kept-why"
                    aria-expanded={why}
                    onClick={() => setWhy((w) => !w)}
                  >
                    {why ? "Hide why" : "Why"}
                  </button>
                </>
              )}
            </p>
          )}
          {kept && (!kept.folds || why) && (
            <div className="rv-note">
              {!kept.folds && <span className="rv-lbl">{kept.label}</span>}
              {kept.note && <p className="rv-read">{kept.note}</p>}
            </div>
          )}
          {f.disputed_before && (
            <p className="rv-kept">
              <b>{nameOf(f.disputed_before)}</b> had disputed it ·{" "}
              <button
                type="button"
                className="rv-kept-why"
                aria-expanded={before}
                onClick={() => setBefore((b) => !b)}
              >
                {before ? "Hide its answer" : "Show its answer"}
              </button>
            </p>
          )}
          {f.disputed_before && before && (
            <Says a={f.disputed_before} name={nameOf(f.disputed_before)} />
          )}
        </div>
      )}
      {answer && (
        <div className="rv-why">
          <Says a={answer} name={nameOf(answer)} />
        </div>
      )}
      <div className="rv-why">
        {ask !== null && (
          <>
            <span className="rv-lbl">
              {disputes
                ? "What the agent will be asked if you send it back"
                : "What the agent will be asked"}
            </span>
            <Grows value={ask} onChange={(t) => onEdit(t === reviewersFix(f) ? null : t)} />
          </>
        )}
        <div className="rv-bar">
          {edit !== undefined && !f.dismissed ? (
            <span className="rv-hint rv-changed">
              Changed ·{" "}
              <button type="button" className="ui-link" onClick={() => onEdit(null)}>
                Reset
              </button>
            </span>
          ) : (
            <span className="rv-hint">
              {f.dismissed
                ? ""
                : disputes
                  ? "Review again to have its answer checked"
                  : sentTo
                    ? `Sent to ${sentTo}`
                    : sendsTo}
            </span>
          )}
          {dismiss}
          {onDraft && !f.dismissed && (
            <button
              className="ui-button"
              disabled={busy || !ask?.trim()}
              title="Opens the agent with this in its box, not sent"
              onClick={onDraft}
            >
              Edit in chat
            </button>
          )}
          {onFix && !f.dismissed && (
            <button
              className={`ui-button${sentTo || answer ? "" : " ui-button-primary"}`}
              disabled={busy || !ask?.trim()}
              onClick={onFix}
            >
              {disputes ? "Send back" : sentTo || answer ? "Send again" : sendLabel}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
