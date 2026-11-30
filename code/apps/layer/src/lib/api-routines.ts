import { invoke } from "@tauri-apps/api/core";
import type { PaneInfo } from "./types";
import type { RoutinePatch, RoutineRun, Routines } from "./types-routines";

/**
 * Routines' commands (§29), split from `api.ts` along their own seam and
 * spread into `api`, so a call is still `api.routinesList`.
 */
export const routinesApi = {
  /** Every routine and the runs kept (ROUT-1, ROUT-8). */
  routinesList: () => invoke<Routines>("routines_list"),
  /** A new routine, every day at 08:00; its id. */
  routineCreate: () => invoke<string>("routine_create"),
  routineUpdate: (id: string, patch: RoutinePatch) => invoke<void>("routine_update", { id, patch }),
  /** It and its runs; a run at work is stopped. */
  routineDelete: (id: string) => invoke<void>("routine_delete", { id }),
  routineRunNow: (id: string) => invoke<RoutineRun>("routine_run_now", { id }),
  /** A run's conversation, opened again where its pane has gone (ROUT-9). */
  routineOpenRun: (runId: string) => invoke<PaneInfo>("routine_open_run", { runId }),
  /** Read a routine's tracker now (ROUT-5's Look now). */
  routineLookNow: (id: string) => invoke<void>("routine_look_now", { id }),
  /** Start the tickets held when it was turned on, under its limits (ROUT-13). */
  routineStartHeld: (id: string) => invoke<void>("routine_start_held", { id }),
  /** Approve a run's plan (ROUT-21). */
  routineGoOn: (runId: string) => invoke<void>("routine_go_on", { runId }),
};
