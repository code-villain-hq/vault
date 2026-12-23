/**
 * Agents that handed back (HAND-1), with `?cards=1`: one decision with
 * options, one in words, one asked by an agent not put back, one whose
 * answer is refused, a conversation asking permission, and tasks that are
 * done and waiting.
 */
import { emit } from "@tauri-apps/api/event";
import type { HandBack } from "../lib/hand-back";
import type { PaneInfo, TaskView, WaitingPane } from "../lib/types";

type Args = Record<string, unknown>;
interface World {
  tasks: TaskView[];
  panes: PaneInfo[];
  waiting: WaitingPane[];
}

const hand = (id: string, minutes: number, over: Partial<HandBack>): HandBack => ({
  id,
  state: "decision",
  text: "",
  background: null,
  options: [],
  suggested: null,
  why: null,
  at: new Date(Date.now() - minutes * 60_000).toISOString(),
  ...over,
});

export function cardsAnswers(world: World) {
  if (new URLSearchParams(location.search).has("cards")) {
    const like = world.panes.find((p) => p.kind === "agent" && p.task_id !== "chat" && !p.acp);
    const add = (id: string, task: number, back: HandBack) => {
      const t = world.tasks[task % world.tasks.length];
      if (!like || !t) return;
      world.panes.push({
        ...like,
        id,
        task_id: t.id,
        running: true,
        notice: null,
        activity: "done",
        activity_since: back.at,
        topic: null,
        hand_back: back,
      });
    };
    const thread = { channel: "C0123ABCD", thread: "1797667997.231779" };
    add(
      "card-slack",
      5,
      hand("h9", 8, {
        state: "waiting",
        text: "Ana's answer in #payments.",
        slack: {
          ...thread,
          problem:
            "Layer can't read the Slack thread: the bot cannot see that conversation. Invite it first.",
        },
      }),
    );
    add(
      "card-1",
      0,
      hand("h1", 12, {
        text: "Use the booked property's name in old emails too, or only in new bookings?",
        background: "Old emails would need a resend of about 4,000 messages.",
        options: [
          { label: "Only new bookings", detail: null },
          { label: "Old ones too", detail: "Resent overnight, in batches." },
        ],
        suggested: 0,
        why: "nothing is resent",
      }),
    );
    add("card-2", 0, hand("h2", 5, { text: "What should the setting be called?" }));
    add(
      "card-3",
      1,
      hand("refused", 3, {
        text: "Keep the old endpoint for a release?",
        options: [
          { label: "Keep it", detail: null },
          { label: "Remove it", detail: null },
        ],
      }),
    );
    add(
      "card-4",
      2,
      hand("h4", 9, { state: "waiting", text: "for a review on the api pull request" }),
    );
    add(
      "card-5",
      3,
      hand("h5", 9, { state: "done", text: "the fix and its tests, pull request open" }),
    );
    // With the terminal beside it idle, the conversation's own question leads.
    for (const p of world.panes) if (p.id === "pane-claude") p.activity = "idle";
    const task = world.tasks[1];
    if (task)
      world.waiting.push({
        id: "saved-card",
        task_id: task.id,
        kind: "agent",
        agent_id: "claude",
        cwd: "/w",
        title: "Migration order",
        hand_back: hand("h6", 40, { text: "Run the migration before or after the release?" }),
      });
  }
  return {
    agent_said: () =>
      "The audit log page is behind the feature flag, with tests.\n\nOne thing left: the export button has no empty state. Shall I add one, or leave it for the design review?",
    tell_agent: (a: Args) => {
      const pane = world.panes.find((p) => p.id === a.paneId);
      if (pane) Object.assign(pane, { hand_back: null, activity: "working" });
      void emit("pty:activity", a.paneId);
      return null;
    },
    answer_decision: (a: Args) => {
      if (a.handId === "refused")
        throw new Error("It has moved on since it asked. Nothing was sent.");
      const pane = world.panes.find((p) => p.id === a.paneId);
      if (pane) Object.assign(pane, { hand_back: null, activity: "working" });
      const at = world.waiting.findIndex((p) => p.id === a.paneId);
      if (at >= 0) world.waiting.splice(at, 1);
      void emit("pty:activity", a.paneId);
      return null;
    },
  };
}
