import { useLayoutEffect, useRef, useState } from "react";
import type { ReviewFinding as Finding } from "../../lib/types-review";
import { ChevronIcon } from "../icons";

const TIER: Record<Finding["tier"], { label: string; cls: string }> = {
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

/** The reviewer's own words for what an agent should do. */
export function reviewersFix(f: Finding): string {
  return f.fix_prompt || f.detail;
}

/** A textarea as tall as what it holds. */
function Grows({ value, onChange }: { value: string; onChange: (v: string) => void }) {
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
      aria-label="What the agent will be asked"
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
  onDismiss,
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
  onDismiss: () => void;
}) {
  const [open, setOpen] = useState(startOpen);
  const [why, setWhy] = useState(false);
  const tier = TIER[f.tier];
  const marks = [f.new && "new", f.pre_existing && "was there before"].filter(Boolean).join(" · ");
  const dismiss = (
    <button className="ui-button" disabled={busy} onClick={onDismiss}>
      {f.dismissed ? "Restore" : "Dismiss"}
    </button>
  );
  const row = (
    <div className="rv-find">
      <span className={`${tier.cls} rv-pill`}>{tier.label}</span>
      <button
        type="button"
        className="rv-what"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronIcon size={14} />
        <b>{f.title}</b>
        <span>
          {place(f)}
          {marks && ` · ${marks}`}
        </span>
      </button>
      {/* Opened, the actions stand under what they send. */}
      {!open && (
        <span className="rv-acts">
          {sentTo && !f.dismissed ? (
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
  if (!open) return <div className="ui-row rv-row">{row}</div>;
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
        </div>
      )}
      <div className="rv-why">
        {ask !== null && (
          <>
            <span className="rv-lbl">What the agent will be asked</span>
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
              {f.dismissed ? "" : sentTo ? `Sent to ${sentTo}` : sendsTo}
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
              className={`ui-button${sentTo ? "" : " ui-button-primary"}`}
              disabled={busy || !ask?.trim()}
              onClick={onFix}
            >
              {sentTo ? "Send again" : sendLabel}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
