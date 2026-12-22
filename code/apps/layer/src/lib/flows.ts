import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { create } from "zustand";
import { useStore } from "../store";
import { api } from "./api";
import { setFlowRooms } from "./derive";
import { read, write } from "./persist";
import type { Flow, FlowStep } from "./types-flows";

/**
 * Flows (§33): kept by the backend on this Mac, read when the view opens
 * and again on each `flows:drawn` (`Watchers.tsx`). Which flow is open is
 * the window's own.
 */
interface FlowsStore {
  flows: Flow[] | null;
  open: string | null;
  refresh: () => Promise<void>;
  /** One flow as a command answered it, in its place. */
  put: (flow: Flow) => void;
  show: (id: string | null) => void;
  /** Whether the open flow's chat shows on the right (FLOW-13), for every flow. */
  chatShown: boolean;
  setChatShown: (shown: boolean) => void;
}

export const useFlows = create<FlowsStore>((set) => ({
  flows: null,
  open: read<string | null>("openFlow", null),
  refresh: async () => set({ flows: await api.flowsList() }),
  put: (flow) => set((s) => ({ flows: (s.flows ?? []).map((f) => (f.id === flow.id ? flow : f)) })),
  show: (id) => {
    write("openFlow", id);
    set({ open: id });
  },
  chatShown: read<boolean>("flowChatShown", true),
  setChatShown: (shown) => {
    write("flowChatShown", shown);
    set({ chatShown: shown });
  },
}));

// Set before React draws, so a chat leaves the Chat list in the same pass.
useFlows.subscribe((s) => setFlowRooms(s.flows ?? []));

/** A chat pane's room: the last folder of its path. */
export function roomOf(cwd: string): string {
  return cwd.split(/[/\\]/).filter(Boolean).pop() ?? "";
}

/**
 * A flow an agent drew (FLOW-2, `flows:drawn`): the list is read again, and
 * a toast opens it. Called once, from `Watchers`.
 */
export function useFlowsWatch() {
  useEffect(() => {
    // Read at launch: which chats are a flow's decides the Chat list.
    void useFlows
      .getState()
      .refresh()
      .catch(() => {});
    const p = listen<{ id: string; title: string }>("flows:drawn", (e) => {
      void useFlows
        .getState()
        .refresh()
        .catch(() => {});
      useStore.getState().toast("success", `Flow drawn: ${e.payload.title}`, {
        target: `flow:${e.payload.id}`,
        record: "notice",
      });
    });
    return () => {
      void p.then((un) => un());
    };
  }, []);
}

/** Whether a step is on route `r`: one that names none is on every route. */
export function onRoute(step: FlowStep, r: number): boolean {
  return step.routes.length === 0 || step.routes.includes(r);
}

/** The indexes of the steps on route `r`, in order (FLOW-6). */
export function routeSteps(flow: Pick<Flow, "steps">, r: number): number[] {
  return flow.steps.flatMap((s, i) => (onRoute(s, r) ? [i] : []));
}

/** What a step carries on that the one before did not, and what it dropped (FLOW-7). */
export function dataDiff(
  before: FlowStep | undefined,
  step: FlowStep,
): { kept: string[]; added: string[]; dropped: string[] } {
  const was = new Set(before?.data ?? []);
  const now = new Set(step.data);
  return {
    kept: step.data.filter((d) => was.has(d)),
    added: before ? step.data.filter((d) => !was.has(d)) : [...step.data],
    dropped: (before?.data ?? []).filter((d) => !now.has(d)),
  };
}

/** The time so far at position `at` of `order`, counting only steps that say. */
export function msSoFar(flow: Pick<Flow, "steps">, order: number[], at: number): number {
  return order.slice(0, at + 1).reduce((sum, i) => sum + (flow.steps[i]?.ms ?? 0), 0);
}

export function formatMs(ms: number): string {
  return ms >= 1000 ? `${(ms / 1000).toFixed(ms >= 10_000 ? 0 : 1)} s` : `${ms} ms`;
}

/** Mermaid's text is line-based: one line, no characters it reads as syntax. */
function mermaidText(text: string): string {
  return text
    .replace(/[\r\n]+/g, " ")
    .replace(/[;#:<>]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * The flow's route `r` as a Mermaid sequence diagram (FLOW-10): an arrow
 * from the service of the step before to this step's, a note where it ends.
 */
export function toMermaid(flow: Flow, r = 0): string {
  if (flow.map) return mapMermaid(flow);
  const lines = ["sequenceDiagram", `  title ${mermaidText(flow.title)}`];
  flow.services.forEach((s, i) => lines.push(`  participant s${i} as ${mermaidText(s.name)}`));
  let from = -1;
  for (const i of routeSteps(flow, r)) {
    const step = flow.steps[i];
    const to = step.service;
    const data = step.data.length ? ` (${step.data.map(mermaidText).join(", ")})` : "";
    lines.push(`  s${from < 0 ? to : from}->>s${to}: ${mermaidText(step.title)}${data}`);
    if (step.end) {
      lines.push(`  Note over s${to}: ${step.end === "good" ? "ends well" : "ends badly"}`);
    }
    from = to;
  }
  return lines.join("\n") + "\n";
}

/**
 * A map as a Mermaid flowchart (FLOW-14): a box per service, an arrow per
 * call labelled by how; a queue's arrows dashed, as on the map.
 */
export function mapMermaid(flow: Flow): string {
  const lines = ["flowchart TD"];
  flow.services.forEach((s, i) => {
    const name = mermaidText(s.name).replace(/["()[\]{}|]/g, " ");
    lines.push(
      s.kind === "db"
        ? `  s${i}[("${name}")]`
        : s.kind === "queue"
          ? `  s${i}[["${name}"]]`
          : `  s${i}["${name}"]`,
    );
  });
  for (const c of flow.steps) {
    if (c.to == null) continue;
    const via = (c.via ?? "other").replace(/[^a-z]/g, "");
    lines.push(`  s${c.service} ${c.via === "queue" ? "-.->" : "-->"}|${via}| s${c.to}`);
  }
  return lines.join("\n") + "\n";
}

/** What the asking chat is told, after the user's question (FLOW-9). */
export function askPrompt(question: string): string {
  return [
    question.trim(),
    "",
    "Answer this with a drawing. When it is about one request (how signing in works, how a " +
      "booking gets paid), draw a flow with draw_flow, with the file and line of each step. " +
      "When it is about the system as a whole (which service talks to which, what depends on " +
      "what), draw a map with draw_map, with the file and line where each call is set up. " +
      "Read the code of every repository involved first (list_repos). Check flows first; " +
      "draw an existing one again by its id. Then answer in a few lines.",
  ].join("\n");
}

/** Draw a flow again from the code as it is now (FLOW-3). */
export function redrawPrompt(flow: Flow): string {
  const why = flow.stale.length
    ? `${flow.stale.length} of its steps name files that changed since it was drawn. `
    : "";
  if (flow.map) {
    const changed = flow.stale.length
      ? `${flow.stale.length} of its calls name files that changed since it was drawn. `
      : "";
    return (
      `Draw the map "${flow.title}" again (draw_map with id ${flow.id}). ${changed}` +
      "Read it with flow first, then check each call against the code as it is now."
    );
  }
  return (
    `Draw the flow "${flow.title}" again (draw_flow with id ${flow.id}). ${why}` +
    "Read it with flow first, then check each step against the code as it is now."
  );
}

/** Ask about one step, with the flow as context (FLOW-9). */
export function stepPrompt(flow: Flow, i: number): string {
  const step = flow.steps[i];
  const service = flow.services[step.service];
  const where = step.file ? ` (${step.file}${step.line ? `:${step.line}` : ""})` : "";
  if (flow.map) {
    const to = step.to != null ? flow.services[step.to]?.name : undefined;
    return (
      `In the map "${flow.title}" (flow id ${flow.id}), the call from ${service?.name ?? "a service"} ` +
      `to ${to ?? "a service"} by ${step.via ?? "other"}${service?.repo ? `, set up in repository ${service.repo}` : ""}${where}: ` +
      "explain what it is for and how it works, from the code."
    );
  }
  return (
    `In the flow "${flow.title}" (flow id ${flow.id}), step ${i + 1}, "${step.title}" in ` +
    `${service?.name ?? "a service"}${service?.repo ? `, repository ${service.repo}` : ""}${where}: ` +
    "explain what happens there and why, from the code."
  );
}

/** A question of the user's about a flow, with the flow named (FLOW-13). */
export function aboutPrompt(flow: Flow, question: string): string {
  return `About the flow "${flow.title}" (flow id ${flow.id}; read it with flow): ${question.trim()}`;
}

/**
 * Asks in the flow's own chat, or with no flow starts `question` as a new
 * flow, empty until its new chat draws it, with the agent the user would
 * pick first: Claude Code when it is installed, else the first agent that
 * runs in a terminal (FLOW-9, FLOW-13). The flow opens with its chat on
 * the right, so the answer is seen as it comes.
 */
export async function askInFlowChat(
  flow: string | null,
  prompt: string,
  question: string | null = null,
): Promise<void> {
  const s = useStore.getState();
  const usable = s.agents.filter((a) => a.installed && a.terminal);
  const agent = usable.find((a) => a.id === "claude") ?? usable[0];
  if (!agent) throw new Error("No agent is installed. Install one in Settings → Agents.");
  const pane = await api.flowChat(flow, agent.id, prompt, question);
  await s.refreshPanes();
  const flows = useFlows.getState();
  flows.setChatShown(true);
  await flows.refresh();
  const room = roomOf(pane.cwd);
  const opened = useFlows.getState().flows?.find((f) => f.chat === room);
  if (opened) useFlows.getState().show(opened.id);
}
