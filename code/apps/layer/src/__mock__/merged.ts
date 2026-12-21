/**
 * Merged tasks (TASK-24) for the mock harness: none, unless the page is
 * opened with `?merged=1`, which lists the world's tasks as merged: the first
 * with a commit left in it, the rest from before Layer watched.
 */
import { emit } from "@tauri-apps/api/event";
import type { MergedTask } from "../lib/merged";
import type { TaskView } from "../lib/types";

type Args = Record<string, unknown>;

export function mergedAnswers(world: { tasks: TaskView[] }) {
  let merged: MergedTask[] = [];
  if (new URLSearchParams(location.search).has("merged")) {
    const lacks =
      "api has 1 commit its merged pull request lacks: 4fd7f18 Return a conflict when the lock is taken.";
    merged = world.tasks.map((t, i) => ({
      task_id: t.id,
      state: i === 0 || i === 2 ? "held" : "ready",
      why: i === 0 || i === 2 ? lacks : null,
      backlog: i > 0,
    }));
  }
  const drop = (id: unknown) => {
    merged = merged.filter((m) => m.task_id !== id);
    void emit("tasks:merged", merged);
  };
  return {
    merged_tasks: () => structuredClone(merged),
    keep_merged_task: (a: Args) => drop(a.taskId),
    finish_merged_task: (a: Args) => {
      const at = world.tasks.findIndex((t) => t.id === a.taskId);
      if (at >= 0) world.tasks.splice(at, 1);
      drop(a.taskId);
      return null;
    },
  };
}
