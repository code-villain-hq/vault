import { create } from "zustand";
import { paneName } from "../../lib/derive";
import type { PaneInfo } from "../../lib/types";

/** Fixes sent to an agent from one review (REVW-22). */
export interface SentFixes {
  /** The review they came from, by its start time: a new review forgets them. */
  reviewed: number;
  paneId: string;
  /** The agent's name then: the pane may be gone when it is shown. */
  name: string;
  ids: string[];
  /** When they were sent, in ms. */
  at: number;
}

const useSent = create<{
  byTask: Record<string, SentFixes>;
  mark: (taskId: string, sent: SentFixes) => void;
}>((set) => ({
  byTask: {},
  mark: (taskId, sent) =>
    set((s) => {
      const was = s.byTask[taskId];
      // More fixes to the same agent from the same review add to what it has.
      const ids =
        was && was.reviewed === sent.reviewed && was.paneId === sent.paneId
          ? [...new Set([...was.ids, ...sent.ids])]
          : sent.ids;
      return { byTask: { ...s.byTask, [taskId]: { ...sent, ids } } };
    }),
}));

/**
 * What this review's fixes went to, kept outside the tab so switching to the
 * agent and back keeps it, as `useFixEdits` keeps the edits.
 */
export function useSentFixes(taskId: string, reviewed: number | undefined) {
  const kept = useSent((s) => s.byTask[taskId]);
  const mark = useSent((s) => s.mark);
  const sent = kept && reviewed !== undefined && kept.reviewed === reviewed ? kept : null;
  function sentTo(pane: PaneInfo, ids: string[]) {
    if (reviewed === undefined) return;
    mark(taskId, { reviewed, paneId: pane.id, name: paneName(pane), ids, at: Date.now() });
  }
  return [sent, sentTo] as const;
}

/** Where the agent that has the fixes is, as far as Layer can tell. */
export type Following = "working" | "asking" | "answered" | "gone";

export function follow(sent: SentFixes, pane: PaneInfo | undefined): Following {
  if (!pane || !pane.running) return "gone";
  if (pane.activity === "working") return "working";
  // Not started on them yet: its last change came before they arrived.
  if (Date.parse(pane.activity_since) <= sent.at) return "working";
  return pane.activity === "asking" ? "asking" : "answered";
}
