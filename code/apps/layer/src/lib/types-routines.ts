/** How often a routine runs (ROUT-2). `Every` in `routines.rs`. */
export type Every = "hourly" | "daily" | "weekdays" | "weekly";

/** What starts a routine (ROUT-12). `Starts` in `routines.rs`. */
export type Starts = "schedule" | "ticket";

/** What a routine on a ticket does (ROUT-14): plan then ask, or straight to a PR. */
export type Does = "plan" | "pr";

/** What a routine may do on its own, each 0 to 20 (ROUT-18). `Limits` in `routines.rs`. */
export interface Limits {
  at_once: number;
  per_day: number;
  prs: number;
  tickets: number;
  comments: number;
  /** `slack_post` calls, each run, to the channel set in Settings → Slack. */
  slack: number;
}

/** A ticket a routine's page lists: held for Start them, or waiting for room. */
export interface Waiting {
  key: string;
  title: string;
}

/** A routine as the window gets it: `RoutineView` in `routines.rs`. */
export interface Routine {
  id: string;
  name: string;
  prompt: string;
  every: Every;
  /** "HH:MM"; hourly reads only the minutes. */
  at: string;
  /** Weekly's day, 0 for Monday to 6 for Sunday. */
  weekday: number;
  agent: { agent_id: string; model: string; effort: string };
  on: boolean;
  last_due: string | null;
  starts: Starts;
  /** On a ticket: the tracker's project, and the label that starts a ticket. */
  project: string;
  label: string;
  does: Does;
  limits: Limits;
  /** Tickets it started, so each starts once. */
  started: string[];
  /** Tickets that had the label when it was turned on: Start them. */
  held: Waiting[];
  /** Tickets past its limits on the last read. */
  waiting: Waiting[];
  more: boolean;
  read_at: string | null;
  read_error: string;
  fresh: boolean;
  /** Only when it needs me: finished runs, and the agents of its tasks, tell nobody (ROUT-23). */
  quiet: boolean;
  /** Tasks its runs handed work to, newest last. */
  handed: string[];
  /** When it runs next; null while it is off. */
  next: string | null;
}

export type RunState =
  | "working"
  | "asking"
  | "plan"
  | "done"
  | "taken"
  | "stopped"
  | "skipped"
  | "failed";

/** A run's outward steps so far, against its routine's limits. */
export interface Used {
  prs: number;
  tickets: number;
  comments: number;
  slack: number;
}

/** One run of a routine (ROUT-8). `Run` in `routines.rs`. */
export interface RoutineRun {
  id: string;
  routine_id: string;
  /** The time it was due at; null for Run now. */
  due: string | null;
  started: string;
  caught_up: boolean;
  room: string;
  pane_id: string | null;
  session: string | null;
  state: RunState;
  worked: boolean;
  /** The first line of what its agent last said, or why it did not run. */
  said: string;
  ended: string | null;
  /** On a ticket: its key and title, and the task it started (ROUT-20). */
  ticket: string | null;
  title: string;
  task_id: string | null;
  /** It plans first; and the user said Go on (ROUT-21). */
  plan: boolean;
  went_on: boolean;
  used: Used;
}

/** Every routine, and every run kept, newest first. `View` in `routines.rs`. */
export interface Routines {
  routines: Routine[];
  runs: RoutineRun[];
}

/** What changed on a routine's page. `RoutinePatch` in `commands/routines.rs`. */
export interface RoutinePatch {
  name?: string;
  prompt?: string;
  every?: Every;
  at?: string;
  weekday?: number;
  agent_id?: string;
  model?: string;
  effort?: string;
  on?: boolean;
  starts?: Starts;
  project?: string;
  label?: string;
  does?: Does;
  limits?: Limits;
  quiet?: boolean;
}
