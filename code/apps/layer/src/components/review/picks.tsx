import { type ReactNode, useEffect, useRef, useState } from "react";
import { wantsWork } from "../../lib/reviews";
import type { ReviewFinding as Finding } from "../../lib/types-review";
import { awaiting } from "./sentFixes";

/**
 * The findings picked to send together (REVW-9), by id. Like the edits,
 * they outlive the tab (Edit in chat unmounts it) and belong to one review.
 * `null` is "not touched": the must-fix ones, as Send the fixes always sent.
 */
const kept = new Map<string, { reviewed: number; ids: string[] | null }>();

export function usePicks(taskId: string, reviewed: number | undefined) {
  const stored = () => {
    const k = kept.get(taskId);
    return k && k.reviewed === reviewed ? k.ids : null;
  };
  const key = `${taskId}:${reviewed ?? ""}`;
  const [ids, setIds] = useState(stored);
  const [at, setAt] = useState(key);
  if (at !== key) {
    setAt(key);
    setIds(stored());
  }
  function set(next: string[] | null) {
    setIds(next);
    if (reviewed !== undefined) kept.set(taskId, { reviewed, ids: next });
  }
  return [ids, set] as const;
}

/**
 * A finding that can still be sent: not dismissed, not answered fixed, and
 * not sent already to an agent that has not answered (REVW-22).
 */
export function canPick(f: Finding): boolean {
  return !f.dismissed && f.answer?.answer !== "fixed" && !awaiting(f);
}

/**
 * What is picked, of `findings`: what the user picked, or, untouched, every
 * must-fix that blocks (REVW-9). `main` is what Pick all picks: every
 * finding the tab asks to have fixed (REVW-24).
 */
export function picksOf(ids: string[] | null, findings: Finding[]) {
  const open = findings.filter(canPick);
  const main = open.filter(wantsWork).map((f) => f.id);
  const picked =
    ids === null
      ? open.filter((f) => wantsWork(f) && f.tier === "must_fix").map((f) => f.id)
      : open.filter((f) => ids.includes(f.id)).map((f) => f.id);
  return { open: open.map((f) => f.id), main, picked };
}

/**
 * The box above the findings: picks every one the tab asks to have fixed,
 * or none, and says how many are picked (REVW-9). What to do with the
 * picked ones stands beside it, whatever the review's state: in the
 * verdict's place it was missing once the review was out of date.
 */
export function PickHead({
  picked,
  main,
  onPick,
  actions,
}: {
  picked: string[];
  main: string[];
  onPick: (ids: string[]) => void;
  actions?: ReactNode;
}) {
  const all = main.length > 0 && main.every((id) => picked.includes(id));
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (box.current) box.current.indeterminate = picked.length > 0 && !all;
  }, [picked.length, all]);
  const inMain = picked.every((id) => main.includes(id));
  return (
    <div className="rv-pickhead">
      <label>
        <input
          ref={box}
          type="checkbox"
          checked={all}
          onChange={() => onPick(all ? [] : [...new Set([...picked, ...main])])}
        />
        {picked.length === 0
          ? "Pick to send several"
          : inMain
            ? `${picked.length} of ${main.length} picked`
            : `${picked.length} picked`}
      </label>
      {picked.length > 0 && !all && main.length > 0 && (
        <>
          <span>·</span>
          <button
            type="button"
            className="ui-link"
            onClick={() => onPick([...new Set([...picked, ...main])])}
          >
            Pick all {main.length}
          </button>
        </>
      )}
      {actions && <div className="rv-pickacts">{actions}</div>}
    </div>
  );
}
