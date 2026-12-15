import { useEffect, useState } from "react";
import { api, errMessage, failureText } from "../lib/api";
import { taskTotals } from "../lib/derive";
import type { JiraTransition, TaskView } from "../lib/types";
import { useStore } from "../store";
import { flowOf, mergedTransition } from "./TicketFlow";
import { ErrorMessage, Field, Modal, useFailure } from "./ui";

/**
 * Put away a task whose pull requests have all merged: its terminals, its
 * worktrees, its local branches, and its ticket.
 *
 * Merged tasks were left to pile up, each worktree with its dependencies
 * installed, until someone deleted them one by one — and then the ticket was
 * still in review on the board.
 */
export function FinishTask({ task, onClose }: { task: TaskView; onClose: () => void }) {
  // Only Jira has transitions to offer; a GitHub issue closes with its pull request (TKT-18).
  const jiraConnected = useStore((s) => s.settings?.tracker === "jira");
  const paneCount = useStore((s) => s.panes.filter((p) => p.task_id === task.id).length);
  const rows = useStore((s) => s.prs[task.id]);
  // The task as it is now: the one passed in is from when Finish was clicked,
  // and its git status can be minutes old.
  const stored = useStore((s) => s.tasks.find((t) => t.id === task.id));
  const live = stored ?? task;
  // Once the task has been in the list, its leaving the list means it is put
  // away (by this dialog, the automatic finish or an agent): nothing is left
  // to ask, and a "Not found" for it would only be noise.
  const [seen, setSeen] = useState(!!stored);
  useEffect(() => {
    if (stored) setSeen(true);
  }, [stored]);
  const refreshTaskPrs = useStore((s) => s.refreshTaskPrs);
  const selected = useStore((s) => s.selectedTask);
  const select = useStore((s) => s.select);
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPanes = useStore((s) => s.refreshPanes);
  const toast = useStore((s) => s.toast);
  // Fails in the dialog while the task is still there. A ticket that would
  // not move after the task is gone has no dialog left: the top bar (NOTE-6).
  const fail = useStore((s) => s.fail);
  const failure = useFailure();

  const key = jiraConnected ? task.issue_key : null;
  const [done, setDone] = useState<JiraTransition[] | null>(key ? null : []);
  const [ticketError, setTicketError] = useState<string | null>(null);
  const [transition, setTransition] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirmedRows, setConfirmedRows] = useState(rows ?? []);
  // What git refused to remove on the last try, and whether the person is now
  // being asked to discard it (TASK-8).
  const [stuck, setStuck] = useState<{ repo: string; detail: string }[]>([]);
  const [discarding, setDiscarding] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  // The sidebar's status is cached; read it again so the warning is true.
  useEffect(() => {
    void refreshTasks();
  }, [refreshTasks]);

  useEffect(() => {
    if (seen && !stored && !busy) {
      if (selected === task.id) select(null);
      onClose();
    }
  }, [seen, stored, busy, selected, select, task.id, onClose]);

  async function refreshProof() {
    setRefreshing(true);
    failure.clear();
    try {
      await refreshTaskPrs(task.id);
      // Adopted as what the person now sees. The backend still checks the
      // merged heads again before it removes anything.
      setConfirmedRows(useStore.getState().prs[task.id] ?? []);
    } catch (e) {
      failure.fail(e);
    } finally {
      setRefreshing(false);
    }
  }

  useEffect(() => {
    if (!key) return;
    let stop = false;
    api
      .jiraTransitions(key)
      .then((all) => {
        if (stop) return;
        // By category, never by name: "Done", "Closed" and "Erledigt" are all
        // the same place on some board.
        const to = all.filter((t) => t.to_category === "done");
        setDone(to);
        // Picked for you only when it is known: the status chosen for merged
        // work in its project (TKT-8), or the only done one. Won't Do,
        // Duplicate and Cancelled are done too, and first in the list closed
        // a merged ticket as Won't Do.
        setTransition(mergedTransition(to, flowOf(useStore.getState().settings, key))?.id ?? "");
      })
      .catch((e) => {
        if (stop) return;
        setDone([]);
        setTicketError(errMessage(e));
      });
    return () => {
      stop = true;
    };
  }, [key]);

  // Work the merged PRs do not cover: committed after one landed, or in a
  // repo that never had one. Its branch is kept, and it is worth saying so
  // before rather than after.
  const uncovered = (rows ?? []).filter((r) => r.changed > 0);
  const landed = Object.fromEntries(
    confirmedRows
      .filter((r) => r.pr?.merged && r.pr.head_sha)
      .map((r) => [r.checkout_id, r.pr!.head_sha]),
  );
  const totals = taskTotals(live);
  const edited = totals.dirty + totals.staged;
  const repos = task.checkouts.map((c) => {
    const source = rows?.find((r) => r.checkout_id === c.id)?.source;
    return source ? `${c.project_name} · ${source}` : c.project_name;
  });
  const unreadable = (rows ?? []).filter((r) => r.error);
  const proofChanged =
    Object.keys(landed).length === 0 ||
    Object.entries(landed).some(
      ([id, sha]) =>
        !rows?.some((r) => r.checkout_id === id && r.pr?.merged && r.pr.head_sha === sha),
    );

  async function finish(force = false) {
    setBusy(true);
    failure.clear();
    try {
      const out = await api.finishTask(task.id, transition || null, landed, force);
      await Promise.all([refreshTasks(), refreshPanes()]);
      const refused = out.repos
        .filter((r) => !r.ok)
        .map((r) => ({ repo: r.repo, detail: r.detail }));
      // The task is kept, so the dialog is too: the reason stays in it, with
      // the way out — commit, or discard on a second confirm.
      if (refused.length > 0) {
        setStuck(refused);
        setDiscarding(false);
        setBusy(false);
        return;
      }
      // The task leaving the sidebar says it finished (NOTE-7).
      if (selected === task.id) select(null);
      if (out.ticket_error) fail(`Couldn't move ${key}: ${out.ticket_error}`);
      const kept = out.branches.filter((b) => !b.ok);
      // The dialog closes, so a branch kept has nowhere else to be said.
      if (kept.length > 0) {
        toast(
          "info",
          `Branch ${task.branch} was kept in ${kept.map((b) => `${b.repo} (${b.detail})`).join(", ")}`,
        );
      }
      onClose();
    } catch (e) {
      // Read the list again: if the task is gone, something else finished it
      // and the effect above closes the dialog; otherwise say what failed.
      await refreshTasks();
      if (!useStore.getState().tasks.some((t) => t.id === task.id)) {
        if (selected === task.id) select(null);
        onClose();
        return;
      }
      failure.fail(e);
      setBusy(false);
    }
  }

  return (
    <Modal
      title={`Finish ${task.issue_key ?? task.name}`}
      onClose={() => !busy && onClose()}
      footer={
        <>
          <button className="ui-button" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button
            className="ui-button ui-button-primary"
            disabled={busy || done === null || proofChanged || unreadable.length > 0}
            onClick={() => void finish()}
          >
            {busy ? "Finishing…" : stuck.length > 0 ? "Try again" : "Finish task"}
          </button>
        </>
      }
    >
      <p
        className="muted"
        style={{ marginTop: 0, lineHeight: 1.55, fontSize: "var(--type-ui-small-size)" }}
      >
        {unreadable.length > 0 ? (
          <>
            Layer could not read the pull requests of {unreadable.map((r) => r.repo).join(", ")}:{" "}
            {unreadable[0]?.error}.{" "}
            <button className="ui-link" disabled={refreshing} onClick={() => void refreshProof()}>
              {refreshing ? "Refreshing…" : "Refresh pull requests"}
            </button>
          </>
        ) : proofChanged ? (
          <>
            The pull requests are not the ones shown when you opened this dialog, or none of them
            shows as merged now.{" "}
            <button className="ui-link" disabled={refreshing} onClick={() => void refreshProof()}>
              {refreshing ? "Refreshing…" : "Refresh pull requests"}
            </button>
          </>
        ) : (
          <>
            Every pull request for <code>{task.branch}</code> has merged. This puts the task away:
          </>
        )}
      </p>
      <ul className="finish-list">
        {paneCount > 0 && (
          <li>
            Stops its {paneCount} terminal{paneCount === 1 ? "" : "s"}.
          </li>
        )}
        <li>
          Removes the worktree{repos.length === 1 ? "" : "s"} for {repos.join(", ")}, and the task
          folder.
        </li>
        <li>
          Deletes the local branch <code>{task.branch}</code> in each repository. The pull requests
          and what they landed stay on GitHub.
        </li>
      </ul>

      {uncovered.length > 0 && (
        <div className="confirm-detail" style={{ marginBottom: 12 }}>
          {uncovered.map((r) => r.repo).join(", ")} {uncovered.length === 1 ? "has" : "have"} work
          no merged pull request covers. The worktree still goes, but the branch is kept so the
          commits are not lost.
        </div>
      )}

      {edited > 0 && (
        <div className="confirm-detail" style={{ marginBottom: 12 }}>
          {edited} uncommitted change{edited === 1 ? "" : "s"} since the merge. git will not remove
          a worktree holding them, so the task will be kept until you commit them or choose to
          discard them.
        </div>
      )}

      {stuck.length > 0 && (
        <div className="confirm-detail" style={{ marginBottom: 12 }}>
          <p style={{ margin: 0 }}>
            Kept {task.name}: git won't remove{" "}
            {stuck.map((r) => `${r.repo} (${r.detail})`).join(", ")}. Commit them, or discard them
            and finish.
          </p>
          {discarding ? (
            <p style={{ margin: "8px 0 0" }}>
              Discarding deletes these changes for good. Commits are not touched.{" "}
              <button
                className="ui-button ui-button-danger"
                disabled={busy}
                onClick={() => void finish(true)}
              >
                {busy ? "Finishing…" : "Discard and finish"}
              </button>
            </p>
          ) : (
            <p style={{ margin: "8px 0 0" }}>
              <button className="ui-button" disabled={busy} onClick={() => setDiscarding(true)}>
                Discard changes…
              </button>
            </p>
          )}
        </div>
      )}

      {key && (
        <Field
          label="Ticket"
          hint={
            ticketError
              ? failureText(`Couldn't ask Jira where ${key} can go: ${ticketError}`)
              : done && done.length === 0
                ? `Jira offers no move from here to a done status, so ${key} stays as it is.`
                : done && done.length > 1 && !transition
                  ? `Jira has ${done.length} ways to close ${key} — pick the one that says it landed.`
                  : "Moved only once the worktrees are gone."
          }
        >
          {done === null ? null : (
            <select
              className="ui-field"
              value={transition}
              disabled={busy || done.length === 0}
              onChange={(e) => setTransition(e.target.value)}
            >
              {done.map((t) => (
                <option key={t.id} value={t.id}>
                  Move {key} to {t.to_status}
                  {t.name !== t.to_status ? ` (${t.name})` : ""}
                </option>
              ))}
              <option value="">Leave {key} as it is</option>
            </select>
          )}
        </Field>
      )}
      <ErrorMessage>{failure.error}</ErrorMessage>
    </Modal>
  );
}
