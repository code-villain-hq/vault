import type { AcpEntry, AcpView } from "./types";

/**
 * A conversation's entries after `view` (ACP-7), in index order, keeping
 * every entry it did not change as the same object, so only those redraw.
 *
 * It used to copy every entry into a new array and sort it on each update,
 * and a reply streams in as an update per few tokens: in a conversation
 * hundreds of entries long, each token cost a sort of all of them. The
 * changes are almost always the last entry or a new one after it, so each
 * is put in place by a binary search and the list is otherwise only cut
 * where `base` says.
 */
export function mergeEntries(
  prev: readonly AcpEntry[],
  view: Pick<AcpView, "base" | "reset" | "entries">,
): AcpEntry[] {
  const from = view.reset ? prev.length : firstAt(prev, view.base);
  if (view.entries.length === 0 && from === 0) return prev as AcpEntry[];
  const out = view.reset ? [] : prev.slice(from);
  for (const e of view.entries) {
    if (e.index < view.base) continue;
    const at = firstAt(out, e.index);
    if (out[at]?.index === e.index) out[at] = e;
    else out.splice(at, 0, e);
  }
  return out;
}

/** Where the first entry at or after `index` is, or the end. */
function firstAt(list: readonly AcpEntry[], index: number): number {
  let lo = 0;
  let hi = list.length;
  // The last is the usual answer, so it is asked first.
  if (hi > 0 && list[hi - 1].index < index) return hi;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid].index < index) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** What Layer itself said in a conversation, split for folding (ACP-19). */
export interface LayerSaid {
  /** The bracket's words after "villain-layer", if any: "finished", "from the Henchman". */
  tag: string;
  /** The rest of its first line. */
  first: string;
  /** Everything after the first line; empty when there is none. */
  rest: string;
}

/**
 * A message Layer typed for the user (`[villain-layer · …] …`), or null for
 * the user's own words. The Henchman is sent one each time agents finish a
 * turn, with every standing order in it, and its conversation was nothing
 * but those.
 */
export function layerSaid(text: string): LayerSaid | null {
  const m = /^\[villain-layer(?: · ([^\]]*))?\] ?/.exec(text);
  if (!m) return null;
  const body = text.slice(m[0].length);
  const nl = body.indexOf("\n");
  return {
    tag: m[1] ?? "",
    first: nl < 0 ? body : body.slice(0, nl),
    rest: nl < 0 ? "" : body.slice(nl + 1).trim(),
  };
}

/** What a conversation draws: an entry as it is, or a run of them folded (ACP-24). */
export type AcpItem =
  | { kind: "entry"; entry: AcpEntry }
  | { kind: "run"; key: number; entries: AcpEntry[]; summary: string; working: boolean };

type ToolEntry = Extract<AcpEntry, { kind: "tool" }>;

/**
 * Tool calls and thoughts that follow one another, folded into one row
 * (ACP-24). An agent runs dozens of commands a turn, and each was a row with
 * a "Thinking" line between. What needs the user stays out of the fold: a
 * failed call, an edit waiting on a question; and so do the calls still
 * running at a run's end, to show the step the agent is on.
 */
export function foldRuns(entries: readonly AcpEntry[]): AcpItem[] {
  const out: AcpItem[] = [];
  let run: AcpEntry[] = [];
  const flush = () => {
    if (run.length === 0) return;
    // The calls still running at the end, with the thoughts among them.
    let live = run.length;
    for (let i = run.length - 1; i >= 0; i--) {
      const e = run[i];
      if (e.kind === "tool" && e.status === "completed") break;
      if (e.kind === "tool") live = i;
    }
    const folded = run.slice(0, live);
    if (folded.length >= 2 && folded.some((e) => e.kind === "tool")) {
      out.push({
        kind: "run",
        key: folded[0].index,
        entries: folded,
        summary: summarise(folded),
        working: folded.some((e) => e.kind === "tool" && e.status === "in_progress"),
      });
    } else for (const entry of folded) out.push({ kind: "entry", entry });
    for (const entry of run.slice(live)) out.push({ kind: "entry", entry });
    run = [];
  };
  for (const entry of entries) {
    if (entry.kind === "thought" || (entry.kind === "tool" && !standsAlone(entry))) {
      run.push(entry);
      continue;
    }
    flush();
    out.push({ kind: "entry", entry });
  }
  flush();
  return out;
}

/** A failed call shows why; an edit waiting on a question shows what it would write. */
export function standsAlone(tool: ToolEntry): boolean {
  return (
    tool.status === "failed" ||
    (tool.status === "pending" && tool.content.some((c) => c.type === "diff"))
  );
}

/** By kind, the protocol's `ToolKind`: what a folded run did, as a sentence. */
const DID: Record<string, [string, string, string]> = {
  execute: ["Ran", "command", "commands"],
  read: ["Read", "file", "files"],
  edit: ["Edited", "file", "files"],
  delete: ["Deleted", "file", "files"],
  move: ["Moved", "file", "files"],
  search: ["Searched", "time", "times"],
  fetch: ["Fetched", "page", "pages"],
};

function summarise(entries: readonly AcpEntry[]): string {
  const counts = new Map<string, number>();
  let thoughts = 0;
  for (const e of entries) {
    if (e.kind === "thought" || (e.kind === "tool" && e.tool === "think")) thoughts++;
    else if (e.kind === "tool") {
      const kind = DID[e.tool] ? e.tool : "other";
      counts.set(kind, (counts.get(kind) ?? 0) + 1);
    }
  }
  const parts = [...counts].map(([kind, n]) => {
    const [verb, one, many] = DID[kind] ?? ["Used", "tool", "tools"];
    if (n === 1 && one === "time") return `${verb.toLowerCase()} once`;
    return `${verb.toLowerCase()} ${n} ${n === 1 ? one : many}`;
  });
  if (thoughts > 0) parts.push(thoughts === 1 ? "thought once" : `thought ${thoughts} times`);
  const text = parts.join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}
