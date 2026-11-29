import { useState } from "react";

/**
 * The user's words for each finding's fix, by finding id (REVW-21). They
 * outlive the Review tab: Edit in chat switches to the agent, which unmounts
 * the view, and coming back had lost every edit. A review that runs again
 * brings new findings, so its start time keys them.
 */
const kept = new Map<string, { reviewed: number; edits: Record<string, string> }>();

export function useFixEdits(taskId: string, reviewed: number | undefined) {
  const stored = () => {
    const k = kept.get(taskId);
    return k && k.reviewed === reviewed ? k.edits : {};
  };
  const key = `${taskId}:${reviewed ?? ""}`;
  const [edits, setEdits] = useState(stored);
  const [at, setAt] = useState(key);
  if (at !== key) {
    setAt(key);
    setEdits(stored());
  }

  function edited(id: string, text: string | null) {
    setEdits((now) => {
      const next = { ...now };
      if (text === null) delete next[id];
      else next[id] = text;
      if (reviewed !== undefined) kept.set(taskId, { reviewed, edits: next });
      return next;
    });
  }

  return [edits, edited] as const;
}
