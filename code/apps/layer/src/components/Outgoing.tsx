import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { useReviews } from "../lib/reviews";
import type { RepoOutgoing } from "../lib/types";
import type { ReviewState } from "../lib/types-review";
import { useStore, type ReviewNote } from "../store";
import { ErrorMessage, useFailure } from "./ui";

const NO_NOTES: ReviewNote[] = [];

/** What Layer's review says, as one line with a count, or nothing when it is ready (REVW-14). */
function reviewLine(r: ReviewState | undefined): { text: string; count: number } | null {
  if (!r) return null;
  const n = (k: number, one: string, many: string) => `${k} ${k === 1 ? one : many}`;
  switch (r.verdict) {
    case "none":
      return r.unreviewed.length > 0
        ? { text: `Not reviewed yet: ${r.unreviewed.join(", ")}`, count: 1 }
        : null;
    case "reviewing":
      return { text: "Layer's review is still running", count: 1 };
    case "failed":
      return { text: "Layer's review failed", count: 1 };
    case "stale":
      return {
        text: `Review out of date: ${r.stale
          .map((s) => `${s.repo} ${n(s.commits_since, "commit", "commits")} since ${s.reviewed}`)
          .join(", ")}`,
        count: 1,
      };
    case "blocked": {
      const per = new Map<string, number>();
      for (const f of r.record?.findings ?? []) {
        if (f.tier !== "must_fix" || f.check !== "confirmed" || f.dismissed || f.pre_existing)
          continue;
        const repo = f.repo ?? "across repositories";
        per.set(repo, (per.get(repo) ?? 0) + 1);
      }
      const where = [...per].map(([repo, k]) => `${repo} ${k}`).join(", ");
      return {
        text: `Layer's review: ${r.must_fix} must fix${where ? ` (${where})` : ""}`,
        count: r.must_fix,
      };
    }
    default:
      return null;
  }
}
const KIND_TONE = {
  debug: "ui-status-danger",
  "focused test": "ui-status-danger",
  "conflict marker": "ui-status-danger",
  todo: "ui-status-warn",
} as const;

/**
 * What Open pull requests is about to push, looked at first (PR-11): per
 * repo the commits going out and the leftovers in their added lines, and
 * notes on the Diff tab not yet sent, and what Layer's review says
 * (REVW-14). Advice, never a gate:
 * `onFlags` says how many things deserve a second look, and the dialog's
 * button says "anyway" when there are some.
 */
export function Outgoing({ taskId, onFlags }: { taskId: string; onFlags: (n: number) => void }) {
  // Read as the dialog opens, so it fails in the dialog, where this goes (NOTE-6).
  const failure = useFailure();
  const { clear, fail } = failure;
  const notes = useStore((s) => s.notes[taskId] ?? NO_NOTES);
  const review = reviewLine(useReviews((s) => s.byTask[taskId]));
  const loadReview = useReviews((s) => s.load);
  useEffect(() => {
    void loadReview(taskId).catch(() => {});
  }, [taskId, loadReview]);
  const [rows, setRows] = useState<RepoOutgoing[] | null>(null);

  useEffect(() => {
    let current = true;
    clear();
    api
      .taskOutgoing(taskId)
      .then((r) => {
        if (current) setRows(r);
      })
      .catch((e) => {
        if (current) {
          setRows([]);
          fail(e);
        }
      });
    return () => {
      current = false;
    };
  }, [taskId, clear, fail]);

  const going = useMemo(() => (rows ?? []).filter((r) => r.commits.length > 0 || r.error), [rows]);
  const leftovers = going.reduce((n, r) => n + r.leftovers.length, 0);
  const unsent = notes.length;
  const reviewFlags = review?.count ?? 0;

  useEffect(() => {
    onFlags(leftovers + unsent + reviewFlags);
  }, [leftovers, unsent, reviewFlags, onFlags]);

  if (rows === null) return null;
  if (failure.error) return <ErrorMessage>{failure.error}</ErrorMessage>;
  if (going.length === 0) return null;

  return (
    <div className="outgoing">
      <div className="outgoing-head">
        <b>Before it goes</b>
        {review && <span className="muted">{review.text}</span>}
        {unsent > 0 && (
          <span className="muted">
            {unsent} note{unsent === 1 ? "" : "s"} on the Diff tab not sent to an agent
          </span>
        )}
      </div>
      {going.map((r) => (
        <div key={r.checkout_id} className="outgoing-repo">
          <div className="muted">
            <code>{r.repo}</code>{" "}
            {r.error ? (
              <span className="del">could not be read: {r.error}</span>
            ) : (
              `${r.commits.length}${r.commits.length >= 100 ? "+" : ""} commit${r.commits.length === 1 ? "" : "s"} going out: ` +
              r.commits
                .slice(0, 3)
                .map((c) => c.subject)
                .join("; ") +
              (r.commits.length > 3 ? "; …" : "")
            )}
          </div>
          {r.leftovers.map((l, i) => (
            // oxlint-disable-next-line react/no-array-index-key -- files left behind, listed in order with no ids
            <div key={i} className="outgoing-leftover" title={l.text}>
              <span className={`ui-status ${KIND_TONE[l.kind]}`}>{l.kind}</span>
              <code>
                {l.path}:{l.line}
              </code>
              <span className="text">{l.text}</span>
            </div>
          ))}
          {r.leftovers_more && <div className="muted">and more not listed</div>}
        </div>
      ))}
    </div>
  );
}
