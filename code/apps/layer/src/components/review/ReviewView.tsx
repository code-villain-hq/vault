import { useEffect, useState, type ReactNode } from "react";
import { offerDraft } from "../../lib/acpPool";
import { api } from "../../lib/api";
import { paneName } from "../../lib/derive";
import { answeredFixed, fixParts, useReviews } from "../../lib/reviews";
import type { PaneInfo, TaskView } from "../../lib/types";
import type {
  AgentAnswer,
  ReviewFinding as Finding,
  ReviewRecord,
  ReviewState,
} from "../../lib/types-review";
import { useStore } from "../../store";
import { AgentTargetFields, useAgentTarget } from "../AgentTarget";
import { Ago } from "../Ago";
import { ChevronIcon } from "../icons";
import { BusyLabel, ErrorMessage, useFailure } from "../ui";
import { useFixEdits } from "./fixEdits";
import { DrawDiagram } from "./Flow";
import { AnswerLine, SentLine } from "./lines";
import { PickHead, picksOf, usePicks } from "./picks";
import { ReviewFinding } from "./ReviewFinding";
import { ReviewSteps } from "./ReviewSteps";
import { follow, sentOf, type Following } from "./sentFixes";
import { ReviewSummary } from "./Summary";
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
      return s.unreviewed.length > 0 ? "Not reviewed yet" : "Nothing to review";
    case "reviewing":
      return "Reviewing";
    case "failed":
      return "The review failed";
    case "stale": {
      const first = s.stale[0];
      if (!first) return "Out of date: a repository has commits the review left out";
      return first.commits_since > 0
        ? `Out of date: ${plural(first.commits_since, "commit")} since ${first.reviewed}`
        : `Out of date: changed since ${first.reviewed}`;
    }
    case "blocked":
      return `${s.must_fix} to fix before you push`;
    case "look":
      return "Worth a look before you push";
    default:
      return "Ready to push";
  }
}

/** Findings by where they go on the tab. One the agent answered fixed leaves its list (REVW-23). */
function sorted(findings: Finding[]) {
  const live = findings.filter((f) => !f.dismissed);
  const waiting = live.filter((f) => !answeredFixed(f));
  const ours = waiting.filter((f) => !f.pre_existing);
  const kept = ours.filter((f) => f.check === "confirmed");
  return {
    mustFix: kept.filter((f) => f.tier === "must_fix"),
    look: kept.filter((f) => f.tier === "should_fix"),
    checked: live.filter(answeredFixed),
    disputed: ours.filter((f) => f.check !== "confirmed" && f.tier !== "could_fix"),
    could: ours.filter((f) => f.tier === "could_fix"),
    before: waiting.filter((f) => f.pre_existing),
    dismissed: findings.filter((f) => f.dismissed),
  };
}

/** Past this many, the bar is three parts, not one mark per finding. */
const MARKS = 24;

/**
 * The tab's count said again in words, over a bar of three parts (REVW-24):
 * the only place a review counts what is fixed.
 */
function Progress({ record }: { record: ReviewRecord }) {
  const { gone, claimed, todo } = fixParts(record);
  const all = gone + claimed + todo;
  if (all === 0) return null;
  const parts: [string, number][] = [
    ["rv-gone", gone],
    ["rv-claim", claimed],
    ["", todo],
  ];
  return (
    <div className="rv-progress">
      <b className="rv-progress-head">
        {gone + claimed} of {all} fixed
      </b>
      <div className="rv-bar-parts" aria-hidden>
        {all <= MARKS
          ? parts.flatMap(([cls, n]) =>
              Array.from({ length: n }, (_, i) => <i key={`${cls}${i}`} className={cls} />),
            )
          : parts.map(([cls, n]) => n > 0 && <i key={cls} className={cls} style={{ flex: n }} />)}
      </div>
      <div className="rv-legend">
        {gone > 0 && (
          <span className="rv-gone" title={record.fixed.join("\n") || undefined}>
            {gone} gone in a later review
          </span>
        )}
        {claimed > 0 && (
          <span className="rv-claim">{claimed} fixed by the agent, Review checks it</span>
        )}
        {todo > 0 && <span>{todo} to do</span>}
        {record.rejected > 0 && (
          <em title="The verifiers checked these and disproved them">
            {record.rejected} disproved
          </em>
        )}
        {record.agreed.length > 0 && (
          <em
            title={`The agent disputed these, and the verifiers agreed:\n${record.agreed.join("\n")}`}
          >
            {record.agreed.length} agreed with the agent
          </em>
        )}
      </div>
    </div>
  );
}

function Fold({
  label,
  note,
  startOpen = false,
  children,
}: {
  label: string;
  note: string;
  startOpen?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(startOpen);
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
  const sent = sentOf(state?.record);
  const [pickIds, setPicks] = usePicks(task.id, state?.record?.started_ms);
  const panes = useStore((s) => s.panes);
  const sentPane = panes.find((p) => p.id === sent?.paneId);

  useEffect(() => {
    load(task.id).catch(fail);
  }, [task.id, load, fail]);

  if (!state) return <div className="rv-view" />;
  const record = state.record;
  const groups = sorted(record?.findings ?? []);
  // Picked to send together (REVW-9): untouched, the must-fix ones.
  const picks = picksOf(pickIds, record?.findings ?? []);
  const showPicks = picks.open.length >= 2 && state.verdict !== "reviewing";
  const n = picks.picked.length;

  async function review() {
    clear();
    setBusy(true);
    try {
      const started = await api.taskReviewStart(task.id);
      if (started === "nothing")
        toast("info", "Nothing to review: nothing has changed since the branch point.");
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
      await at.send((paneId) => api.taskReviewFix(task.id, ids, edits, paneId));
      // The record says where they went (REVW-22), whatever closes meanwhile.
      await load(task.id);
      // What was sent is no longer picked; the rest stay as they were.
      setPicks(picks.picked.filter((id) => !ids.includes(id)));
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

  async function dismissPicked() {
    clear();
    try {
      for (const id of picks.picked) await api.taskReviewDismiss(task.id, id, true);
      setPicks([]);
      await load(task.id);
    } catch (e) {
      fail(e);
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
  // Once the review is finished; a commit makes it out of date, and the
  // line stays so you know what the next review will find.
  const stale = state.verdict === "stale";
  const following: Following | null =
    sent &&
    (stale || state.verdict === "blocked" || state.verdict === "look" || state.verdict === "clean")
      ? follow(sent, sentPane)
      : null;
  // What agents answered on the tab (REVW-23), newest last.
  const answers = (record?.findings ?? [])
    .flatMap((f) => (!f.dismissed && f.answer ? [f.answer] : []))
    .sort((a, b) => a.at_ms - b.at_ms);
  const lastAnswer = answers[answers.length - 1];
  const answerPane = panes.find((p) => p.id === lastAnswer?.pane_id) ?? sentPane;
  const nameOf = (a: AgentAnswer) => {
    const pane = panes.find((p) => p.id === a.pane_id);
    return pane ? paneName(pane) : a.agent;
  };
  // Named as the picker names it while it runs, as it was named once it's gone.
  const sentName = (f: Finding) => {
    const pane = panes.find((p) => p.id === f.sent?.pane_id);
    return pane ? paneName(pane) : (f.sent?.agent ?? null);
  };
  const answering = following === "working" || following === "asking";
  const answered = new Set((record?.findings ?? []).filter((f) => f.answer).map((f) => f.id));
  const openAgent = (pane: PaneInfo | undefined) =>
    pane
      ? () => {
          setTab("terminals");
          showPane(pane.id);
        }
      : null;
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
      sentName={f.sent ? sentName(f) : null}
      nameOf={nameOf}
      onDismiss={() => void dismiss(f)}
      pick={
        showPicks
          ? {
              on: picks.picked.includes(f.id),
              can: picks.open.includes(f.id),
              onChange: (on) =>
                setPicks(on ? [...picks.picked, f.id] : picks.picked.filter((id) => id !== f.id)),
            }
          : undefined
      }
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

  const sendAll = (label: string, primary: boolean) => (
    <>
      <AgentTargetFields task={task} at={at} disabled={busy} />
      <button
        className={`ui-button${primary ? " ui-button-primary" : ""}`}
        disabled={busy || at.stuck}
        title={at.stuck ? "Install an agent CLI first" : undefined}
        onClick={() => void fix(picks.picked)}
      >
        {label}
      </button>
    </>
  );
  const toPrs = (primary: boolean) => (
    <button
      className={`ui-button${primary ? " ui-button-primary" : ""}`}
      onClick={() => setTab("pr")}
    >
      Pull requests →
    </button>
  );

  // Review again is in every finished state; it leads only once the agent
  // has answered the fixes without a commit (REVW-1, REVW-22).
  let action: ReactNode = null;
  switch (state.verdict) {
    case "none":
    case "stale":
    case "failed":
      action = reviewButton(n === 0, "Review");
      break;
    case "blocked":
      // Once the agent answered, Review again leads, so the verifier reads it.
      action = reviewButton(!answering && n === 0, "Review again");
      break;
    case "look":
    case "clean":
      action = (
        <>
          {reviewButton(false, "Review again")}
          {n === 0 && toPrs(state.verdict === "clean")}
        </>
      );
      break;
  }
  // What to do with the picked ones (REVW-9).
  const again = !noAgent && picks.picked.every((id) => answered.has(id));
  const pickActions = n > 0 && state.verdict !== "reviewing" && (
    <>
      <button className="ui-button" disabled={busy} onClick={() => void dismissPicked()}>
        Dismiss {n === 1 ? "it" : n}
      </button>
      {sendAll(again ? "Send again" : fixLabel(n), true)}
    </>
  );

  const p = state.progress;
  const todo = [...groups.mustFix, ...groups.look];

  return (
    <div className="rv-view">
      <div className="rv-verdict">
        {state.verdict === "reviewing" && <span className="ui-live-dot" />}
        <h3>{heading(state)}</h3>
        {record && state.verdict !== "reviewing" && RISK_CLS[record.risk] && (
          <span className={`${RISK_CLS[record.risk]} rv-pill`}>Risk {record.risk}</span>
        )}
        <div className="rv-grow">
          {action && <DrawDiagram disabled={busy} />}
          {action}
        </div>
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
                  {r.repo} {r.uncommitted ? `${short(r.head)} + uncommitted` : short(r.to)}
                </b>
              </span>
            ))}{" "}
            · <Ago since={new Date(record.finished_ms || record.started_ms).toISOString()} />
            {record.risk_why.length > 0 && ` · risk: ${record.risk_why.join(", ")}`}
          </>
        ) : state.unreviewed.length > 0 ? (
          `Work in ${state.unreviewed.join(" and ")}, committed or not. Layer reads it against the ticket, and a verifier checks each finding.`
        ) : (
          "Nothing has changed since the branch point yet."
        )}
      </p>

      {p && <ReviewSteps progress={p} />}

      {lastAnswer && !answering && state.verdict !== "reviewing" ? (
        <AnswerLine
          answers={answers}
          name={nameOf(lastAnswer)}
          stale={stale}
          onOpen={openAgent(answerPane)}
        />
      ) : (
        following &&
        sent && (
          <SentLine
            sent={sent}
            name={sentPane ? paneName(sentPane) : sent.name}
            following={following}
            since={sentPane?.activity_since}
            stale={stale}
            onOpen={openAgent(sentPane)}
          />
        )
      )}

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
            .map(
              (s) =>
                `${s.repo}: ${s.commits_since > 0 ? plural(s.commits_since, "commit") : "changed"} since ${s.reviewed}`,
            )
            .join(" · ")}
        </p>
      )}
      {state.uncommitted > 0 && (
        <p className="rv-meta">
          {plural(state.uncommitted, "file has", "files have")} uncommitted changes. Review reads
          them, but a push doesn't send them until they're committed.
        </p>
      )}

      {record && state.verdict !== "reviewing" && <Progress record={record} />}

      <ReviewSummary record={record} />

      {showPicks && (
        <PickHead picked={picks.picked} main={picks.main} onPick={setPicks} actions={pickActions} />
      )}

      {/* What is still to do stands open, never folded (REVW-24). */}
      {todo.length > 0 && (
        <>
          <p className="rv-sechead">
            <b>To do</b> · {todo.length}
          </p>
          <div className="rv-sec">
            {todo.map((f, i) => item(f, i === 0 && f.tier === "must_fix"))}
          </div>
        </>
      )}

      {groups.checked.length > 0 && (
        <>
          <p className="rv-sechead">
            <b>Fixed, not checked yet</b> · {groups.checked.length}
          </p>
          <div className="rv-sec rv-checked">{groups.checked.map((f) => item(f))}</div>
        </>
      )}

      <div className="rv-folds">
        {groups.disputed.length > 0 && (
          <Fold
            key={state.verdict === "look" && groups.look.length === 0 ? "about" : "aside"}
            label="Disputed"
            note={`${groups.disputed.length} · doesn't block`}
            // Worth a look for a disputed finding alone: it is what the heading is about.
            startOpen={state.verdict === "look" && groups.look.length === 0}
          >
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
