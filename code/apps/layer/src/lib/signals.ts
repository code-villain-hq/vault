import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { api } from "./api";
import { readOneOf, write } from "./persist";
import {
  SIGNAL_RANGES,
  type SignalProblem,
  type SignalRange,
  type SignalState,
  type SignalsView,
} from "./types-signals";

/**
 * What Signals shows (§31): read when the app starts and again on each
 * `signals:changed`, which the backend sends after every read (SIG-5).
 * Nothing in the window keeps time; the tab's count comes from here too.
 */
interface Signals {
  view: SignalsView | null;
  range: SignalRange;
  error: string | null;
  /** Refresh was asked and its read has not reported yet. */
  refreshing: boolean;
  load: () => Promise<void>;
  setRange: (range: SignalRange) => void;
  refresh: () => Promise<void>;
  dismiss: (id: string, dismissed: boolean) => Promise<void>;
  /** Listen for the backend's reads; returns the way to stop. */
  watch: () => () => void;
}

export const useSignals = create<Signals>((set, get) => ({
  view: null,
  range: readOneOf("signalsRange", SIGNAL_RANGES, "24h"),
  error: null,
  refreshing: false,
  load: async () => {
    try {
      const view = await api.signalsView(get().range);
      set({ view, error: null });
    } catch (e) {
      set({ error: String(e) });
    }
  },
  setRange: (range) => {
    write("signalsRange", range);
    set({ range });
    void get().load();
  },
  refresh: async () => {
    set({ refreshing: true });
    try {
      await api.signalsRefresh();
    } catch (e) {
      set({ refreshing: false, error: String(e) });
    }
  },
  dismiss: async (id, dismissed) => {
    await api.signalDismiss(id, dismissed);
    await get().load();
  },
  watch: () => {
    void get().load();
    const p = listen("signals:changed", () => {
      set({ refreshing: false });
      void get().load();
    });
    return () => void p.then((un) => un());
  },
}));

/** The states that need a look (SIG-6), in the order they are listed. */
export const NEEDS_A_LOOK: { state: SignalState; heading: string }[] = [
  { state: "release", heading: "Started after a release" },
  { state: "spiking", heading: "Spiking" },
  { state: "new", heading: "New" },
];

export function needsALook(p: SignalProblem): boolean {
  return p.ticket === null && NEEDS_A_LOOK.some((n) => n.state === p.state);
}

/** A problem that has a ticket moves to its own tab (SIG-10), unless dismissed. */
export function hasTicket(p: SignalProblem): boolean {
  return p.ticket !== null && p.state !== "dismissed";
}

/** The top bar's count (SIG-1). */
export function signalsCount(view: SignalsView | null): number {
  return view?.problems.filter(needsALook).length ?? 0;
}
