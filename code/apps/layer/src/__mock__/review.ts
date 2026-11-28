/**
 * Layer's review before push (§30) for the mock harness. ACME-123 has a
 * finished review across api and web that blocks a push, with a finding in
 * every fold. The other tasks have commits nobody has reviewed. Review runs
 * through its stages over a few seconds, sending `review:changed` at each, as
 * the real one does, and finds the must-fix it was sent to fix fixed.
 */
import { emit } from "@tauri-apps/api/event";
import type { TaskView } from "../lib/types";
import type {
  ReviewFinding,
  ReviewRecord,
  ReviewState,
  ReviewStarted,
  Tier,
} from "../lib/types-review";

const MIN = 60_000;

function finding(
  id: string,
  tier: Tier,
  title: string,
  more: Partial<ReviewFinding>,
): ReviewFinding {
  return {
    id,
    repo: "api",
    tier,
    category: "correctness",
    title,
    detail: "",
    file: "",
    line: null,
    quote: "",
    requirement: null,
    fix_prompt: "",
    pre_existing: false,
    check: "confirmed",
    check_note: "",
    dismissed: false,
    new: false,
    ...more,
  };
}

function loginReview(now: number): ReviewRecord {
  return {
    started_ms: now - 14 * MIN,
    finished_ms: now - 12 * MIN,
    trigger: "agent",
    auto_runs: 1,
    repos: [
      {
        checkout_id: "c-login-api",
        repo: "api",
        from: "9f1e2d3",
        to: "4a1c9e0b7d",
        files: 6,
        added: 212,
        removed: 40,
      },
      {
        checkout_id: "c-login-web",
        repo: "web",
        from: "2b3c4d5",
        to: "b7d22f81aa",
        files: 3,
        added: 58,
        removed: 12,
      },
    ],
    findings: [
      finding("R1", "must_fix", "Two logins can both refresh the same session", {
        file: "src/auth/session.ts",
        line: 88,
        quote:
          "if (!session.refreshing) {\n  session.refreshing = true;\n  await refresh(session);",
        requirement: "REQ-2",
        detail:
          "The check and the set are not one step. Two requests that arrive together both see refreshing as false, and both refresh. The ticket's race is still there under load.",
        check_note: "two awaits before the flag is read again, so the window is real",
        fix_prompt:
          "In src/auth/session.ts, take the refresh lock with the store's compare-and-set before refreshing, and add a test with two concurrent logins.",
      }),
      finding("R2", "must_fix", "Web still reads the removed expires field", {
        repo: "web",
        file: "src/login/useSession.ts",
        line: 31,
        quote: "const left = session.expires - Date.now();",
        detail:
          "api now sends expires_at in seconds; web reads expires, which is gone, so left is NaN and the banner never shows.",
        check_note: "api's response type no longer has expires",
        fix_prompt:
          "In web's src/login/useSession.ts, read expires_at (seconds) instead of expires.",
        new: true,
      }),
      finding("R3", "should_fix", "The retry has no upper bound", {
        file: "src/auth/retry.ts",
        line: 14,
        category: "reliability",
        detail: "A refresh that keeps failing retries forever, once a second.",
        fix_prompt: "Stop retrying after five attempts and log the last error.",
      }),
      finding("R4", "should_fix", "The lock is never released on error", {
        file: "src/auth/session.ts",
        line: 95,
        check: "disputed",
        check_note: "the finally block on line 102 releases it",
      }),
      finding("R5", "could_fix", "No test for an expired refresh token", {
        file: "src/auth/session.test.ts",
        category: "tests",
        fix_prompt: "Add a test where the refresh token has expired.",
      }),
      finding("R6", "should_fix", "Tokens are logged at debug level", {
        file: "src/log.ts",
        line: 22,
        category: "security",
        pre_existing: true,
        detail: "log.ts was not touched by this branch.",
      }),
    ],
    rejected: 2,
    fixed: ["Session cookie not marked Secure"],
    risk: "high",
    risk_why: ["touches auth", "two repositories"],
    summary:
      "api: Serialises session refresh behind a flag and renames expires to expires_at.\nweb: Shows the expiry banner from the new field.",
    error: null,
    dismissed: [],
  };
}

function counts(state: ReviewState): ReviewState {
  const open = (state.record?.findings ?? []).filter((f) => !f.dismissed && !f.pre_existing);
  const blocking = open.filter((f) => f.tier === "must_fix" && f.check === "confirmed");
  const verdict = state.progress
    ? "reviewing"
    : !state.record
      ? "none"
      : blocking.length > 0
        ? "blocked"
        : open.some((f) => f.tier === "should_fix")
          ? "look"
          : "clean";
  return { ...state, must_fix: blocking.length, verdict };
}

export function reviewAnswers(tasks: TaskView[]) {
  const now = Date.now();
  const states: Record<string, ReviewState> = {};
  for (const t of tasks) {
    const login = t.id === "t-login";
    states[t.id] = counts({
      verdict: "none",
      record: login ? loginReview(now) : null,
      progress: null,
      stale: [],
      unreviewed: login
        ? []
        : t.checkouts.filter((c) => (c.status?.ahead ?? 0) > 0).map((c) => c.project_name),
      uncommitted: login ? 2 : 0,
      must_fix: 0,
      held: false,
    });
  }
  const changed = (taskId: string) => void emit("review:changed", taskId);

  return {
    task_review: (a: Record<string, unknown>) => structuredClone(states[a.taskId as string]),
    task_review_start: (a: Record<string, unknown>): ReviewStarted => {
      const id = a.taskId as string;
      const s = states[id];
      if (!s) return "nothing";
      if (s.progress) return "running";
      if (!s.record && s.unreviewed.length === 0) return "nothing";
      const begun = Date.now();
      const stages: [string, number, number][] = [
        ["Reading the ticket", 0, 0],
        ["Reviewing api", 0, 0],
        ["Verifying findings", 1, 4],
        ["Verifying findings", 3, 4],
      ];
      stages.forEach(([stage, done, total], i) => {
        setTimeout(() => {
          s.progress = { stage, done, total, started_ms: begun };
          states[id] = counts(s);
          changed(id);
        }, i * 900);
      });
      s.progress = { stage: "Copying the branch", done: 0, total: 0, started_ms: begun };
      states[id] = counts(s);
      setTimeout(
        () => {
          const earlier = s.record ?? loginReview(Date.now());
          const gone = earlier.findings.find((f) => f.tier === "must_fix" && !f.dismissed);
          s.record = {
            ...earlier,
            started_ms: Date.now() - 4 * 900,
            finished_ms: Date.now(),
            trigger: "user",
            auto_runs: 0,
            findings: earlier.findings.filter((f) => f !== gone).map((f) => ({ ...f, new: false })),
            fixed: gone ? [gone.title] : [],
          };
          s.progress = null;
          s.unreviewed = [];
          states[id] = counts(s);
          changed(id);
        },
        stages.length * 900 + 600,
      );
      return "started";
    },
    task_review_dismiss: (a: Record<string, unknown>) => {
      const s = states[a.taskId as string];
      const f = s?.record?.findings.find((x) => x.id === a.findingId);
      if (s && f) {
        f.dismissed = a.dismissed as boolean;
        states[a.taskId as string] = counts(s);
      }
      return null;
    },
    task_review_fix: (a: Record<string, unknown>) => {
      const s = states[a.taskId as string];
      const ids = a.findingIds as string[];
      const picked = (s?.record?.findings ?? []).filter((f) => ids.includes(f.id));
      return [
        "Layer's review found these. Fix each, commit, then call request_review.",
        ...picked.map((f) => `- ${f.id} ${f.title}: ${f.fix_prompt || f.detail}`),
      ].join("\n");
    },
  };
}
