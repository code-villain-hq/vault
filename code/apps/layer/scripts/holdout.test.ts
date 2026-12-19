import { describe, expect, test } from "bun:test";
import type { Run } from "../src/lib/types-runs";
import { HOLDOUT_RUNS, holdoutSaving } from "../src/lib/usage";

function runs(agent: string, held_out: boolean, n: number, cost: number, turns = 1): Run[] {
  return Array.from({ length: n }, () => ({ agent, held_out, cost, turns }) as Run);
}

describe("holdoutSaving", () => {
  test("says nothing until each side has enough priced runs", () => {
    const saved = holdoutSaving([...runs("claude", true, 3, 1), ...runs("claude", false, 30, 1)]);
    expect(saved).toEqual({ held: 3, spared: 30, saving: null });
    expect(
      holdoutSaving(runs("claude", false, 3, 1).map((r) => ({ ...r, held_out: null }))),
    ).toBeNull();
  });

  test("measures cost per turn, not per run", () => {
    const saved = holdoutSaving([
      ...runs("claude", true, HOLDOUT_RUNS, 2, 2),
      ...runs("claude", false, HOLDOUT_RUNS, 0.8, 1),
    ]);
    expect(saved?.saving).toBeCloseTo(0.2);
  });

  test("a cheaper agent drawn more often on one side is no saving", () => {
    // Every agent costs the same with or without its tools; only the mix differs.
    const saved = holdoutSaving([
      ...runs("claude", true, 18, 1),
      ...runs("copilot", true, 2, 0.01),
      ...runs("claude", false, 2, 1),
      ...runs("copilot", false, 18, 0.01),
    ]);
    expect(saved?.saving).toBeCloseTo(0);
  });

  test("an agent priced on one side only counts on neither", () => {
    const saved = holdoutSaving([
      ...runs("claude", true, HOLDOUT_RUNS, 1),
      ...runs("claude", false, HOLDOUT_RUNS, 0.5),
      ...runs("codex", false, 5, 9),
    ]);
    expect(saved).toEqual({ held: HOLDOUT_RUNS, spared: HOLDOUT_RUNS, saving: 0.5 });
  });
});
