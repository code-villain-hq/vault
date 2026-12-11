import { useState } from "react";
import { api } from "../lib/api";
import type { CheckoutPr, PullRequest } from "../lib/types";
import { useStore } from "../store";
import { BusyLabel } from "./ui";

/** GitHub's `mergeable_state` in the tab's words, when Merge must wait (PR-20). */
export function mergeBlocked(pr: PullRequest, verdict: CheckoutPr["verdict"]): string | null {
  if (pr.draft) return "It is a draft: mark it ready for review first.";
  if (verdict === "changes_requested") return "Changes were asked for.";
  switch (pr.mergeable_state) {
    case "clean":
    case "has_hooks":
      return null;
    case "blocked":
      return "Required checks or reviews haven't passed yet.";
    case "behind":
      return "Its branch is behind the base: update it first.";
    case "dirty":
      return "It conflicts with the base.";
    case "unstable":
      return "Checks are failing.";
    default:
      return "GitHub is still working out whether it can merge.";
  }
}

/**
 * Merge, on an open pull request's card (PR-20). Enabled only while GitHub
 * says it can merge; the button is the decision, so it asks nothing more.
 */
export function PrMerge({
  row,
  pr,
  onMerged,
  fail,
}: {
  row: CheckoutPr;
  pr: PullRequest;
  onMerged: () => void;
  fail: (e: unknown) => void;
}) {
  const toast = useStore((s) => s.toast);
  const [busy, setBusy] = useState(false);
  if (pr.state !== "open") return null;
  const why = mergeBlocked(pr, row.verdict);
  return (
    <button
      className={`ui-button${why ? "" : " ui-button-primary"}`}
      disabled={!!why || busy}
      title={why ?? `Merge #${pr.number} into ${pr.base} on GitHub`}
      onClick={async (e) => {
        e.stopPropagation();
        setBusy(true);
        try {
          toast("success", await api.githubMergePr(row.checkout_id, pr.url, pr.head_sha));
          onMerged();
        } catch (err) {
          fail(err);
        } finally {
          setBusy(false);
        }
      }}
    >
      <BusyLabel busy={busy} idle="Merge" working="Merging…" />
    </button>
  );
}
