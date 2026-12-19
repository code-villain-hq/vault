import { describe, expect, test } from "bun:test";
import {
  guardTally,
  learnedTotals,
  perTurn,
  spendingByAgent,
  spendingByRepo,
} from "../src/lib/spending";
import type { ProjectNotes } from "../src/lib/types-notes";
import type { Run, RunSpared } from "../src/lib/types-runs";

function run(
  agent: string,
  held_out: boolean | null,
  cost: number | null,
  turns = 1,
  spared?: Partial<RunSpared>,
): Run {
  return {
    agent,
    held_out,
    cost,
    turns,
    spared: spared
      ? {
          held_out: false,
          left_out: [],
          facts: [],
          guarded: true,
          redirects: 0,
          stuck: 0,
          ...spared,
        }
      : null,
  } as Run;
}

describe("spendingByAgent", () => {
  test("puts each agent's priced turns on the side it was drawn to", () => {
    const rows = spendingByAgent([
      run("claude", true, 4, 2),
      run("claude", false, 3, 3),
      run("claude", false, 3, 3),
      run("codex", false, null),
      run("gemini", null, 9),
    ]);
    expect(rows.map((r) => r.agent)).toEqual(["claude", "codex"]);
    expect(perTurn(rows[0].held)).toBe(2);
    expect(perTurn(rows[0].spared)).toBe(1);
    expect(rows[1].spared.runs).toBe(0);
    expect(perTurn(rows[1].held)).toBeNull();
  });
});

describe("guardTally", () => {
  test("adds up redirects and the times an agent still needed you, over watched runs only", () => {
    const t = guardTally([
      run("claude", false, 1, 1, { redirects: 2, stuck: 1 }),
      run("codex", false, 1, 1, { redirects: 1 }),
      run("claude", true, 1, 1, { guarded: false, redirects: 5 }),
      run("claude", false, 1),
    ]);
    expect(t).toEqual({ redirects: 3, stuck: 1, watched: 2 });
  });
});

describe("spendingByRepo", () => {
  const fact = (given: boolean) => ({ given }) as ProjectNotes["learned"][number];
  test("lists repositories that taught something, with what each agent leaves out", () => {
    const rows = spendingByRepo([
      {
        project_id: "api",
        notes: [],
        learned: [fact(true), fact(false), fact(false)],
        left_out: {
          claude: { sessions: 9, tools: ["Skill", "TodoWrite"] },
          codex: { sessions: 2, tools: [] },
        },
      },
      { project_id: "web", notes: [], learned: [], left_out: {} },
      {
        project_id: "app",
        notes: [],
        learned: [],
        left_out: { copilot: { sessions: 14, tools: ["github-mcp-server"] } },
      },
    ]);
    expect(rows.map((r) => r.projectId)).toEqual(["app", "api"]);
    expect(rows[1]).toEqual({
      projectId: "api",
      leftOut: [{ agent: "claude", tools: ["Skill", "TodoWrite"] }],
      sessions: 9,
      given: 1,
      learning: 2,
    });
    expect(learnedTotals(rows)).toEqual({
      tools: 3,
      toolRepos: 2,
      given: 1,
      learned: 3,
      factRepos: 1,
    });
  });
});
