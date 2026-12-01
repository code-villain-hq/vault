/**
 * Layer's review of other people's pull requests (REV-15 to REV-18) for the
 * mock harness. acme/api#61 was reviewed and one finding posted before its
 * author pushed again, so it is out of date. acme/web#88 has no review:
 * Review with Layer runs four steps over a few seconds and finds three
 * things, one of them off the diff. acme/docs is not one of your
 * repositories.
 */
import { emit } from "@tauri-apps/api/event";
import type {
  ReviewProgress,
  ReviewRecord,
  TheirReview,
  TheirReviewState,
  TheirStart,
} from "../lib/types-review";
import { finding } from "./review";

const MIN = 60_000;

function record(now: number, findings: ReviewRecord["findings"]): ReviewRecord {
  return {
    started_ms: now - 3 * MIN,
    finished_ms: now - 2 * MIN,
    trigger: "user",
    auto_runs: 0,
    repos: [],
    findings,
    rejected: 1,
    fixed: [],
    fixed_total: 0,
    agreed: [],
    risk: "medium",
    risk_why: [],
    summary: "",
    parts: [],
    error: null,
    dismissed: [],
  };
}

function searchFindings() {
  return [
    finding("F1", "must_fix", "Results from an older query can replace newer ones", {
      repo: null,
      file: "src/search/useSearch.ts",
      line: 41,
      quote: "fetch(`/api/search?q=${q}`).then((r) => r.json()).then(setResults);",
      detail:
        "Each keystroke starts a request, and whichever answers last wins. A slow answer for “sea” can land after the one for “search” and show the wrong results.",
      check_note: "Typing two letters quickly in the test page showed the first query's results.",
      comment:
        "A slow answer for an earlier query can land after the latest one and overwrite it. Could this ignore answers for anything but the current query, or abort the previous request?",
    }),
    finding("F2", "should_fix", "The debounce is not cleared when the box unmounts", {
      repo: null,
      file: "src/search/SearchBox.tsx",
      line: 18,
      quote: "const t = setTimeout(() => onSearch(q), 200);",
      detail: "Leaving the page within 200 ms still runs a search for a box that is gone.",
      check_note: "No cleanup in the effect.",
      comment:
        "This timeout outlives the box if it unmounts. Clearing it in the effect's cleanup would stop the stray search.",
    }),
    finding("F3", "could_fix", "The ticket asks for a minimum of three letters", {
      repo: null,
      file: "src/search/config.ts",
      line: 3,
      requirement: "ACME-88",
      detail: "The ticket says searching starts at three letters; this starts at two.",
      check_note: "config.ts is not changed by the pull request.",
      comment: "The ticket asks for three letters before searching starts; MIN_CHARS here is 2.",
    }),
  ];
}

function webhookReview(now: number): TheirReview {
  return {
    repo: "acme/api",
    number: 61,
    url: "https://github.com/acme/api/pull/61",
    title: "Retry webhooks with backoff",
    author: "ana",
    branch: "ACME-61",
    head_sha: "0".repeat(40),
    base_sha: "1".repeat(40),
    ticket_key: "ACME-61",
    record: {
      ...record(now, [
        finding("W1", "must_fix", "A retry can run after the webhook was deleted", {
          repo: null,
          file: "src/hooks/retry.ts",
          line: 52,
          detail: "The retry reads the hook from its closure, not from the database.",
          comment: "A retry here still fires for a hook deleted in the meantime.",
        }),
        finding("W2", "should_fix", "Backoff has no ceiling", {
          repo: null,
          file: "src/hooks/backoff.ts",
          line: 9,
          comment: "Could the delay stop growing at some point, say an hour?",
        }),
      ]),
      summary: "Retries failed webhooks up to eight times, doubling the wait each time.",
    },
    off_diff: [],
    posted: [
      {
        id: "W1",
        url: "https://github.com/acme/api/pull/61#discussion_r1",
        sha: "0".repeat(40),
        at_ms: now - MIN,
      },
    ],
  };
}

export function theirReviewAnswers() {
  const now = Date.now();
  const states: Record<string, TheirReviewState> = {
    "https://github.com/acme/api/pull/61": { review: webhookReview(now), progress: null },
  };
  const changed = (url: string) => void emit("their-review:changed", `pull:${url}`);
  const state = (url: string) => states[url] ?? { review: null, progress: null };

  return {
    their_review: (a: Record<string, unknown>) => structuredClone(state(a.url as string)),
    their_review_start: (a: Record<string, unknown>): TheirStart => {
      const url = a.url as string;
      const repo = a.repo as string;
      if (repo === "acme/docs") return "not_registered";
      const s = state(url);
      if (s.progress) return "running";
      const names = [
        "Fetching the pull request",
        "Reading the ticket ACME-88",
        `Reviewing ${repo.split("/")[1]}`,
        "Checking findings",
      ];
      const p: ReviewProgress = {
        stage: "Starting",
        done: 0,
        total: 0,
        started_ms: Date.now(),
        steps: names.map((name) => ({
          name,
          started_ms: null,
          finished_ms: null,
          note: "",
          actions: [],
        })),
        checks: [],
      };
      states[url] = { ...s, progress: p };
      names.forEach((name, i) => {
        setTimeout(() => {
          const prev = p.steps[i - 1];
          if (prev) prev.finished_ms = Date.now();
          p.steps[i]!.started_ms = Date.now();
          p.stage = name;
          states[url] = { ...state(url), progress: structuredClone(p) };
          void emit("their-review:progress", [`pull:${url}`, structuredClone(p)]);
        }, i * 1200);
      });
      setTimeout(
        () => {
          const head = `${a.number as number}`.padEnd(40, "c");
          const earlier = state(url).review;
          states[url] = {
            progress: null,
            review: {
              repo,
              number: a.number as number,
              url,
              title: "Speed up the search box",
              author: "bo",
              branch: `ACME-${a.number as number}`,
              head_sha: head,
              base_sha: "2".repeat(40),
              ticket_key: "ACME-88",
              record: {
                ...record(Date.now(), searchFindings()),
                started_ms: p.started_ms,
                finished_ms: Date.now(),
                summary: "Searches as you type, after 200 ms, and shows the first twenty results.",
              },
              off_diff: ["F3"],
              posted: earlier?.posted ?? [],
            },
          };
          changed(url);
        },
        names.length * 1200 + 400,
      );
      changed(url);
      return "started";
    },
    their_review_dismiss: (a: Record<string, unknown>) => {
      const r = state(a.url as string).review;
      const f = r?.record.findings.find((x) => x.id === a.findingId);
      if (f) f.dismissed = a.dismissed as boolean;
      return structuredClone(state(a.url as string));
    },
    their_review_post: (a: Record<string, unknown>) => {
      const r = state(a.url as string).review;
      if (!r) throw new Error("this pull request has no review");
      const picks = a.picks as { id: string; comment: string }[];
      r.posted = [
        ...r.posted.filter((p) => !picks.some((x) => x.id === p.id)),
        ...picks.map((x, n) => ({
          id: x.id,
          url: r.off_diff.includes(x.id)
            ? `${r.url}#pullrequestreview-1`
            : `${r.url}#discussion_r${10 + n}`,
          sha: r.head_sha,
          at_ms: Date.now(),
        })),
      ];
      return structuredClone(state(a.url as string));
    },
  };
}
