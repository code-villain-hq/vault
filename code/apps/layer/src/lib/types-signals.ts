/**
 * Signals (§31), mirrored by hand from `commands/signals.rs` and
 * `signals.rs`. Times are epoch milliseconds.
 */

/** Where one environment of a repository logs its problems (SIG-3). */
export interface SignalSource {
  environment: string;
  /** A Loki stream selector; with a `|`, the whole query. */
  selector: string;
}

/** Where a problem stands (SIG-6), in the order it is decided. */
export type SignalState = "release" | "spiking" | "new" | "known" | "dismissed";

export interface SignalRelease {
  tag: string;
  at: number;
}

export interface SignalLine {
  time: number;
  line: string;
  labels: Record<string, string>;
}

export interface SignalProblem {
  id: string;
  /** The repository's project id. */
  repo: string;
  repoName: string;
  environment: string;
  name: string;
  state: SignalState;
  firstSeen: number;
  lastSeen: number;
  /** Lines in the view's range; "at least" when `more`. */
  count: number;
  more: boolean;
  /** The range in buckets of `step` milliseconds, oldest first. */
  buckets: number[];
  step: number;
  release: SignalRelease | null;
  lastHour: number;
  timesUsual: number | null;
  backFromDismissed: boolean;
  releases: SignalRelease[];
  lines: SignalLine[];
  explore: string | null;
  sourceError: string | null;
  readAt: number | null;
}

export interface SignalSourceRead {
  repo: string;
  repoName: string;
  environment: string;
  readAt: number | null;
  error: string | null;
  failures: number;
  more: boolean;
}

export interface SignalsView {
  /** Grafana is connected (Settings → Logs). */
  connected: boolean;
  /** Repositories that say nowhere where their problems are (SIG-14). */
  unset: string[];
  sources: SignalSourceRead[];
  problems: SignalProblem[];
}

export const SIGNAL_RANGES = ["1h", "24h", "7d"] as const;
export type SignalRange = (typeof SIGNAL_RANGES)[number];
