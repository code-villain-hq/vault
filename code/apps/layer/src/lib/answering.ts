import { create } from "zustand";
import { useStore } from "../store";
import { api } from "./api";
import { useLair } from "./henchman-lair";

/**
 * Where the user is in the cards (HAND-4): kept while they look elsewhere in
 * Layer, so coming back to the Henchman's tab goes on where they left. Held
 * in the view, opening one task closed the cards.
 */
interface Answering {
  open: boolean;
  /** Counts openings: each starts at the card it was opened on. */
  opened: number;
  shown: string | null;
  skipped: string[];
  /** Half-written answers, by card. */
  typed: Record<string, string>;
  /** The Henchman's need whose task was opened from its card. */
  away: { need: string; task: string } | null;
  start: (card: string | null) => void;
  close: () => void;
  show: (card: string | null) => void;
  skip: (card: string) => void;
  type: (card: string, words: string) => void;
  leave: (away: { need: string; task: string } | null) => void;
}

export const useAnswering = create<Answering>((set) => ({
  open: false,
  opened: 0,
  shown: null,
  skipped: [],
  typed: {},
  away: null,
  start: (shown) =>
    set((s) => ({ open: true, opened: s.opened + 1, shown, skipped: [], away: null })),
  close: () => set({ open: false, away: null }),
  show: (shown) => set({ shown }),
  skip: (card) =>
    set((s) => ({ shown: null, skipped: [...s.skipped.filter((id) => id !== card), card] })),
  type: (card, words) => set((s) => ({ typed: { ...s.typed, [card]: words } })),
  leave: (away) => set({ away }),
}));

/**
 * The user sent something to an agent. In the task they opened from a need's
 * card, that is their answer to it (HAND-6): the card is not asked again.
 */
export function replied(paneId: string) {
  const { away, leave } = useAnswering.getState();
  if (!away) return;
  const pane = useStore.getState().panes.find((p) => p.id === paneId);
  if (pane?.kind !== "agent" || pane.task_id !== away.task) return;
  leave(null);
  void api
    .henchmanNeedDone(away.need)
    .then((lair) => useLair.getState().set(lair))
    .catch(() => {});
}
