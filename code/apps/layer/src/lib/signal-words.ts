import { age, ago } from "./time";
import type { SignalFrame, SignalKind, SignalProblem } from "./types-signals";

/**
 * What a Signals card says (§31), apart from drawing it, so it can be
 * tested without the window.
 */

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

/** When it started (SIG-7): "first 42m ago", or "known for 9d" once it is older than the range. */
export function startedWords(
  p: SignalProblem,
  rangeMs: number,
  now = Date.now(),
): { text: string; long: boolean } {
  const long = now - p.firstSeen > DAY;
  return now - p.firstSeen <= rangeMs
    ? { text: `first ${age(p.firstSeen, now)} ago`, long }
    : { text: `known for ${age(p.firstSeen, now)}`, long };
}

/** Where each source keeps its problems, as the user knows it. */
export const SOURCE_NAMES: Record<SignalKind, string> = { loki: "Loki", posthog: "PostHog" };

/** The unit a source counts in: log lines, or PostHog's exceptions. */
function unit(p: SignalProblem, n: number): string {
  return p.source === "posthog" ? (n === 1 ? "time" : "times") : n === 1 ? "log line" : "log lines";
}

/** How often, in the view's range (SIG-7): "at least 2,000 log lines", "48 times to 12 people". */
export function countWords(p: SignalProblem): string {
  const n = p.count.toLocaleString("en-US");
  const people =
    p.people === null
      ? ""
      : ` to ${p.people.toLocaleString("en-US")} ${p.people === 1 ? "person" : "people"}`;
  return `${p.more ? "at least " : ""}${n} ${unit(p, p.count)}${people}`;
}

/** The one line on where it stands (SIG-7), and its tone. */
export function standingWords(
  p: SignalProblem,
  now = Date.now(),
): { text: string; tone: "warn" | "" } {
  const back = p.backFromDismissed ? ", back after you dismissed it" : "";
  switch (p.state) {
    case "release":
      return {
        text: `Started with ${p.release?.tag ?? "a release"}, released ${p.release ? ago(p.release.at, now) : "lately"}${back}`,
        tone: "warn",
      };
    case "spiking":
      return {
        text: `${p.timesUsual ?? "Many"}× its usual rate in the last hour, ${p.lastHour.toLocaleString("en-US")} ${p.source === "posthog" ? unit(p, p.lastHour) : p.lastHour === 1 ? "line" : "lines"}${back}`,
        tone: "warn",
      };
    case "new":
      return { text: `Not seen before ${ago(p.firstSeen, now)}${back}`, tone: "" };
    case "dismissed":
      return { text: `Dismissed; last seen ${ago(p.lastSeen, now)}`, tone: "" };
    default:
      return { text: `Last seen ${ago(p.lastSeen, now)}${back}`, tone: "" };
  }
}

/** A source that cannot be read (SIG-5): "Loki: can't read since 10:42". */
export function sourceWords(
  kind: SignalKind,
  error: string | null,
  readAt: number | null,
): string | null {
  if (!error) return null;
  const name = SOURCE_NAMES[kind];
  if (readAt === null) return `${name}: can't read it yet. ${error}`;
  const at = new Date(readAt).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  return `${name}: can't read since ${at}. ${error}`;
}

/** The frame to look at first (SIG-9): the innermost in the service's own code. */
export function ownFrame(frames: SignalFrame[]): number {
  return frames.findIndex((f) => f.inApp);
}

/** One frame as a line: "charge (src/pay.ts:42)". */
export function frameWords(f: SignalFrame): string {
  const at = f.file ? `${f.file}${f.line === null ? "" : `:${f.line}`}` : "";
  const fn = f.function || "<anonymous>";
  return at ? `${fn} (${at})` : fn;
}

/** At most `max` bars, each the sum of the buckets it stands for, oldest first. */
export function squeeze(buckets: number[], max: number): number[] {
  if (buckets.length <= max) return buckets;
  const per = Math.ceil(buckets.length / max);
  const out: number[] = [];
  // From the newest end, so the last bar is always the current one.
  for (let end = buckets.length; end > 0; end -= per) {
    out.unshift(buckets.slice(Math.max(0, end - per), end).reduce((a, b) => a + b, 0));
  }
  return out;
}

/**
 * From which of `n` bars, spanning the range up to now, the status colour
 * starts (SIG-7): since it started, or the last hour of a spike; none
 * otherwise.
 */
export function hotFrom(
  p: SignalProblem,
  n: number,
  rangeMs: number,
  now = Date.now(),
): number | null {
  const since =
    p.state === "release" || p.state === "new"
      ? p.firstSeen
      : p.state === "spiking"
        ? now - HOUR
        : null;
  if (since === null) return null;
  const at = Math.floor(((since - (now - rangeMs)) / rangeMs) * n);
  return Math.min(n - 1, Math.max(0, at));
}

/** The chat's first prompt for Investigate (SIG-10). */
export function investigatePrompt(p: SignalProblem, rangeLabel: string, now = Date.now()): string {
  const facts = [
    `Repository: ${p.repoName}, environment: ${p.environment}.`,
    `${countWords(p)} in the ${rangeLabel}; first seen ${ago(p.firstSeen, now)}, last seen ${ago(p.lastSeen, now)}.`,
    standingWords(p, now).text + ".",
  ];
  const evidence =
    p.source === "posthog"
      ? [
          p.link ? `Its issue in PostHog: ${p.link}` : "",
          `The tools signal_get (id ${p.id}) and posthog_issue read more of it: its days and newest exceptions.`,
          "",
          ...(p.stack
            ? [
                `Its newest exception${p.stack.kind ? `, ${p.stack.kind}` : ""}${p.stack.message ? `: ${p.stack.message}` : ""}`,
                "```",
                ...p.stack.frames.slice(0, 20).map((f, i) => {
                  const mark = i === ownFrame(p.stack?.frames ?? []) ? "→ " : "  ";
                  return `${mark}${frameWords(f)}${f.inApp ? "" : " [library]"}`;
                }),
                "```",
                "Frames innermost first; → marks the first in the service's own code.",
              ]
            : []),
        ]
      : [
          p.link ? `Its lines in Grafana: ${p.link}` : "",
          "The logs tools (grafana_logs, grafana_labels) read more of them.",
          "",
          "The newest lines:",
          "```",
          p.lines
            .slice(0, 10)
            .map((l) => `${new Date(l.time).toISOString()} ${l.line}`)
            .join("\n"),
          "```",
        ];
  return [
    `Look into this production problem from ${SOURCE_NAMES[p.source]} and tell me what causes it and how to fix it. Change nothing yet. If I tell you to dismiss it, call signal_dismiss (id ${p.id}).`,
    "",
    p.name,
    "",
    ...facts,
    ...evidence,
  ]
    .filter((l, i, all) => l !== "" || all[i - 1] !== "")
    .join("\n");
}
