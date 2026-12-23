import type {
  FeedbackEntry,
  FeedbackNote,
  LastSent,
  RepoFeedback,
  ReviewThread,
} from "../lib/types";

/** What was said on one pull request, as GitHub has it. */
export interface SaidOnPr extends Omit<RepoFeedback, "items"> {
  author: string;
  threads: ReviewThread[];
  reviews: FeedbackNote[];
  comments: FeedbackNote[];
  checks: { name: string; conclusion: string; url: string; summary: string; log: string }[];
}

const ago = (seconds: number) => new Date(Date.now() - seconds * 1000).toISOString();

export const feedback: SaidOnPr[] = [
  {
    checkout_id: "c-login-api",
    repo: "api",
    number: 42,
    title: "Fix login race",
    url: "https://github.com/acme/api/pull/42",
    author: "you",
    threads: [
      {
        path: "src/auth.ts",
        line: 42,
        start_line: null,
        resolved: false,
        outdated: false,
        url: "https://github.com/acme/api/pull/42#t1",
        code: [
          {
            n: 39,
            op: " ",
            text: "export async function withRetry<T>(run: () => Promise<T>, tries: number) {",
          },
          { n: null, op: "-", text: "  let attempt = 0;" },
          { n: 40, op: "+", text: "  let attempt = 1;" },
          { n: 41, op: " ", text: "  for (;;) {" },
          { n: 42, op: " ", text: '    if (attempt >= tries) throw new Error("gave up");' },
        ],
        comments: [
          {
            author: "ana",
            bot: false,
            state: null,
            body: "The retry counter starts at `1`, so this makes **one attempt fewer** than configured.\n\n```ts\nlet attempt = 0;\n```",
            url: "",
            at: ago(1800),
          },
          {
            author: "you",
            bot: false,
            state: null,
            body: "Good catch — fixed in the next push.",
            url: "",
            at: ago(1700),
          },
        ],
      },
      {
        path: "src/table.scss",
        line: 20,
        start_line: 16,
        resolved: false,
        outdated: false,
        url: "https://github.com/acme/api/pull/42#t2",
        code: [
          { n: 16, op: "+", text: ".mat-column-id {" },
          { n: 17, op: "+", text: "  font-size: var(--text-xs);" },
          { n: 18, op: "+", text: "  line-height: var(--text-xs--line-height);" },
          { n: 19, op: "+", text: "  word-break: break-all;" },
          { n: 20, op: "+", text: "}" },
        ],
        comments: [
          {
            author: "copilot-pull-request-reviewer",
            bot: true,
            state: null,
            url: "",
            at: ago(900),
            body: "This selector matches both the header and data cells. Scope these rules to `td.mat-column-id`.",
          },
        ],
      },
      {
        path: "src/retry.ts",
        line: 8,
        start_line: null,
        resolved: true,
        outdated: true,
        url: "https://github.com/acme/api/pull/42#t3",
        code: [{ n: 8, op: "+", text: "const DELAY = 100;" }],
        comments: [
          {
            author: "copilot-pull-request-reviewer",
            bot: true,
            state: null,
            url: "",
            at: ago(3600),
            body: "A fixed delay retries in lockstep; consider jitter.",
          },
        ],
      },
    ],
    reviews: [
      {
        author: "ana",
        bot: false,
        state: "CHANGES_REQUESTED",
        body: "Needs a test for the retry path.",
        url: "https://github.com/acme/api/pull/42#r1",
        at: ago(1800),
      },
    ],
    comments: [
      {
        author: "github-actions",
        bot: true,
        state: null,
        url: "https://github.com/acme/api/pull/42#c1",
        at: ago(360),
        body: "<!-- deploy-comment -->\n### 🚀 Preview deployed\n\n**Build:** `a1b2c3d`\n\n**Available at:**\n- https://acme-123.web.preview.acme.test",
      },
      {
        author: "codecov",
        bot: true,
        state: null,
        url: "https://github.com/acme/api/pull/42#c2",
        at: ago(1700),
        body: "## Coverage dropped 0.4%\n\n| File | Coverage | Δ |\n|:--|--:|--:|\n| src/auth.ts | 81.2% | -2.1% |\n| src/retry.ts | 94.0% | +0.3% |\n\n<details><summary>Details</summary>\n\n- [x] tests ran\n- [ ] integration suite\n</details>",
      },
    ],
    checks: [
      {
        name: "build",
        conclusion: "failure",
        url: "https://github.com/acme/api/actions/runs/1",
        summary: "",
        log: "src/auth.test.ts:\n  ✗ retries the configured number of times\n    expected 3, got 2",
      },
    ],
    error: null,
  },
];

/** The picker's rows for it, as `pr_choose.rs` words them. */
export function picked({
  threads,
  reviews,
  comments,
  checks,
  author,
  ...row
}: SaidOnPr): RepoFeedback {
  const { checkout_id } = row;
  const whole = (n: FeedbackNote) => [n.bot && "bot", n.author === author && "yours"];
  const entry = (
    key: string,
    item: FeedbackEntry["item"],
    why: (string | false)[] = [],
  ): FeedbackEntry => ({
    key,
    item,
    why: why.filter((w) => w !== false),
    resolved: item.kind === "thread" && item.resolved,
  });
  const items = [
    ...threads.map((t) =>
      entry(`t:${t.url}`, { kind: "thread", checkout_id, ...t }, [
        t.resolved && "resolved",
        t.outdated && "outdated",
        t.comments[t.comments.length - 1]?.author === author && "you replied last",
        t.comments.some((c) => c.bot) && "bot not approved",
      ]),
    ),
    ...reviews.map((r) => entry(`r:${r.url}`, { kind: "review", checkout_id, ...r }, whole(r))),
    ...comments.map((c) => entry(`c:${c.url}`, { kind: "comment", checkout_id, ...c }, whole(c))),
    ...checks.map((c) => entry(`k:${c.name}`, { kind: "check", checkout_id, ...c })),
  ];
  return {
    ...row,
    items: [...items.filter((e) => !e.resolved), ...items.filter((e) => e.resolved)],
  };
}

export const lastSent: Record<string, LastSent> = {
  "c-login-api": {
    number: 42,
    at: ago(120),
    agent: "Claude Code",
    what: "1 review thread and 1 failing check",
  },
};
