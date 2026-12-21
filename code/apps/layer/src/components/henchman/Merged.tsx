import { useState } from "react";
import { api, errMessage } from "../../lib/api";
import type { MergedRow } from "../../lib/merged";
import { useStore } from "../../store";
import { BusyLabel, ErrorMessage, Modal, useFailure } from "../ui";

/**
 * The tasks that merged before Layer finished tasks by itself (TASK-24):
 * finished together, once the user has seen which. They are finished one at
 * a time, each checked again by the backend, and one that can't be stays in
 * the list with why.
 */
export function MergedDialog({ rows, onClose }: { rows: MergedRow[]; onClose: () => void }) {
  const select = useStore((s) => s.select);
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPanes = useStore((s) => s.refreshPanes);
  // What the user unticked, so one that turns ready meanwhile is ticked too.
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set());
  const [refused, setRefused] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<{ at: number; of: number } | null>(null);
  const failure = useFailure();

  const ready = rows.filter((r) => r.state === "ready");
  const others = rows.filter((r) => r.state !== "ready");
  const picked = ready.filter((r) => !left.has(r.task_id));

  async function finish() {
    failure.clear();
    setRefused({});
    // One at a time: each removes worktrees, and asks GitHub and Jira.
    for (const [i, r] of picked.entries()) {
      setBusy({ at: i + 1, of: picked.length });
      let why: string | null;
      try {
        why = await api.finishMergedTask(r.task_id);
      } catch (e) {
        why = errMessage(e);
      }
      if (why) setRefused((was) => ({ ...was, [r.task_id]: why }));
    }
    setBusy(null);
    try {
      await Promise.all([refreshTasks(), refreshPanes()]);
    } catch (e) {
      failure.fail(e);
    }
  }

  async function keep(r: MergedRow) {
    failure.clear();
    try {
      await api.keepMergedTask(r.task_id);
    } catch (e) {
      failure.fail(e);
    }
  }

  function toggle(id: string, on: boolean) {
    const next = new Set(left);
    if (on) next.delete(id);
    else next.add(id);
    setLeft(next);
  }

  const actions = (r: MergedRow) => (
    <div className="merged-acts">
      <button
        className="ui-link"
        disabled={!!busy}
        onClick={() => {
          select(r.task_id);
          onClose();
        }}
      >
        Open
      </button>
      <button
        className="ui-link"
        disabled={!!busy}
        title="Keep the task, and don't ask about it again"
        onClick={() => void keep(r)}
      >
        Keep
      </button>
    </div>
  );

  return (
    <Modal
      title="Merged tasks"
      wide
      tall
      // Not dismissable mid-flight: closing would only hide that it runs.
      onClose={() => {
        if (!busy) onClose();
      }}
      footer={
        <button
          className="ui-button ui-button-primary"
          disabled={!!busy || picked.length === 0}
          onClick={() => void finish()}
        >
          <BusyLabel
            busy={!!busy}
            idle={`Finish ${picked.length} ${picked.length === 1 ? "task" : "tasks"}`}
            working={busy ? `Finishing ${busy.at} of ${busy.of}…` : ""}
          />
        </button>
      }
    >
      <div className="cleanup-intro">
        Every pull request in these merged before Layer could finish them. Finishing stops a task's
        agents, removes its worktrees and its merged local branches, and closes its ticket when
        there is one clear way to.
      </div>
      {rows.length === 0 && <div className="muted">None left.</div>}
      {ready.length > 0 && (
        <div className="cleanup-section">
          <h4>Nothing left in them</h4>
          {ready.map((r) => (
            <div key={r.task_id} className="merged-row">
              <label className="cleanup-item">
                <input
                  type="checkbox"
                  aria-label={r.task.name}
                  disabled={!!busy}
                  checked={!left.has(r.task_id)}
                  onChange={(e) => toggle(r.task_id, e.target.checked)}
                />
                <div className="cleanup-text">
                  <div className="cleanup-title">{r.task.name}</div>
                  {refused[r.task_id] && <div className="cleanup-detail">{refused[r.task_id]}</div>}
                </div>
              </label>
              {actions(r)}
            </div>
          ))}
        </div>
      )}
      {others.length > 0 && (
        <div className="cleanup-section">
          <h4>Not yet: look at these first</h4>
          {others.map((r) => (
            <div key={r.task_id} className="merged-row">
              <div className="cleanup-text">
                <div className="cleanup-title">{r.task.name}</div>
                <div className="cleanup-detail">{r.why}</div>
              </div>
              {actions(r)}
            </div>
          ))}
        </div>
      )}
      <ErrorMessage>{failure.error}</ErrorMessage>
    </Modal>
  );
}
