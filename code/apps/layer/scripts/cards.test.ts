import { describe, expect, test } from "bun:test";
import {
  answers,
  cards,
  current,
  onScreen,
  shortcut,
  type Card,
  type CardSources,
} from "../src/lib/cards";
import type { HandBack } from "../src/lib/hand-back";
import type { PaneInfo, TaskView } from "../src/lib/types";

const hand = (id: string, at: string, state: HandBack["state"] = "decision"): HandBack => ({
  id,
  state,
  text: `${id}?`,
  background: null,
  options: [],
  suggested: null,
  why: null,
  at: `2026-12-21T${at}:00Z`,
});

const pane = (id: string, task_id: string, over: Partial<PaneInfo> = {}): PaneInfo => ({
  id,
  task_id,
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

const task = (id: string) =>
  ({ id, name: id, issue_key: id.toUpperCase(), checkouts: [], branch: id }) as unknown as TaskView;

const from = (over: Partial<CardSources>): CardSources => ({
  tasks: [task("a"), task("b")],
  panes: [],
  waitingPanes: [],
  agents: [],
  prs: {},
  needs: [],
  runs: [],
  held: [],
  backlog: [],
  ...over,
});
const ids = (over: Partial<CardSources>) => cards(from(over)).map((c) => c.id);

describe("what needs you, as one list (HAND-4)", () => {
  test("two agents in one task that each ask are two cards, the oldest first", () => {
    const panes = [
      pane("p1", "a", { hand_back: hand("late", "11:00") }),
      pane("p2", "a", { hand_back: hand("early", "09:00") }),
    ];
    const list = cards(from({ panes }));
    expect(list.map((c) => c.id)).toEqual(["decision:early", "decision:late"]);
    expect(list.map((c) => c.kind === "decision" && c.decision.paneId)).toEqual(["p2", "p1"]);
  });

  test("a question from an agent not put back, or that exited, is still asked", () => {
    const saved = {
      id: "s1",
      task_id: "b",
      kind: "agent" as const,
      agent_id: "claude",
      cwd: "/w",
      title: null,
      hand_back: hand("saved", "08:00"),
    };
    const panes = [pane("p1", "a", { running: false, hand_back: hand("gone", "09:00") })];
    expect(ids({ panes, waitingPanes: [saved] })).toEqual(["decision:saved", "decision:gone"]);
  });

  test("done and waiting for someone else make no card", () => {
    const panes = [
      pane("p1", "a", { activity: "done", hand_back: hand("x", "09:00", "done") }),
      pane("p2", "b", { activity: "done", hand_back: hand("y", "09:00", "waiting") }),
    ];
    expect(ids({ panes })).toEqual([]);
  });

  test("a task where one agent asks and another needs permission has a card for each", () => {
    const panes = [
      pane("p1", "a", { hand_back: hand("q", "09:00") }),
      pane("p2", "a", { activity: "asking", acp: true, activity_since: "now" }),
    ];
    const list = cards(from({ panes }));
    expect(list.map((c) => c.kind)).toEqual(["decision", "permission"]);
    // A terminal's question is answered in the terminal.
    const terminal = [pane("p2", "a", { activity: "asking" })];
    expect(cards(from({ panes: terminal })).map((c) => c.kind)).toEqual(["wait"]);
  });
});

describe("the card on screen", () => {
  const list = (...names: string[]) => names.map((id) => ({ id }) as Card);

  test("stays while the list changes around it", () => {
    expect(current(list("new", "a", "b"), "a", [])?.id).toBe("a");
    expect(current(list("new", "b"), "a", [])?.id).toBe("new");
  });

  test("a skipped one comes back after the others, the first skipped first", () => {
    expect(current(list("a", "b", "c"), null, ["a"])?.id).toBe("b");
    expect(current(list("a", "b"), null, ["b", "a"])?.id).toBe("b");
    expect(current([], null, ["a"])).toBeNull();
  });
});

describe("a card whose agent moved on", () => {
  const card = (id: string, kind = "decision") => ({ id, kind }) as Card;
  const none = { skipped: [], sent: new Set<string>() };

  test("stays, with nothing to send, until it is skipped", () => {
    const a = card("a");
    const b = card("b");
    expect(onScreen([a, b], { ...none, shown: "a", last: a })).toEqual({ card: a, gone: false });
    expect(onScreen([b], { ...none, shown: "a", last: a })).toEqual({ card: a, gone: true });
    expect(onScreen([b], { ...none, shown: null, last: a })).toEqual({ card: b, gone: false });
  });

  test("one that was answered goes, and so does a row its own action settled", () => {
    const b = card("b");
    const sent = new Set(["a"]);
    expect(onScreen([b], { skipped: [], sent, shown: "a", last: card("a") }).card).toBe(b);
    const plan = card("p", "plan");
    expect(onScreen([b], { ...none, shown: "p", last: plan }).card).toBe(b);
  });
});

describe("the keys", () => {
  const press = (key: string, over = {}) =>
    shortcut({ key, typing: false, mod: false, ...over }, 2);

  test("a number picks an option that is there", () => {
    expect(press("1")).toEqual({ pick: 0 });
    expect(press("3")).toBeNull();
    expect(press("0")).toBeNull();
    expect([press("s"), press("O"), press("Escape")]).toEqual(["skip", "open", "close"]);
  });

  test("while typing, or with a modifier held, a key is not an answer", () => {
    for (const key of ["1", "s", "o", "Escape"]) {
      expect(press(key, { typing: true })).toBeNull();
      expect(press(key, { mod: true })).toBeNull();
    }
  });
});

describe("which cards take an answer in words (HAND-6)", () => {
  const need = { id: "n", at: "", paneId: "h", taskId: "a", key: "A", text: "Q?", seen: true };
  const wait = (over: Partial<PaneInfo>, finish = false): Card => ({
    kind: "wait",
    id: "wait:x",
    key: "A",
    wait: { id: "x", key: "A", why: "", task: task("a"), pane: pane("p", "a", over), finish },
  });

  test("the Henchman's go to it, an agent's to the agent", () => {
    expect(answers({ kind: "need", id: "need:n", key: "A", need })).toBe("henchman");
    expect(answers(wait({ activity: "done" }))).toBe("agent");
  });

  test("each time an agent stops is a card of its own, and so is each agent", () => {
    const id = (over: Partial<PaneInfo>, name = "p") => {
      return ids({ panes: [pane(name, "a", over)] })[0];
    };
    const first = id({ activity: "done", activity_since: "2026-01-01T10:00:00Z" });
    expect(first).toBeDefined();
    expect(id({ activity: "done", activity_since: "2026-01-01T11:00:00Z" })).not.toBe(first);
    expect(id({ activity: "done", activity_since: "2026-01-01T10:00:00Z" }, "q")).not.toBe(first);
  });

  test("one at a terminal's question, out of budget, exited or merged takes none", () => {
    expect(answers(wait({ activity: "asking" }))).toBeNull();
    expect(answers(wait({ activity: "done", notice: "usage_limit" }))).toBeNull();
    expect(answers(wait({ activity: "done", running: false }))).toBeNull();
    expect(answers(wait({ activity: "done" }, true))).toBeNull();
  });
});
