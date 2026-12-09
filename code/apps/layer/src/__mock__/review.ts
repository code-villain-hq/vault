/**
 * Layer's review before push (§30) for the mock harness. ACME-123 has a
 * finished review across api and web that blocks a push, with a finding in
 * every fold. The other tasks have commits nobody has reviewed. Review runs
 * through its steps over a dozen seconds, sending `review:changed` at each
 * and `review:progress` for each read and answer in between, as the real one
 * does (REVW-20), and finds the must-fix it was sent to fix fixed. An agent
 * sent fixes answers them on the tab (REVW-23): it disputes the first, and
 * fixes and commits any other, which makes the review out of date.
 */
import { emit } from "@tauri-apps/api/event";
import type { PaneInfo, TaskView } from "../lib/types";
import type {
  AgentAnswer,
  ReviewFinding,
  ReviewProgress,
  ReviewRecord,
  ReviewState,
  ReviewStarted,
  Tier,
} from "../lib/types-review";

const MIN = 60_000;

export function finding(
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
    comment: "",
    pre_existing: false,
    check: "confirmed",
    check_note: "",
    dismissed: false,
    new: false,
    missed_before: false,
    answer: null,
    disputed_before: null,
    sent: null,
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
        head: "4a1c9e0b7d",
        uncommitted: false,
        files: 6,
        added: 212,
        removed: 40,
      },
      {
        checkout_id: "c-login-web",
        repo: "web",
        from: "2b3c4d5",
        to: "b7d22f81aa",
        head: "9e01c2d3f4",
        uncommitted: true,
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
    fixed_total: 1,
    agreed: [],
    risk: "high",
    risk_why: ["touches auth", "two repositories"],
    summary:
      "api: Serialises session refresh behind a flag and renames expires to expires_at.\nweb: Shows the expiry banner from the new field.",
    parts: [
      {
        repo: "api",
        did: "Serialises session refresh behind a flag.",
        points: [
          "`expires` renamed to `expires_at`",
          "Refresh lock per session",
          "Tests for two tabs refreshing at once",
        ],
        unrelated: null,
        diagram: [
          "sequenceDiagram",
          "  participant Tab as Browser tab",
          "  participant Api as api /session",
          "  participant Lock as Refresh lock",
          "  participant Db as sessions table",
          "  Tab->>Api: POST /session/refresh",
          "  Api->>Lock: take lock for session",
          "  Lock-->>Api: held",
          "  Api->>Db: read expires_at",
          "  Api->>Db: write new expires_at",
          "  Api->>Lock: release",
          "  Api-->>Tab: 200 with expires_at",
        ].join("\n"),
      },
      {
        repo: "web",
        did: "Shows the expiry banner from the new `expires_at` field.",
        points: ["Banner counts down the last five minutes"],
        unrelated: "a lint rule change and a CI cache key",
        diagram: null,
      },
    ],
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
      : state.stale.length > 0
        ? "stale"
        : blocking.length > 0
          ? "blocked"
          : open.some((f) => f.tier === "should_fix")
            ? "look"
            : "clean";
  return { ...state, must_fix: blocking.length, verdict };
}

const DISPUTE =
  "withSession() takes the same lock at line 72, and every caller of line 88 goes through it (since b427af0). The reviewer read line 88 on its own.";

/**
 * The agent a fix went to works on it for a few seconds and then answers
 * with answer_review (REVW-22, REVW-23): it disputes the first finding, and
 * fixes and commits the others, which makes the review out of date.
 */
function work(pane: PaneInfo | undefined, answer: () => void) {
  if (!pane) return;
  const to = (activity: PaneInfo["activity"]) => {
    pane.activity = activity;
    pane.activity_since = new Date().toISOString();
    void emit("pty:activity", pane.id);
  };
  setTimeout(() => to("working"), 300);
  setTimeout(() => {
    answer();
    to("done");
  }, 8000);
}

function said(
  pane: PaneInfo,
  answer: AgentAnswer["answer"],
  why: string,
  commit: string | null,
): AgentAnswer {
  return {
    answer,
    why,
    commit,
    pane_id: pane.id,
    agent: pane.topic ?? pane.title,
    at_ms: Date.now(),
  };
}

export function reviewAnswers(tasks: TaskView[], panes: () => PaneInfo[]) {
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
        : t.checkouts
            .filter((c) => (c.status?.ahead ?? 0) > 0 || (c.status?.dirty_files ?? 0) > 0)
            .map((c) => c.project_name),
      uncommitted: login ? 2 : t.checkouts.reduce((n, c) => n + (c.status?.dirty_files ?? 0), 0),
      must_fix: 0,
      held: false,
    });
  }
  const changed = (taskId: string) => void emit("review:changed", taskId);
  const progressed = (taskId: string, p: ReviewProgress) =>
    void emit("review:progress", [taskId, structuredClone(p)]);

  return {
    task_review: (a: Record<string, unknown>) => structuredClone(states[a.taskId as string]),
    task_review_start: (a: Record<string, unknown>): ReviewStarted => {
      const id = a.taskId as string;
      const s = states[id];
      if (!s) return "nothing";
      if (s.progress) return "running";
      if (!s.record && s.unreviewed.length === 0) return "nothing";
      const begun = Date.now();
      const p: ReviewProgress = {
        stage: "Starting",
        done: 0,
        total: 0,
        started_ms: begun,
        steps: [
          "Copying the branch",
          "Reading the ticket",
          "Reviewing api",
          "Reviewing web",
          "Across repositories",
          "Checking findings",
        ].map((name) => ({ name, started_ms: null, finished_ms: null, note: "", actions: [] })),
        checks: [],
      };
      const step = (name: string) => p.steps.find((x) => x.name === name)!;
      const start = (name: string) => () => {
        step(name).started_ms = Date.now();
        Object.assign(p, { stage: name, done: 0, total: 0 });
      };
      const end =
        (name: string, note = "") =>
        () => {
          Object.assign(step(name), { finished_ms: Date.now(), note, actions: [] });
        };
      const read = (name: string, verb: string, what: string) => () => {
        step(name).actions = [{ verb, what }, ...step(name).actions].slice(0, 5);
      };
      const titles = (s.record ?? loginReview(begun)).findings.slice(0, 4);
      const answers = ["rejected", "confirmed", "confirmed", "disputed"] as const;
      const timeline: (() => void)[] = [
        start("Copying the branch"),
        end("Copying the branch"),
        start("Reading the ticket"),
        read("Reading the ticket", "Read", "TICKET.md"),
        end("Reading the ticket"),
        start("Reviewing api"),
        read("Reviewing api", "Read", "src/session/refresh.ts"),
        read("Reviewing api", "Searched", '"expires_at" in src/'),
        start("Reviewing web"),
        read("Reviewing api", "Read", "src/session/store.ts"),
        read("Reviewing web", "Listed", "src/banner/**/*.tsx"),
        read("Reviewing api", "Read", "test/refresh.test.ts"),
        read("Reviewing web", "Read", "src/banner/Expiry.tsx"),
        read("Reviewing api", "Searched", '"refreshLock"'),
        end("Reviewing web", "1 finding"),
        read("Reviewing api", "Read", "src/session/flags.ts"),
        end("Reviewing api", "3 findings"),
        start("Across repositories"),
        read("Across repositories", "Searched", '"expires" in web/src/'),
        end("Across repositories", "nothing found"),
        start("Checking findings"),
        () => {
          p.checks = titles.map((f) => ({ tier: f.tier, title: f.title, check: null }));
          p.total = p.checks.length;
        },
        ...answers.map((check, n) => () => {
          p.checks[n]!.check = check;
          p.done = p.checks.filter((c) => c.check).length;
        }),
      ];
      const tick = 900;
      timeline.forEach((change, i) => {
        setTimeout(() => {
          const was = p.stage;
          change();
          if (p.stage !== was) {
            s.progress = structuredClone(p);
            states[id] = counts(s);
            changed(id);
          } else {
            s.progress = structuredClone(p);
            progressed(id, p);
          }
        }, i * tick);
      });
      s.progress = structuredClone(p);
      states[id] = counts(s);
      setTimeout(
        () => {
          const earlier = s.record ?? loginReview(Date.now());
          // What the agent said it fixed is gone; with no answers, the first must-fix.
          const answered = earlier.findings.some((f) => f.answer);
          const gone = answered
            ? earlier.findings.filter((f) => f.answer?.answer === "fixed")
            : earlier.findings.filter((f) => f.tier === "must_fix" && !f.dismissed).slice(0, 1);
          s.record = {
            ...earlier,
            started_ms: begun,
            finished_ms: Date.now(),
            trigger: "user",
            auto_runs: 0,
            // A dispute goes to the verifier, which keeps the finding here (REVW-23).
            findings: earlier.findings
              .filter((f) => !gone.includes(f))
              .map((f) => {
                const disputed = f.answer?.answer === "disputes" ? f.answer : null;
                return {
                  ...f,
                  new: false,
                  answer: null,
                  disputed_before: disputed,
                  check_note: disputed
                    ? "withSession() takes the lock, but the token route at routes/token.ts:40 calls line 88 directly, without it."
                    : f.check_note,
                };
              }),
            fixed: gone.map((f) => f.title),
            fixed_total:
              earlier.fixed_total +
              gone.filter((f) => f.check === "confirmed" && f.tier !== "could_fix").length,
          };
          s.progress = null;
          s.unreviewed = [];
          s.stale = [];
          states[id] = counts(s);
          changed(id);
        },
        timeline.length * tick + 600,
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
      const edits = (a.edits ?? {}) as Record<string, string>;
      const picked = (s?.record?.findings ?? []).filter((f) => ids.includes(f.id));
      const pane = panes().find((p) => p.id === a.paneId);
      if (s && pane && !a.draft) {
        // Kept in the record, as the backend keeps it (REVW-22).
        for (const f of picked)
          f.sent = {
            pane_id: pane.id,
            agent: pane.title,
            at_ms: Date.now(),
            asked: edits[f.id] ?? (f.fix_prompt || f.detail),
          };
        states[a.taskId as string] = counts(s);
        work(pane, () => {
          picked.forEach((f, n) => {
            f.answer =
              n === 0
                ? said(pane, "disputes", DISPUTE, null)
                : said(pane, "fixed", "Reads expires_at, in seconds.", "c91e4f2");
          });
          if (picked.length > 1) {
            s.stale = [
              { checkout_id: "c-login-web", repo: "web", reviewed: "b7d22f8", commits_since: 1 },
            ];
          }
          states[a.taskId as string] = counts(s);
          changed(a.taskId as string);
        });
      }
      return [
        "Layer's review found these. Fix each, commit, then call request_review.",
        ...picked.map(
          (f) => `- ${f.id} ${f.title}: ${edits[f.id]?.trim() || f.fix_prompt || f.detail}`,
        ),
      ].join("\n");
    },
  };
}
