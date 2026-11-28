import type { Check, ReviewProgress, ReviewStep, Tier } from "../../lib/types-review";
import { useNow } from "../../store";

const TIER: Record<Tier, string> = {
  must_fix: "Must fix",
  should_fix: "Worth a look",
  could_fix: "Could fix",
};

const ANSWER: Record<Check, { word: string; cls: string }> = {
  confirmed: { word: "kept", cls: "rv-ans rv-ans-kept" },
  disputed: { word: "disputed", cls: "rv-ans rv-ans-off" },
  rejected: { word: "dropped", cls: "rv-ans rv-ans-off" },
  unverified: { word: "not verified", cls: "rv-ans rv-ans-off" },
};

/** "2 s", "1 min 40 s". */
export function took(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  return s % 60 === 0 ? `${m} min` : `${m} min ${s % 60} s`;
}

/**
 * What a running review is doing (REVW-20): its steps with their times, the
 * reviewer's last reads under the step that made them, and each finding as
 * its verifier answers.
 */
export function ReviewSteps({ progress: p }: { progress: ReviewProgress }) {
  // Only the running step's time moves; once a second is what it shows.
  const now = useNow(1_000);
  if (p.steps.length === 0) return null;

  function line(s: ReviewStep) {
    if (s.finished_ms !== null) return s.note ? `${s.name} · ${s.note}` : s.name;
    if (s.name === p.stage && p.total > 0) return `${s.name} · ${p.done} of ${p.total}`;
    return s.name;
  }

  return (
    <ol className="rv-steps">
      {p.steps.map((s) => {
        const at = s.finished_ms !== null ? "done" : s.started_ms !== null ? "now" : "later";
        const time =
          s.started_ms === null
            ? ""
            : took((s.finished_ms ?? Math.max(now, s.started_ms)) - s.started_ms);
        return (
          <li key={s.name} className={`rv-step rv-step-${at}`}>
            <span className="rv-mark">
              {at === "done" ? "✓" : at === "now" ? <span className="ui-live-dot" /> : "○"}
            </span>
            <span className="rv-step-name">{line(s)}</span>
            <span className="rv-took">{time}</span>
            {at === "now" && s.actions.length > 0 && (
              <ul className="rv-reads">
                {s.actions.map((a, i) => (
                  // oxlint-disable-next-line react/no-array-index-key -- the same file can be read twice in a row
                  <li key={i}>
                    <span className="rv-verb">{a.verb}</span>
                    <code>{a.what}</code>
                  </li>
                ))}
              </ul>
            )}
            {at === "now" && s.name === p.stage && p.checks.length > 0 && (
              <div className="rv-cands">
                {p.checks.map((c, i) => {
                  const answer = c.check ? ANSWER[c.check] : { word: "checking…", cls: "rv-ans" };
                  return (
                    // oxlint-disable-next-line react/no-array-index-key -- findings have no ids until the review is saved
                    <div key={i} className="rv-cand">
                      <span className="rv-tier">{TIER[c.tier]}</span>
                      <span>{c.title}</span>
                      <span className={answer.cls}>{answer.word}</span>
                    </div>
                  );
                })}
              </div>
            )}
          </li>
        );
      })}
    </ol>
  );
}
