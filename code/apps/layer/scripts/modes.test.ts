import { describe, expect, test } from "bun:test";
import { needsYou, taskAgents } from "../src/lib/derive";
import type { HandBack } from "../src/lib/hand-back";
import { facts, sortTask, waiting } from "../src/lib/lair";
import { modeNeedsYou, paneMode, taskMode } from "../src/lib/modes";
import type { PaneInfo, TaskView } from "../src/lib/types";

const hand = (state: HandBack["state"], text: string): HandBack => ({
  id: text,
  state,
  text,
  background: null,
  options: [],
  suggested: null,
  why: null,
  at: "2026-12-21T10:00:00Z",
});

const pane = (over: Partial<PaneInfo> = {}): PaneInfo => ({
  id: "p",
  task_id: "t",
  checkout_id: null,
  kind: "agent",
  title: "Claude Code",
  agent_id: "claude",
  cwd: "/w",
  running: true,
  exit_code: null,
  started_at: "",
  last_output_at: "",
  notice: null,
  activity: "idle",
  activity_since: "",
  topic: null,
  acp: false,
  spared: null,
  ...over,
});

const task = { id: "t", name: "t", issue_key: "T-1", checkouts: [] } as unknown as TaskView;

const says = (over: Partial<PaneInfo>) => {
  const m = paneMode(pane(over));
  return m && `${m.word} ${m.text}`.trim();
};

describe("what an agent needs, in words (HAND-3)", () => {
  test("each mode has its word and the agent's own reason", () => {
    const question = hand("decision", "Old emails too?");
    expect(says({ hand_back: question })).toBe("Decide: Old emails too?");
    expect(says({ activity: "asking" })).toBe("Allow: it asks to run something");
    expect(says({ activity: "done" })).toBe("Stopped: it hasn't said why");
    expect(says({ activity: "working" })).toBe("Working");
    expect(says({ hand_back: hand("waiting", "for a review") })).toBe("Waiting: for a review");
    const slack = { channel: "C1", thread: "1.0", problem: null };
    const ana = { ...hand("waiting", "Ana's answer"), slack };
    expect(says({ hand_back: ana })).toBe("Waiting: Ana's answer");
    expect(
      says({
        hand_back: {
          ...ana,
          slack: { ...slack, problem: "Layer can't read the Slack thread: not connected" },
        },
      }),
    ).toBe("Waiting: Ana's answer (Layer can't read the Slack thread: not connected)");
    expect(says({ activity: "done", hand_back: hand("done", "the fix") })).toBe("Done: the fix");
    expect(says({ notice: "usage_limit", activity: "asking" })).toBe("Stopped: out of budget");
    expect(says({ notice: "trust_prompt", activity: "asking" })).toBe(
      "Allow: it asks to trust its folder",
    );
  });

  test("a question it has yet to end its turn on is not yours yet", () => {
    expect(says({ activity: "working", hand_back: hand("decision", "Which?") })).toBe("Working");
  });

  test("a question outlives the agent that asked it; nothing else does", () => {
    expect(says({ running: false, hand_back: hand("decision", "Which?") })).toBe("Decide: Which?");
    expect(says({ running: false, hand_back: hand("done", "x") })).toBeNull();
  });

  test("a chat, a shell and an agent at its prompt say nothing", () => {
    expect(says({ task_id: "chat", activity: "asking" })).toBeNull();
    expect(says({ kind: "shell" })).toBeNull();
    expect(says({})).toBeNull();
  });

  test("one Layer is about to ask why it stopped is not yours yet (HAND-2)", () => {
    const held = pane({ activity: "done", held: true });
    expect(needsYou(held)).toBe(false);
    expect(paneMode(held)?.kind).toBe("waiting");
    expect(sortTask(facts([held], [], 0)).group).not.toBe("needs_you");
    expect(waiting([task], [held], {})).toEqual([]);
  });

  test("a task's row in Needs you opens the agent that needs you, not one that is done", () => {
    const done = pane({ id: "a", activity: "done", hand_back: hand("done", "the fix") });
    const silent = pane({ id: "b", activity: "done" });
    expect(waiting([task], [done, silent], {})[0]?.pane?.id).toBe("b");
  });

  test("a task reads as the agent in it that needs you most", () => {
    const working = pane({ activity: "working" });
    const deciding = pane({ hand_back: hand("decision", "Which?") });
    const done = pane({ hand_back: hand("done", "x") });
    expect(taskMode([done, working, deciding])?.kind).toBe("decide");
    expect(taskMode([done, working])?.kind).toBe("working");
    expect(taskMode([])).toBeNull();
  });

  test("only what waits for you is counted and lights the task's dot", () => {
    const decision = pane({ hand_back: hand("decision", "Which?") });
    const done = pane({ activity: "done", hand_back: hand("done", "x") });
    expect([needsYou(decision), needsYou(done)]).toEqual([true, false]);
    expect(taskAgents([done], "t").waiting).toBe(false);
    expect(["decide", "allow", "stopped"].every((k) => modeNeedsYou(k as "decide"))).toBe(true);
    expect(modeNeedsYou("waiting")).toBe(false);
  });
});
