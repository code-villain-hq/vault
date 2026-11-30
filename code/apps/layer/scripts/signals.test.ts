import { describe, expect, test } from "bun:test";
import {
  countWords,
  frameWords,
  hotFrom,
  investigatePrompt,
  ownFrame,
  sourceWords,
  squeeze,
  standingWords,
  startedWords,
} from "../src/lib/signal-words";
import type { SignalProblem } from "../src/lib/types-signals";

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const NOW = Date.parse("2026-11-29T12:00:00Z");

const problem = (over: Partial<SignalProblem> = {}): SignalProblem => ({
  id: "x",
  repo: "p-api",
  repoName: "api",
  environment: "production",
  name: "Timeout calling payment-gateway after <n> s",
  state: "known",
  firstSeen: NOW - 3 * DAY,
  lastSeen: NOW - 2 * MIN,
  count: 12,
  more: false,
  buckets: [],
  step: HOUR,
  release: null,
  lastHour: 0,
  timesUsual: null,
  backFromDismissed: false,
  releases: [],
  lines: [],
  source: "loki",
  people: null,
  stack: null,
  link: null,
  sourceError: null,
  readAt: NOW - MIN,
  chat: null,
  ticket: null,
  ...over,
});

describe("when a problem started (SIG-7)", () => {
  test("one that started inside the range says how long ago", () => {
    const p = problem({ firstSeen: NOW - 42 * MIN });
    expect(startedWords(p, DAY, NOW)).toEqual({ text: "first 42m ago", long: false });
  });

  test("one older than the range says how long it has been known, and is tinted as old", () => {
    const p = problem({ firstSeen: NOW - 9 * DAY });
    expect(startedWords(p, DAY, NOW)).toEqual({ text: "known for 1w", long: true });
  });
});

describe("how often it happened (SIG-7)", () => {
  test("one line is a line, and a capped read says at least", () => {
    expect(countWords(problem({ count: 1 }))).toBe("1 log line");
    expect(countWords(problem({ count: 1200, more: true }))).toBe("at least 1,200 log lines");
  });

  test("PostHog's say times and to how many people", () => {
    expect(countWords(problem({ source: "posthog", count: 48, people: 12 }))).toBe(
      "48 times to 12 people",
    );
    expect(countWords(problem({ source: "posthog", count: 1, people: 1 }))).toBe(
      "1 time to 1 person",
    );
  });
});

describe("where a problem stands (SIG-7)", () => {
  test("one that started with a release names the tag and warns", () => {
    const p = problem({ state: "release", release: { tag: "v2.14.0", at: NOW - HOUR } });
    expect(standingWords(p, NOW)).toEqual({
      text: "Started with v2.14.0, released an hour ago",
      tone: "warn",
    });
  });

  test("a spike says how many times its usual rate", () => {
    const p = problem({ state: "spiking", timesUsual: 9, lastHour: 1400 });
    expect(standingWords(p, NOW).text).toBe("9× its usual rate in the last hour, 1,400 lines");
  });

  test("one that came back after a dismissal says so", () => {
    const p = problem({ state: "new", firstSeen: NOW - 5 * HOUR, backFromDismissed: true });
    expect(standingWords(p, NOW).text).toBe(
      "Not seen before 5 hours ago, back after you dismissed it",
    );
  });

  test("a known problem only says when it was last seen", () => {
    expect(standingWords(problem(), NOW)).toEqual({ text: "Last seen 2 minutes ago", tone: "" });
  });
});

describe("a source that cannot be read (SIG-5)", () => {
  test("says nothing while it reads, and since when once it fails", () => {
    expect(sourceWords("loki", null, NOW)).toBeNull();
    expect(sourceWords("loki", "403", null)).toBe("Loki: can't read it yet. 403");
    expect(sourceWords("loki", "403", NOW)).toMatch(/^Loki: can't read since \d\d:\d\d\. 403$/);
  });

  test("names the source it is", () => {
    expect(sourceWords("posthog", "429", null)).toBe("PostHog: can't read it yet. 429");
  });
});

describe("a sparkline's bars", () => {
  test("few enough buckets are drawn as they are", () => {
    expect(squeeze([1, 2, 3], 24)).toEqual([1, 2, 3]);
  });

  test("more are summed from the newest end, so the last bar is the current one", () => {
    expect(squeeze([1, 1, 1, 1, 1, 5, 5], 3)).toEqual([1, 3, 11]);
  });
});

describe("which bars are drawn hot (SIG-7)", () => {
  test("a new problem is hot from when it started", () => {
    const p = problem({ state: "new", firstSeen: NOW - 6 * HOUR });
    expect(hotFrom(p, 24, DAY, NOW)).toBe(18);
  });

  test("a spike is hot for its last hour only", () => {
    expect(hotFrom(problem({ state: "spiking" }), 24, DAY, NOW)).toBe(23);
  });

  test("one that started before the range is hot from its first bar", () => {
    const p = problem({ state: "release", firstSeen: NOW - 2 * DAY });
    expect(hotFrom(p, 24, DAY, NOW)).toBe(0);
  });

  test("a known problem has no hot bars", () => {
    expect(hotFrom(problem(), 24, DAY, NOW)).toBeNull();
  });
});

describe("Investigate's first prompt (SIG-10)", () => {
  test("asks for the cause without changes and carries the facts, the link and the newest lines", () => {
    const lines = Array.from({ length: 12 }, (_, i) => ({
      time: NOW - i * MIN,
      line: `line ${i}`,
      labels: {},
    }));
    const prompt = investigatePrompt(
      problem({ lines, link: "https://acme.grafana.net/explore" }),
      "last 24 hours",
      NOW,
    );
    expect(prompt).toStartWith("Look into this production problem from Loki");
    expect(prompt).toContain("Change nothing yet.");
    expect(prompt).toContain("Repository: api, environment: production.");
    expect(prompt).toContain("12 log lines in the last 24 hours");
    expect(prompt).toContain("Its lines in Grafana: https://acme.grafana.net/explore");
    expect(prompt).toContain("line 9");
    expect(prompt).not.toContain("line 10");
  });

  test("leaves out the link when there is none, without an empty line twice", () => {
    const prompt = investigatePrompt(problem(), "last hour", NOW);
    expect(prompt).not.toContain("Grafana:");
    expect(prompt).not.toContain("\n\n\n");
  });
});

const STACK = {
  kind: "RateLimitError",
  message: "429 Too Many Requests",
  frames: [
    { function: "fetchJson", file: "node_modules/ky/core.js", line: 208, inApp: false },
    { function: "searchHotels", file: "src/lib/supplier.ts", line: 88, inApp: true },
    { function: "", file: "src/routes/search.ts", line: null, inApp: true },
  ],
};

describe("a PostHog stack trace (SIG-9)", () => {
  test("the frame to look at is the innermost in the service's own code", () => {
    expect(ownFrame(STACK.frames)).toBe(1);
    expect(ownFrame([STACK.frames[0]])).toBe(-1);
  });

  test("a frame reads as its function and where it is, or anonymous", () => {
    expect(frameWords(STACK.frames[1])).toBe("searchHotels (src/lib/supplier.ts:88)");
    expect(frameWords(STACK.frames[2])).toBe("<anonymous> (src/routes/search.ts)");
  });

  test("Investigate carries PostHog's link, the tools and the stack with its own frame marked", () => {
    const prompt = investigatePrompt(
      problem({
        source: "posthog",
        people: 3,
        stack: STACK,
        link: "https://eu.posthog.com/project/1/error-tracking/abc",
      }),
      "last 24 hours",
      NOW,
    );
    expect(prompt).toStartWith("Look into this production problem from PostHog");
    expect(prompt).toContain("12 times to 3 people in the last 24 hours");
    expect(prompt).toContain(
      "Its issue in PostHog: https://eu.posthog.com/project/1/error-tracking/abc",
    );
    expect(prompt).toContain("signal_get (id x) and posthog_issue");
    expect(prompt).toContain("RateLimitError: 429 Too Many Requests");
    expect(prompt).toContain("→ searchHotels (src/lib/supplier.ts:88)");
    expect(prompt).toContain("  fetchJson (node_modules/ky/core.js:208) [library]");
    expect(prompt).not.toContain("grafana_logs");
  });
});
