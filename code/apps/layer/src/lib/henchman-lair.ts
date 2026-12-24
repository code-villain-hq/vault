import { create } from "zustand";
import { api } from "./api";
import type { HenchmanLair } from "./types-henchman";

/**
 * The Henchman's open needs and what it did for the user (HEN-13, HEN-14),
 * kept by the backend across a restart. Read once, then replaced by each
 * `henchman:lair`, which carries the whole lair (`Watchers.tsx`).
 */
interface LairStore {
  lair: HenchmanLair | null;
  refresh: () => Promise<void>;
  set: (lair: HenchmanLair) => void;
}

/** Without the needs already answered, which wait for the Henchman's turn to end. */
function open(lair: HenchmanLair): HenchmanLair {
  return { ...lair, needs: lair.needs.filter((n) => !n.answer) };
}

export const useLair = create<LairStore>((set) => ({
  lair: null,
  refresh: async () => set({ lair: open(await api.henchmanLair()) }),
  set: (lair) => set({ lair: open(lair) }),
}));
