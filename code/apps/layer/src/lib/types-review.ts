/** Layer's review before push (§30), as `commands/review.rs` returns it. */

export type Tier = "must_fix" | "should_fix" | "could_fix";
export type Check = "confirmed" | "disputed" | "rejected" | "unverified";
export type Risk = "low" | "medium" | "high" | "critical" | "unknown";
export type Trigger = "user" | "agent" | "push";
export type Verdict = "none" | "reviewing" | "failed" | "stale" | "blocked" | "look" | "clean";

/** What an agent said about a finding it was sent (REVW-23). */
export interface AgentAnswer {
  answer: "fixed" | "disputes";
  why: string;
  /** For fixed: the commit it names. */
  commit: string | null;
  pane_id: string | null;
  /** Its name when it answered, for when the pane is gone. */
  agent: string;
  at_ms: number;
}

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
  /** What to write to the author of someone else's pull request (REV-16); empty for your own branch. */
  comment: string;
  pre_existing: boolean;
  check: Check;
  check_note: string;
  dismissed: boolean;
  new: boolean;
  /** New where nothing changed since the review before: that one missed it (REVW-28). */
  missed_before: boolean;
  /** What an agent answered in this review. */
  answer: AgentAnswer | null;
  /** The agent's dispute in the review before, which this one's verifier weighed. */
  disputed_before: AgentAnswer | null;
  /** Its fix, sent to an agent from this review (REVW-22). */
  sent: SentFix | null;
}

/** A finding's fix as it was sent to an agent (REVW-22). */
export interface SentFix {
  pane_id: string;
  agent: string;
  at_ms: number;
  /** What it was asked: the user's words, or the reviewer's. */
  asked: string;
}

export interface ReviewedRepo {
  checkout_id: string;
  repo: string;
  from: string;
  /** HEAD, or with `uncommitted` a commit of the uncommitted work on HEAD (REVW-2). */
  to: string;
  head: string;
  uncommitted: boolean;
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
  /** Findings that wanted work in the reviews before and were gone in the next, added up (REVW-24). */
  fixed_total: number;
  /** Findings an agent disputed that the verifiers then disproved. */
  agreed: string[];
  risk: Risk;
  risk_why: string[];
  /** The parts as text; an older review has only this, as `repo: …` lines. */
  summary: string;
  /** What the branch does, one part per repository (REVW-26). */
  parts: SummaryPart[];
  error: string | null;
  dismissed: { id: string; tier: Tier }[];
}

/** What the branch does in one repository (REVW-26). */
export interface SummaryPart {
  /** Named only when the review covered several. */
  repo: string | null;
  did: string;
  points: string[];
  unrelated: string | null;
  /** How the change flows, in Mermaid, when Draw a diagram was on (REVW-27). */
  diagram: string | null;
}

/** One read or search the reviewer made: "Read" `src/api.ts` (REVW-20). */
export interface ReviewAction {
  verb: string;
  what: string;
}

/** A step of a running review; not started while `started_ms` is null. */
export interface ReviewStep {
  name: string;
  started_ms: number | null;
  finished_ms: number | null;
  /** What it came to, once finished: "4 findings", "failed". */
  note: string;
  /** The last five, newest first, while it runs. */
  actions: ReviewAction[];
}

/** A finding while its verifier works; `check` is null until it answers. */
export interface ReviewChecking {
  tier: Tier;
  title: string;
  check: Check | null;
}

export interface ReviewProgress {
  /** The step that started last. */
  stage: string;
  done: number;
  total: number;
  started_ms: number;
  steps: ReviewStep[];
  checks: ReviewChecking[];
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

/** A finding you posted on someone else's pull request, and where (REV-17). */
export interface TheirPosted {
  id: string;
  /** The comment's page, or the review's for one in its body. */
  url: string;
  /** The commit it was posted on. */
  sha: string;
  at_ms: number;
}

/** Layer's review of someone else's pull request (REV-15), as `commands/their_review.rs` keeps it. */
export interface TheirReview {
  /** `owner/name`. */
  repo: string;
  number: number;
  url: string;
  title: string;
  author: string;
  branch: string;
  /** The commit reviewed, and where it left its base. */
  head_sha: string;
  base_sha: string;
  ticket_key: string | null;
  record: ReviewRecord;
  /** Findings on no line of the diff: posted in the review's body. */
  off_diff: string[];
  posted: TheirPosted[];
}

export interface TheirReviewState {
  review: TheirReview | null;
  progress: ReviewProgress | null;
}

export type TheirStart = "started" | "running" | "not_registered";

/** One lesson (§32), as `lessons.rs` keeps it. */
export interface Lesson {
  id: string;
  /** The repository, as its remote key. */
  repo: string;
  /** What went wrong and what would prevent it. */
  text: string;
  /** What it rests on: "PR #93, 4 review comments". */
  evidence: string;
  /** "Claude Code in DT-21532 …", "reviews" or "you". */
  source: string;
  /** Unix milliseconds. */
  written_at: number;
  taken_by: string | null;
  taken_name: string | null;
}

/** The task working on a repository's lessons (LESN-7). */
export interface LessonsTask {
  id: string;
  name: string;
  /** It runs on this Mac. */
  here: boolean;
  lessons: number;
}

/** What the Lessons panel shows for one repository (`commands/lessons.rs`). */
export interface RepoLessons {
  /** Open lessons, newest first. */
  lessons: Lesson[];
  /** From how many open lessons Work on lessons leads (LESN-5). */
  enough: number;
  task: LessonsTask | null;
  /** The review history lessons from reviews are drawn from (LESN-3). */
  reviews: { findings: number; tasks: number; unread: number };
  proposing: boolean;
}
