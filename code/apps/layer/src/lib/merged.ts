import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { create } from "zustand";
import { api } from "./api";
import type { TaskView } from "./types";

/**
 * A task whose every pull request merged and that is still here
 * (TASK-23, TASK-24). `MergedTask` in `commands/merged_tasks.rs`.
 */
export interface MergedTask {
  task_id: string;
  /** Nothing in the way; work left in it or a finish that failed; an agent at work. */
  state: "ready" | "held" | "busy";
  why: string | null;
  /** It merged before Layer watched it, so Layer asks before finishing it. */
  backlog: boolean;
}

interface MergedStore {
  merged: MergedTask[];
  refresh: () => Promise<void>;
  set: (merged: MergedTask[]) => void;
}

/** Read once, then replaced by each `tasks:merged`, which carries them all. */
export const useMerged = create<MergedStore>((set) => ({
  merged: [],
  refresh: async () => set({ merged: await api.mergedTasks() }),
  set: (merged) => set({ merged }),
}));

export interface MergedRow extends MergedTask {
  task: TaskView;
}

/**
 * What of it is the user's (HEN-5). `held`: each has work to look at, so a
 * row of its own. `backlog`: one row for them all, which opens the list. One
 * that only waits for its agent is Layer's to finish, and is in neither.
 */
export function mergedRows(
  merged: MergedTask[],
  tasks: TaskView[],
): { held: MergedRow[]; backlog: MergedRow[] } {
  const byId = new Map(tasks.map((t) => [t.id, t]));
  const rows = merged.flatMap((m) => {
    const task = byId.get(m.task_id);
    return task ? [{ ...m, task }] : [];
  });
  return {
    held: rows.filter((r) => !r.backlog && r.state === "held"),
    backlog: rows.filter((r) => r.backlog),
  };
}

/** Rows they make in Needs you, for the top bar's count (HEN-1). */
export function mergedCount(merged: MergedTask[], tasks: TaskView[]): number {
  const { held, backlog } = mergedRows(merged, tasks);
  return held.length + (backlog.length > 0 ? 1 : 0);
}

/** Mounted once, by `Watchers.tsx`. */
export function useMergedWatch() {
  useEffect(() => {
    const { refresh, set } = useMerged.getState();
    void refresh().catch(() => {});
    const p = listen<MergedTask[]>("tasks:merged", (e) => set(e.payload));
    return () => {
      void p.then((un) => un());
    };
  }, []);
}
