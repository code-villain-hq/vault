/**
 * What spending less came to (ECON-9), for the Usage view's Spending less
 * page: per agent, what a turn cost with every tool and with tools left out;
 * per repository, what its launches leave out and the facts they are given;
 * and what the loop guard did. Pure, so it is tested on its own.
 */
import type { ProjectNotes } from "./types-notes";
import type { Run } from "./types-runs";

/** One side of an agent's holdout: priced runs with a turn. */
export interface CostSide {
  cost: number;
  turns: number;
  runs: number;
}

export interface AgentSpending {
  agent: string;
  held: CostSide;
  spared: CostSide;
}

/** Each agent drawn either way, by its priced runs with a turn; most runs first. */
export function spendingByAgent(runs: Run[]): AgentSpending[] {
  const by = new Map<string, AgentSpending>();
  for (const r of runs) {
    if (r.held_out === null || r.held_out === undefined) continue;
    let a = by.get(r.agent);
    if (!a) {
      a = {
        agent: r.agent,
        held: { cost: 0, turns: 0, runs: 0 },
        spared: { cost: 0, turns: 0, runs: 0 },
      };
      by.set(r.agent, a);
    }
    if (r.cost === null || r.cost === undefined || r.turns < 1) continue;
    const side = r.held_out ? a.held : a.spared;
    side.cost += r.cost;
    side.turns += r.turns;
    side.runs++;
  }
  return [...by.values()].sort(
    (x, y) => y.held.runs + y.spared.runs - (x.held.runs + x.spared.runs),
  );
}

/** Cost per turn on one side, or null with no turn priced. */
export function perTurn(side: CostSide): number | null {
  return side.turns > 0 ? side.cost / side.turns : null;
}

/** The loop guard over these runs: redirects, and the times an agent went on in circles after one. */
export function guardTally(runs: Run[]): { redirects: number; stuck: number; watched: number } {
  let redirects = 0;
  let stuck = 0;
  let watched = 0;
  for (const r of runs) {
    if (!r.spared?.guarded) continue;
    watched++;
    redirects += r.spared.redirects;
    stuck += r.spared.stuck;
  }
  return { redirects, stuck, watched };
}

export interface RepoSpending {
  projectId: string;
  /** Tools left out, by agent id; only agents that leave something out. */
  leftOut: { agent: string; tools: string[] }[];
  /** Sessions learned from: the most any one agent had here. */
  sessions: number;
  given: number;
  learning: number;
}

/** A row per repository with anything learned, most sessions first. */
export function spendingByRepo(notes: ProjectNotes[]): RepoSpending[] {
  return notes
    .map((n) => {
      const agents = Object.entries(n.left_out ?? {});
      const given = n.learned.filter((f) => f.given).length;
      return {
        projectId: n.project_id,
        leftOut: agents
          .filter(([, l]) => l.tools.length > 0)
          .map(([agent, l]) => ({ agent, tools: l.tools })),
        sessions: Math.max(0, ...agents.map(([, l]) => l.sessions)),
        given,
        learning: n.learned.length - given,
      };
    })
    .filter((r) => r.sessions > 0 || r.given + r.learning > 0)
    .sort((a, b) => b.sessions - a.sessions);
}

/** The totals across repositories: distinct tools left out, and facts given of those learned. */
export function learnedTotals(rows: RepoSpending[]): {
  tools: number;
  toolRepos: number;
  given: number;
  learned: number;
  factRepos: number;
} {
  const tools = new Set<string>();
  let toolRepos = 0;
  let given = 0;
  let learned = 0;
  let factRepos = 0;
  for (const r of rows) {
    if (r.leftOut.length) toolRepos++;
    for (const l of r.leftOut) for (const t of l.tools) tools.add(`${l.agent}:${t}`);
    given += r.given;
    learned += r.given + r.learning;
    if (r.given) factRepos++;
  }
  return { tools: tools.size, toolRepos, given, learned, factRepos };
}
