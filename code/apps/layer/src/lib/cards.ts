import { CHAT_TASK_ID, paneName } from "./derive";
import { decides, type HandBack } from "./hand-back";
import { waiting, type Waiting } from "./lair";
import type { MergedRow } from "./merged";
import type { AgentStatus, CheckoutPr, PaneInfo, TaskView, WaitingPane } from "./types";
import type { HenchmanNeed } from "./types-henchman";
import type { RoutineRun } from "./types-routines";

/** An agent's decision (HAND-1), wherever its pane is: running, exited, or not put back yet. */
export interface Decision {
  paneId: string;
  task: TaskView;
  hand: HandBack;
  /** The agent's name, as its card says who asks. */
  who: string;
}

/**
 * One thing that needs the user: a row in Needs you (HEN-5), and a card
 * (HAND-4). One list for both, so they cannot disagree.
 */
export type Card = { id: string; key: string | null; title?: string; at?: string } & (
  | { kind: "decision"; decision: Decision }
  | { kind: "plan"; run: RoutineRun }
  | { kind: "need"; need: HenchmanNeed }
  /** A permission question in a conversation, which a card can answer. */
  | { kind: "permission"; wait: Waiting; pane: PaneInfo }
  | { kind: "wait"; wait: Waiting }
  | { kind: "held"; row: MergedRow }
  | { kind: "backlog"; rows: MergedRow[] }
);

export interface CardSources {
  tasks: TaskView[];
  panes: PaneInfo[];
  waitingPanes: WaitingPane[];
  agents: AgentStatus[];
  prs: Record<string, CheckoutPr[]>;
  /** Oldest first, as the lair keeps them. */
  needs: HenchmanNeed[];
  runs: RoutineRun[];
  held: MergedRow[];
  backlog: MergedRow[];
}

/**
 * Whom an answer in words goes to (HAND-6), or null for a card that is not
 * answered so: a permission has its own options, a merged task is finished,
 * and an agent out of budget or at a terminal's question takes no words.
 */
export function answers(card: Card): "agent" | "henchman" | null {
  if (card.kind === "need") return "henchman";
  if (card.kind === "decision") return "agent";
  if (card.kind !== "wait" || card.wait.finish) return null;
  const pane = card.wait.pane;
  const still = pane?.activity === "done" || pane?.activity === "idle";
  return pane?.running && pane.kind === "agent" && still && !pane.notice ? "agent" : null;
}

/** Every decision asked of the user, the oldest first. */
export function decisions(
  tasks: TaskView[],
  panes: PaneInfo[],
  waitingPanes: WaitingPane[],
  agents: AgentStatus[] = [],
): Decision[] {
  const name = (id: string | null) => agents.find((a) => a.id === id)?.name ?? "Its agent";
  const asked = [
    ...panes
      .filter((p) => p.kind === "agent" && p.task_id !== CHAT_TASK_ID && !p.notice && decides(p))
      .map((p) => ({ p, who: paneName(p) })),
    ...waitingPanes
      .filter((p) => p.task_id !== CHAT_TASK_ID && p.hand_back?.state === "decision")
      .map((p) => ({ p, who: p.title ?? name(p.agent_id) })),
  ];
  return asked
    .flatMap(({ p, who }) => {
      const task = tasks.find((t) => t.id === p.task_id);
      return task && p.hand_back ? [{ paneId: p.id, task, hand: p.hand_back, who }] : [];
    })
    .sort((a, b) => Date.parse(a.hand.at) - Date.parse(b.hand.at));
}

/** Runs on a ticket the user must answer (ROUT-21): plans ready first, then asks. */
function routineNeeds(runs: RoutineRun[]): RoutineRun[] {
  const mine = runs.filter((r) => r.task_id && (r.state === "plan" || r.state === "asking"));
  return [...mine.filter((r) => r.state === "plan"), ...mine.filter((r) => r.state === "asking")];
}

/** Everything that needs the user, in the order Needs you lists it. */
export function cards(from: CardSources): Card[] {
  const { tasks, panes } = from;
  const key = (t: TaskView) => t.issue_key ?? t.name;
  return [
    ...decisions(tasks, panes, from.waitingPanes, from.agents).map((decision): Card => ({
      kind: "decision",
      id: `decision:${decision.hand.id}`,
      key: key(decision.task),
      title: decision.task.name,
      at: decision.hand.at,
      decision,
    })),
    ...routineNeeds(from.runs).map((run): Card => ({
      kind: "plan",
      id: `run:${run.id}`,
      key: run.ticket,
      title: run.title,
      at: run.ended ?? run.started,
      run,
    })),
    ...[...from.needs].reverse().map((need): Card => ({
      kind: "need",
      id: `need:${need.id}`,
      key: need.key,
      at: need.at,
      need,
    })),
    ...waiting(tasks, panes, from.prs).map((wait): Card => {
      const pane = wait.pane;
      const head = { key: wait.key, title: wait.task?.name };
      if (pane?.acp && pane.activity === "asking" && !pane.notice)
        return {
          kind: "permission",
          // Each question is a card of its own: skipping one does not skip the next.
          id: `ask:${pane.id}:${pane.activity_since}`,
          ...head,
          at: pane.activity_since,
          wait,
          pane,
        };
      const stopped: Card = { kind: "wait", id: `wait:${wait.id}`, ...head, wait };
      if (!pane || answers(stopped) === null) return stopped;
      // Each time it stops is a card of its own: an answer to one is not for
      // the next, nor for another agent of the task.
      const { id, activity_since: at } = pane;
      return { ...stopped, id: `wait:${wait.id}:${id}:${at}`, at };
    }),
    ...from.held.map((row): Card => ({
      kind: "held",
      id: `held:${row.task_id}`,
      key: key(row.task),
      title: `${row.task.name}\n${row.why ?? ""}`,
      row,
    })),
    ...(from.backlog.length > 0
      ? [{ kind: "backlog", id: "backlog", key: "Merged earlier", rows: from.backlog } as Card]
      : []),
  ];
}

/**
 * The card to show: the one on screen while it is still there, however the
 * list moves around it; else the first not skipped; else the one skipped
 * longest ago.
 */
export function current(all: Card[], id: string | null, skipped: string[]): Card | null {
  const by = (want: string | null) => all.find((c) => c.id === want);
  return (
    by(id) ??
    all.find((c) => !skipped.includes(c.id)) ??
    skipped.map(by).find((c) => c !== undefined) ??
    null
  );
}

/**
 * What is drawn: `current`, or the question that was on screen and has gone
 * from the list unanswered, as its agent moved on. That one stays until it
 * is skipped: another in its place would take the keys meant for it.
 */
export function onScreen(
  left: Card[],
  at: { shown: string | null; last: Card | null; skipped: string[]; sent: ReadonlySet<string> },
): { card: Card | null; gone: boolean } {
  const { shown, last } = at;
  const asked = last && (last.kind === "permission" || answers(last) !== null);
  if (last && asked && last.id === shown && !at.sent.has(last.id)) {
    if (!left.some((c) => c.id === shown)) return { card: last, gone: true };
  }
  return { card: current(left, shown, at.skipped), gone: false };
}

export type Shortcut = { pick: number } | "skip" | "open" | "close";

/** What a key does on a card (HAND-4); while typing, it is only text. */
export function shortcut(
  e: { key: string; typing: boolean; mod: boolean },
  options: number,
): Shortcut | null {
  if (e.typing || e.mod) return null;
  const n = Number(e.key);
  if (/^[1-9]$/.test(e.key)) return n <= options ? { pick: n - 1 } : null;
  if (e.key === "s" || e.key === "S") return "skip";
  if (e.key === "o" || e.key === "O") return "open";
  return e.key === "Escape" ? "close" : null;
}
