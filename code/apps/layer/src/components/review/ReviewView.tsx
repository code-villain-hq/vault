import { useEffect, useState, type ReactNode } from "react";
import { offerDraft } from "../../lib/acpPool";
import { api } from "../../lib/api";
import { paneName } from "../../lib/derive";
import { useReviews } from "../../lib/reviews";
import type { PaneInfo, TaskView } from "../../lib/types";
import type { ReviewFinding as Finding, ReviewState } from "../../lib/types-review";
import { useStore } from "../../store";
import { AgentTargetFields, useAgentTarget } from "../AgentTarget";
import { Ago } from "../Ago";
import { ChevronIcon } from "../icons";
import { BusyLabel, ErrorMessage, useFailure } from "../ui";
import { useFixEdits } from "./fixEdits";
import { ReviewFinding } from "./ReviewFinding";
import { ReviewSteps } from "./ReviewSteps";
import "./review.css";

const RISK_CLS: Record<string, string> = {
  low: "ui-status ui-status-ok",
  medium: "ui-status ui-status-warn",
  high: "ui-status ui-status-danger",
  critical: "ui-status ui-status-danger",
};

function short(sha: string) {
  return sha.slice(0, 7);
}

function plural(n: number, one: string, many = `${one}s`) {
  return `${n} ${n === 1 ? one : many}`;
}

/** The verdict as the line the tab leads with (REVW-1, REVW-10). */
function heading(s: ReviewState): string {
  switch (s.verdict) {
    case "none":
      return s.unreviewed.length > 0 ? "Not reviewed yet" : "Nothing committed to review";
    case "reviewing":
      return "Reviewing";
    case "failed":
      return "The review failed";
    case "stale": {
      const first = s.stale[0];
      if (!first) return "Out of date: a repository has commits the review left out";
      return `Out of date: ${plural(first.commits_since, "commit")} since ${first.reviewed}`;
    }
    case "blocked":
      return `${s.must_fix} to fix before you push`;
    case "look":
      return "Worth a look before you push";
    default:
      return "Ready to push";
  }
}

/** Findings by where they go on the tab. */
function sorted(findings: Finding[]) {
  const live = findings.filter((f) => !f.dismissed);
  const ours = live.filter((f) => !f.pre_existing);
  const kept = ours.filter((f) => f.check === "confirmed");
  return {
    mustFix: kept.filter((f) => f.tier === "must_fix"),
    look: kept.filter((f) => f.tier === "should_fix"),
    disputed: ours.filter((f) => f.check !== "confirmed" && f.tier !== "could_fix"),
    could: ours.filter((f) => f.tier === "could_fix"),
    before: live.filter((f) => f.pre_existing),
    dismissed: findings.filter((f) => f.dismissed),
  };
}

function Fold({ label, note, children }: { label: string; note: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="rv-fold">
      <button
        type="button"
        className="ui-disclosure"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronIcon />
        <b>{label}</b>&nbsp;{note}
      </button>
      {open && <div className="rv-sec">{children}</div>}
    </div>
  );
}

/**
 * The task's Review tab (§30): the verdict and its one action, the
 * must-fix findings, and everything that doesn't block folded below.
 */
export function ReviewView({ task }: { task: TaskView }) {
  const state = useReviews((s) => s.byTask[task.id]);
  const load = useReviews((s) => s.load);
  const toast = useStore((s) => s.toast);
  const at = useAgentTarget(task);
  const failure = useFailure();
  const { fail, clear } = failure;
  const [busy, setBusy] = useState(false);
  const showPane = useStore((s) => s.showPane);
  const setTab = useStore((s) => s.setTab);
  const [edits, edited] = useFixEdits(task.id, state?.record?.started_ms);

  useEffect(() => {
    load(task.id).catch(fail);
  }, [task.id, load, fail]);

  if (!state) return <div className="rv-view" />;
  const record = state.record;
  const groups = sorted(record?.findings ?? []);

  async function review() {
    clear();
    setBusy(true);
    try {
      const started = await api.taskReviewStart(task.id);
      if (started === "nothing") toast("info", "Nothing to review: commit the work first.");
      await load(task.id);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }

  async function fix(ids: string[]) {
    clear();
    setBusy(true);
    try {
      const who = await at.send((paneId) => api.taskReviewFix(task.id, ids, edits, paneId));
      toast("success", `${ids.length === 1 ? "The fix" : `${ids.length} fixes`} sent to ${who}`);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }

  /** Into the agent's box, unsent, and over to it, to finish there. */
  async function draft(f: Finding, pane: PaneInfo) {
    clear();
    setBusy(true);
    try {
      const text = await api.taskReviewFix(task.id, [f.id], edits, pane.id, true);
      if (pane.acp) offerDraft(pane.id, text);
      setTab("terminals");
      showPane(pane.id);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }

  async function dismiss(f: Finding) {
    clear();
    try {
      await api.taskReviewDismiss(task.id, f.id, !f.dismissed);
      await load(task.id);
    } catch (e) {
      fail(e);
    }
  }

  const noAgent = at.running.length === 0;
  const fixLabel = (n: number) =>
    `${noAgent ? "Start an agent with" : "Send"} ${n === 1 ? "the fix" : `the ${n} fixes`}`;
  const sendsTo = at.pane
    ? `Goes to ${paneName(at.pane)}`
    : noAgent && !at.stuck
      ? "Starts an agent with it"
      : "";
  const target = at.pane;
  const item = (f: Finding, open = false, canFix = true) => (
    <ReviewFinding
      key={f.id}
      f={f}
      open={open}
      busy={busy}
      edit={edits[f.id]}
      onEdit={(t) => edited(f.id, t)}
      onFix={canFix && !at.stuck ? () => void fix([f.id]) : null}
      onDraft={canFix && target ? () => void draft(f, target) : null}
      sendLabel={noAgent ? "Start with fix" : "Send fix"}
      sendsTo={sendsTo}
      onDismiss={() => void dismiss(f)}
    />
  );

  const reviewButton = (primary: boolean, label: string) => (
    <button
      className={`ui-button${primary ? " ui-button-primary" : ""}`}
      disabled={busy || (state.verdict === "none" && state.unreviewed.length === 0)}
      onClick={() => void review()}
    >
      <BusyLabel busy={busy} idle={label} working="Starting…" />
    </button>
  );

  let action: ReactNode = null;
  switch (state.verdict) {
    case "none":
    case "stale":
    case "failed":
      action = reviewButton(true, "Review");
      break;
    case "blocked":
      action = (
        <>
          <AgentTargetFields task={task} at={at} disabled={busy} />
          <button
            className="ui-button ui-button-primary"
            disabled={busy || at.stuck}
            title={at.stuck ? "Install an agent CLI first" : undefined}
            onClick={() => void fix(groups.mustFix.map((f) => f.id))}
          >
            {fixLabel(groups.mustFix.length)}
          </button>
        </>
      );
      break;
    case "look":
    case "clean":
      action = reviewButton(false, "Review again");
      break;
  }

  const p = state.progress;
  const newCount = record?.findings.filter((f) => f.new && !f.dismissed).length ?? 0;

  return (
    <div className="rv-view">
      <div className="rv-verdict">
        {state.verdict === "reviewing" && <span className="ui-live-dot" />}
        <h3>{heading(state)}</h3>
        {record && state.verdict !== "reviewing" && RISK_CLS[record.risk] && (
          <span className={`${RISK_CLS[record.risk]} rv-pill`}>Risk {record.risk}</span>
        )}
        <div className="rv-grow">{action}</div>
      </div>

      <p className="rv-meta">
        {p ? (
          <>
            Started <Ago since={new Date(p.started_ms).toISOString()} />
          </>
        ) : record && record.repos.length > 0 ? (
          <>
            At{" "}
            {record.repos.map((r, i) => (
              <span key={r.checkout_id}>
                {i > 0 && " · "}
                <b>
                  {r.repo} {short(r.to)}
                </b>
              </span>
            ))}{" "}
            · <Ago since={new Date(record.finished_ms || record.started_ms).toISOString()} />
            {record.risk_why.length > 0 && ` · risk: ${record.risk_why.join(", ")}`}
          </>
        ) : state.unreviewed.length > 0 ? (
          `Commits in ${state.unreviewed.join(" and ")}. Layer reads them against the ticket, and a verifier checks each finding.`
        ) : (
          "Commit the work, then review it here before you push."
        )}
      </p>

      {p && <ReviewSteps progress={p} />}

      <ErrorMessage>{failure.error}</ErrorMessage>
      {state.verdict === "failed" && record?.error && <ErrorMessage>{record.error}</ErrorMessage>}
      {state.verdict !== "failed" && record?.error && (
        <p className="ui-tint-warn error-message">Part of the review failed: {record.error}</p>
      )}
      {state.held && (
        <p className="ui-tint-warn error-message">
          Five reviews in a row ran by themselves. The next one waits for you: press Review.
        </p>
      )}
      {state.stale.length > 1 && (
        <p className="rv-meta">
          {state.stale
            .map((s) => `${s.repo}: ${plural(s.commits_since, "commit")} since ${s.reviewed}`)
            .join(" · ")}
        </p>
      )}
      {state.uncommitted > 0 && (
        <p className="rv-meta">
          {plural(state.uncommitted, "file has", "files have")} uncommitted changes. A review
          doesn't see them, and a push doesn't send them.
        </p>
      )}

      {record && (record.fixed.length > 0 || newCount > 0 || record.rejected > 0) && (
        <div className="rv-since">
          {record.fixed.length > 0 && (
            <span className="ui-status ui-status-ok" title={record.fixed.join("\n")}>
              {record.fixed.length} fixed
            </span>
          )}
          {newCount > 0 && <span className="ui-chip">{newCount} new</span>}
          {record.rejected > 0 && (
            <span className="ui-chip" title="The verifiers checked these and disproved them">
              {record.rejected} disproved
            </span>
          )}
        </div>
      )}

      {record?.summary && <p className="rv-summary rv-read">{record.summary}</p>}

      {groups.mustFix.length > 0 && (
        <div className="rv-sec">{groups.mustFix.map((f, i) => item(f, i === 0))}</div>
      )}

      <div className="rv-folds">
        {groups.look.length > 0 && (
          <Fold label="Worth a look" note={String(groups.look.length)}>
            {groups.look.map((f) => item(f))}
          </Fold>
        )}
        {groups.disputed.length > 0 && (
          <Fold label="Disputed" note={`${groups.disputed.length} · doesn't block`}>
            {groups.disputed.map((f) => item(f))}
          </Fold>
        )}
        {groups.could.length > 0 && (
          <Fold label="Could fix" note={String(groups.could.length)}>
            {groups.could.map((f) => item(f))}
          </Fold>
        )}
        {groups.before.length > 0 && (
          <Fold label="Was there before" note={`${groups.before.length} · doesn't block`}>
            {groups.before.map((f) => item(f))}
          </Fold>
        )}
        {groups.dismissed.length > 0 && (
          <Fold label="Dismissed" note={String(groups.dismissed.length)}>
            {groups.dismissed.map((f) => item(f, false, false))}
          </Fold>
        )}
      </div>
    </div>
  );
}
