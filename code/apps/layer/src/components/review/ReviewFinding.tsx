import { useState } from "react";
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

/** What the verifier said, as a label and the note under it (REVW-19). */
function checkLine(f: Finding): { label: string; note: string } | null {
  switch (f.check) {
    case "confirmed":
      return { label: "Kept by the verifier", note: f.check_note };
    case "disputed":
      return { label: "Disputed by the verifier, so it doesn't block", note: f.check_note };
    case "unverified":
      return { label: "Not verified", note: "The verifier did not answer. It doesn't block." };
    default:
      return null;
  }
}

/**
 * One finding (REVW-5): its tier, title and place on one row, and opened,
 * the lines it quotes, why it was kept and what Fix sends. Code shows only
 * here, inside a finding.
 */
export function ReviewFinding({
  f,
  open: startOpen = false,
  busy,
  onFix,
  onDismiss,
}: {
  f: Finding;
  open?: boolean;
  busy: boolean;
  onFix: (() => void) | null;
  onDismiss: () => void;
}) {
  const [open, setOpen] = useState(startOpen);
  const tier = TIER[f.tier];
  const marks = [f.new && "new", f.pre_existing && "was there before"].filter(Boolean).join(" · ");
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
      <span className="rv-acts">
        {onFix && !f.dismissed && (
          <button className="ui-button" disabled={busy} onClick={onFix}>
            Fix
          </button>
        )}
        <button className="ui-button" disabled={busy} onClick={onDismiss}>
          {f.dismissed ? "Restore" : "Dismiss"}
        </button>
      </span>
    </div>
  );
  if (!open) return <div className="ui-row rv-row">{row}</div>;
  const kept = checkLine(f);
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
      {f.detail && <p className="rv-why rv-read">{f.detail}</p>}
      {kept && (
        <div className="rv-why">
          <span className="rv-lbl">{kept.label}</span>
          {kept.note && <p className="rv-read">{kept.note}</p>}
        </div>
      )}
      {f.fix_prompt && (
        <div className="rv-why rv-fix">
          <span className="rv-lbl">Fix sends</span>
          <p className="rv-read">{f.fix_prompt}</p>
        </div>
      )}
    </div>
  );
}
