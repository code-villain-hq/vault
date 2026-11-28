/** Layer's review before push (§30), as `commands/review.rs` returns it. */

export type Tier = "must_fix" | "should_fix" | "could_fix";
export type Check = "confirmed" | "disputed" | "rejected" | "unverified";
export type Risk = "low" | "medium" | "high" | "critical" | "unknown";
export type Trigger = "user" | "agent" | "push";
export type Verdict = "none" | "reviewing" | "failed" | "stale" | "blocked" | "look" | "clean";

export interface ReviewFinding {
  id: string;
  /** null for one across the repositories. */
  repo: string | null;
  tier: Tier;
  category: string;
  title: string;
  detail: string;
  file: string;
  line: number | null;
  quote: string;
  requirement: string | null;
  fix_prompt: string;
  pre_existing: boolean;
  check: Check;
  check_note: string;
  dismissed: boolean;
  new: boolean;
}

export interface ReviewedRepo {
  checkout_id: string;
  repo: string;
  from: string;
  to: string;
  files: number;
  added: number;
  removed: number;
}

export interface ReviewRecord {
  started_ms: number;
  finished_ms: number;
  trigger: Trigger;
  auto_runs: number;
  repos: ReviewedRepo[];
  findings: ReviewFinding[];
  rejected: number;
  fixed: string[];
  risk: Risk;
  risk_why: string[];
  summary: string;
  error: string | null;
  dismissed: { id: string; tier: Tier }[];
}

export interface ReviewProgress {
  stage: string;
  done: number;
  total: number;
  started_ms: number;
}

export interface ReviewStale {
  checkout_id: string;
  repo: string;
  reviewed: string;
  commits_since: number;
}

export interface ReviewState {
  verdict: Verdict;
  record: ReviewRecord | null;
  progress: ReviewProgress | null;
  stale: ReviewStale[];
  unreviewed: string[];
  uncommitted: number;
  must_fix: number;
  held: boolean;
}

export type ReviewStarted = "started" | "running" | "nothing" | "held";
