import { age, ago } from "./time";
import type { SignalProblem } from "./types-signals";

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

/** How often, in the view's range (SIG-7). */
export function countWords(p: SignalProblem): string {
  const n = p.count.toLocaleString("en-US");
  return `${p.more ? "at least " : ""}${n} log line${p.count === 1 ? "" : "s"}`;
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
        text: `${p.timesUsual ?? "Many"}× its usual rate in the last hour, ${p.lastHour.toLocaleString("en-US")} lines${back}`,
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
export function sourceWords(error: string | null, readAt: number | null): string | null {
  if (!error) return null;
  if (readAt === null) return `Loki: can't read it yet. ${error}`;
  const at = new Date(readAt).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  return `Loki: can't read since ${at}. ${error}`;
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
  const lines = p.lines
    .slice(0, 10)
    .map((l) => `${new Date(l.time).toISOString()} ${l.line}`)
    .join("\n");
  return [
    "Look into this production problem from Loki and tell me what causes it and how to fix it. Change nothing yet.",
    "",
    p.name,
    "",
    ...facts,
    p.explore ? `Its lines in Grafana: ${p.explore}` : "",
    "The logs tools (grafana_logs, grafana_labels) read more of them.",
    "",
    "The newest lines:",
    "```",
    lines,
    "```",
  ]
    .filter((l, i, all) => l !== "" || all[i - 1] !== "")
    .join("\n");
}
