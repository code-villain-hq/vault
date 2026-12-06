import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { create } from "zustand";
import { api } from "./api";
import type { AgentAsk } from "./types";

/**
 * What agents are waiting to do until the person says yes (MCP-10). Read once,
 * then replaced by each `approvals:changed`, which carries all of them: the
 * backend holds the questions, so a late window still shows them.
 */
interface ApprovalStore {
  asks: AgentAsk[];
  refresh: () => Promise<void>;
  set: (asks: AgentAsk[]) => void;
}

export const useApprovals = create<ApprovalStore>((set) => ({
  asks: [],
  refresh: async () => set({ asks: await api.approvalsList() }),
  set: (asks) => set({ asks }),
}));

/** Called from `Watchers`, where every listener lives. */
export function useApprovalsWatch() {
  useEffect(() => {
    void useApprovals
      .getState()
      .refresh()
      .catch(() => {});
    const p = listen<AgentAsk[]>("approvals:changed", (e) =>
      useApprovals.getState().set(e.payload),
    );
    return () => {
      void p.then((un) => un());
    };
  }, []);
}
