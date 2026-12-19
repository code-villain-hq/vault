import { invoke } from "@tauri-apps/api/core";
import type { Flow } from "./types-flows";

/**
 * Flows' commands (§33), split from `api.ts` along their own seam and
 * spread into `api`, so a call is still `api.flowsList`.
 */
export const flowsApi = {
  /** Every flow, newest first, each measured against git (FLOW-3, FLOW-4). */
  flowsList: () => invoke<Flow[]>("flows_list"),
  flowDelete: (id: string) => invoke<void>("flow_delete", { id }),
  flowNoteAdd: (id: string, step: number, text: string) =>
    invoke<Flow>("flow_note_add", { id, step, text }),
  flowNoteDelete: (id: string, note: string) => invoke<Flow>("flow_note_delete", { id, note }),
};
