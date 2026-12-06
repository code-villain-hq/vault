import type { PaneInfo } from "../../lib/types";
import type { ReviewFinding, ReviewRecord } from "../../lib/types-review";

/** Fixes sent to an agent from one review (REVW-22), the last time any were. */
export interface SentFixes {
  paneId: string;
  /** The agent's name then: the pane may be gone when it is shown. */
  name: string;
  ids: string[];
  /** When they were sent, in ms. */
  at: number;
}

/**
 * Sent to an agent that has not answered since (REVW-22): it says Sent, and
 * is not sent again until the agent answers or a new review finds it.
 */
export function awaiting(f: ReviewFinding): boolean {
  if (!f.sent) return false;
  return !f.answer || f.answer.at_ms < f.sent.at_ms;
}

/**
 * The last fixes sent from this review, as the record keeps them: every
 * finding that went to the same agent. Kept in the window only, they were
 * forgotten when it closed, and the tab offered to send them again.
 */
export function sentOf(record: ReviewRecord | null | undefined): SentFixes | null {
  const sends = (record?.findings ?? []).flatMap((f) => (f.sent ? [{ id: f.id, ...f.sent }] : []));
  if (sends.length === 0) return null;
  const last = sends.reduce((a, b) => (b.at_ms > a.at_ms ? b : a));
  return {
    paneId: last.pane_id,
    name: last.agent,
    ids: sends.filter((s) => s.pane_id === last.pane_id).map((s) => s.id),
    at: last.at_ms,
  };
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
