import { useMemo, useState, type ReactNode } from "react";
import { api } from "../../lib/api";
import { cards, type Card } from "../../lib/cards";
import { goTo } from "../../lib/goto";
import { useLair } from "../../lib/henchman-lair";
import { mergedRows, useMerged, type MergedRow } from "../../lib/merged";
import { modeNeedsYou, paneMode, type Mode } from "../../lib/modes";
import { useRoutines } from "../../lib/routines";
import type { TaskView } from "../../lib/types";
import type { RoutineRun } from "../../lib/types-routines";
import { useStore } from "../../store";
import { FinishTask } from "../FinishTask";
import { useFailure } from "../ui";
import { MergedDialog } from "./Merged";

export interface Act {
  label: string;
  title?: string;
  run: () => void;
}

/** What the agent that waits needs, as its task's row says it. */
function agentMode(card: Card): Mode | null {
  if (card.kind !== "wait" && card.kind !== "permission") return null;
  const mode = card.wait.pane && !card.wait.finish ? paneMode(card.wait.pane) : null;
  return mode && modeNeedsYou(mode.kind) ? mode : null;
}

/**
 * What needs the user, and what can be done about each: one list, drawn as
 * the lair's rows (HEN-5) and as cards (HAND-4).
 */
export function useNeeds(): {
  list: Card[];
  /** What it wants of the user, before the text (HAND-3). */
  word: (card: Card) => string | null;
  /** What it says, in a line. */
  text: (card: Card) => string;
  /** Its actions, the one that settles it first. A decision's is its answer. */
  acts: (card: Card) => Act[];
  /** Open the task or the agent it is about. */
  open: (card: Card) => void;
  failure: ReturnType<typeof useFailure>;
  /** The dialogs its actions open. */
  dialogs: ReactNode;
} {
  const tasks = useStore((s) => s.tasks);
  const panes = useStore((s) => s.panes);
  const waitingPanes = useStore((s) => s.waiting);
  const agents = useStore((s) => s.agents);
  const prs = useStore((s) => s.prs);
  const select = useStore((s) => s.select);
  const lair = useLair((s) => s.lair);
  const setLair = useLair((s) => s.set);
  const routines = useRoutines((s) => s.routines);
  const merged = useMerged((s) => s.merged);
  const { held, backlog } = useMemo(() => mergedRows(merged, tasks), [merged, tasks]);
  const [finishing, setFinishing] = useState<TaskView | null>(null);
  const [landed, setLanded] = useState(false);
  const [going, setGoing] = useState<string | null>(null);
  const failure = useFailure();

  const needs = lair?.needs;
  const runs = routines?.runs;
  const list = useMemo(
    () =>
      cards({
        tasks,
        panes,
        waitingPanes,
        agents,
        prs,
        needs: needs ?? [],
        runs: runs ?? [],
        held,
        backlog,
      }),
    [tasks, panes, waitingPanes, agents, prs, needs, runs, held, backlog],
  );

  async function attempt(work: () => Promise<unknown>) {
    failure.clear();
    try {
      await work();
    } catch (e) {
      failure.fail(e);
    }
  }

  async function goOn(run: RoutineRun) {
    setGoing(run.id);
    await attempt(() => api.routineGoOn(run.id));
    setGoing(null);
  }

  const keep = (row: MergedRow) => attempt(() => api.keepMergedTask(row.task_id));

  function open(card: Card) {
    switch (card.kind) {
      case "decision": {
        const { paneId, task } = card.decision;
        // One not put back yet is reopened from its task.
        if (panes.some((p) => p.id === paneId)) goTo(`pane:${task.id}:${paneId}`);
        else select(task.id);
        return;
      }
      case "plan": {
        const task = tasks.find((t) => t.id === card.run.task_id);
        if (task) select(task.id);
        else failure.fail(new Error("Its task is gone."));
        return;
      }
      case "need":
        if (card.need.taskId) select(card.need.taskId);
        return;
      case "permission":
      case "wait":
        if (card.wait.pane) goTo(`pane:${card.wait.pane.task_id}:${card.wait.pane.id}`);
        else if (card.wait.task) select(card.wait.task.id);
        return;
      case "held":
        select(card.row.task_id);
        return;
      case "backlog":
        setLanded(true);
    }
  }

  function word(card: Card): string | null {
    if (card.kind === "decision") return "Decide:";
    return agentMode(card)?.word ?? null;
  }

  function text(card: Card): string {
    switch (card.kind) {
      case "decision":
        return card.decision.hand.text;
      case "plan": {
        const { run } = card;
        const name = routines?.routines.find((r) => r.id === run.routine_id)?.name ?? "a routine";
        const what = `${run.state === "plan" ? "Plan ready" : "Asks you"} · ${name}`;
        return run.said ? `${what}: ${run.said}` : what;
      }
      case "need":
        return card.need.text;
      case "permission":
      case "wait":
        return agentMode(card)?.text ?? card.wait.why;
      case "held":
        return `Merged, not finished. ${card.row.why ?? ""}`;
      case "backlog": {
        const n = card.rows.length;
        return `${n} ${n === 1 ? "task" : "tasks"} merged before Layer could finish them.`;
      }
    }
  }

  function acts(card: Card): Act[] {
    const opens: Act = { label: "Open", run: () => open(card) };
    switch (card.kind) {
      case "decision":
      case "permission":
        return [opens];
      case "plan": {
        const { run } = card;
        if (run.state !== "plan") return [opens];
        const label = going === run.id ? "Going on…" : "Go on";
        return [{ label, run: () => void goOn(run) }, opens];
      }
      case "need": {
        const done: Act = {
          label: "Done",
          title: "Done, or not yours: it leaves the lair",
          run: () => void attempt(async () => setLair(await api.henchmanNeedDone(card.need.id))),
        };
        return card.need.taskId ? [opens, done] : [done];
      }
      case "wait": {
        const { task, finish } = card.wait;
        return finish && task ? [{ label: "Finish", run: () => setFinishing(task) }] : [opens];
      }
      case "held":
        return [opens, { label: "Keep", run: () => void keep(card.row) }];
      case "backlog":
        return [{ label: "Review", run: () => open(card) }];
    }
  }

  const dialogs = (
    <>
      {finishing && <FinishTask task={finishing} onClose={() => setFinishing(null)} />}
      {landed && <MergedDialog rows={backlog} onClose={() => setLanded(false)} />}
    </>
  );
  return { list, word, text, acts, open, failure, dialogs };
}
