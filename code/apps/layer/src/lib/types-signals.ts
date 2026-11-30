/**
 * Signals (§31), mirrored by hand from `commands/signals.rs` and
 * `signals.rs`. Times are epoch milliseconds.
 */

/** Where Signals reads problems from (SIG-2). */
export type SignalKind = "loki" | "posthog";

/** Where one environment of a repository logs its problems (SIG-3). */
export interface SignalSource {
  environment: string;
  /** Loki when left out, as in config written before PostHog. */
  kind?: SignalKind;
  /** A Loki stream selector; with a `|`, the whole query. Empty for PostHog. */
  selector: string;
  /** PostHog: the project's id. */
  project?: string | null;
  /** PostHog: an event property that tells this environment apart, and its value. */
  property?: string | null;
  value?: string | null;
}

/** A PostHog stack trace (SIG-9), innermost frame first. */
export interface SignalFrame {
  /** Empty when PostHog names none. */
  function: string;
  file: string;
  line: number | null;
  /** The service's own code, not a library's. */
  inApp: boolean;
}

export interface SignalStack {
  kind: string;
  message: string;
  frames: SignalFrame[];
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
  source: SignalKind;
  /** PostHog: how many people it happened to in the view's range. */
  people: number | null;
  /** PostHog: its newest exception's stack trace. */
  stack: SignalStack | null;
  /** Its page where it is kept: Grafana Explore for Loki, the issue in PostHog. */
  link: string | null;
  sourceError: string | null;
  readAt: number | null;
  /** The room of the chat its last Investigate opened (SIG-10). */
  chat: string | null;
  /** The ticket that chat filed for it (SIG-10). */
  ticket: SignalTicket | null;
}

export interface SignalTicket {
  key: string;
  url: string | null;
}

export interface SignalSourceRead {
  repo: string;
  kind: SignalKind;
  repoName: string;
  environment: string;
  readAt: number | null;
  error: string | null;
  failures: number;
  more: boolean;
}

export interface SignalsView {
  /** Grafana or PostHog is connected (Settings → Logs). */
  connected: boolean;
  /** Repositories that say nowhere where their problems are (SIG-14). */
  unset: string[];
  sources: SignalSourceRead[];
  problems: SignalProblem[];
}

export const SIGNAL_RANGES = ["1h", "24h", "7d"] as const;
export type SignalRange = (typeof SIGNAL_RANGES)[number];
