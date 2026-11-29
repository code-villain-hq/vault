import { create } from "zustand";
import { api } from "./api";
import type { ReviewFinding, ReviewProgress, ReviewRecord, ReviewState } from "./types-review";

/**
 * Each task's review (§30), read when its Review tab or its count needs
 * it, and read again on `review:changed` for a task already read
 * (`Watchers.tsx`). Nothing is polled: a running review reports each step,
 * and what it reads in between comes as `review:progress` (REVW-20).
 */
interface Reviews {
  byTask: Record<string, ReviewState>;
  load: (taskId: string) => Promise<void>;
  changed: (taskId: string) => void;
  progress: (taskId: string, progress: ReviewProgress) => void;
}

export const useReviews = create<Reviews>((set, get) => ({
  byTask: {},
  load: async (taskId) => {
    const state = await api.taskReview(taskId);
    set((s) => ({ byTask: { ...s.byTask, [taskId]: state } }));
  },
  changed: (taskId) => {
    if (taskId in get().byTask)
      void get()
        .load(taskId)
        .catch(() => {});
  },
  progress: (taskId, progress) =>
    set((s) => {
      const state = s.byTask[taskId];
      // Only into a review that is still running: a late report must not
      // bring back the progress of one that has finished.
      if (!state || state.verdict !== "reviewing") return s;
      return { byTask: { ...s.byTask, [taskId]: { ...state, progress } } };
    }),
}));

/** What Layer's review says, as one line with a count, or nothing when it is ready (REVW-14). */
export function reviewSays(r: ReviewState | undefined): { text: string; count: number } | null {
  if (!r) return null;
  const n = (k: number, one: string, many: string) => `${k} ${k === 1 ? one : many}`;
  switch (r.verdict) {
    case "none":
      return r.unreviewed.length > 0
        ? { text: `Not reviewed yet: ${r.unreviewed.join(", ")}`, count: 1 }
        : null;
    case "reviewing":
      return {
        text: `Layer's review is still running${r.progress ? `: ${r.progress.stage}` : ""}`,
        count: 1,
      };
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

/** What the tab asks to have fixed, and counts (REVW-24): an open, confirmed must-fix or worth-a-look. */
export function wantsWork(f: ReviewFinding): boolean {
  return !f.dismissed && !f.pre_existing && f.check === "confirmed" && f.tier !== "could_fix";
}

/**
 * How far the fixing is, as the Review tab counts it (REVW-24): of what the
 * task's reviews asked to have fixed, what a later review no longer found,
 * what the agent answered fixed with a commit in this one (to be checked by
 * the next), and what is still to do.
 */
export function fixParts(r: ReviewRecord): { gone: number; claimed: number; todo: number } {
  const open = r.findings.filter(wantsWork);
  const claimed = open.filter(answeredFixed).length;
  return { gone: r.fixed_total, claimed, todo: open.length - claimed };
}

/** The tab's count: fixed of all (REVW-24). */
export function fixedCount(r: ReviewRecord): { fixed: number; all: number } {
  const { gone, claimed, todo } = fixParts(r);
  return { fixed: gone + claimed, all: gone + claimed + todo };
}

/** The agent answered it fixed, and the next review has not checked it yet (REVW-23). */
export function answeredFixed(f: ReviewFinding): boolean {
  return !f.dismissed && f.answer?.answer === "fixed";
}
