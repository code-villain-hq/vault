import { CHAT_TASK_ID } from "./derive";
import { decides, settled } from "./hand-back";
import type { PaneInfo } from "./types";

/** What an agent needs, most pressing first: the order a task picks one in. */
const KINDS = ["decide", "allow", "stopped", "working", "waiting", "done"] as const;
export type ModeKind = (typeof KINDS)[number];

/** How it reads (HAND-3): the word, then the agent's own reason. */
export interface Mode {
  kind: ModeKind;
  word: string;
  text: string;
}

/** The modes that wait for the user: drawn in the colour of what needs you. */
export function modeNeedsYou(kind: ModeKind): boolean {
  return kind === "decide" || kind === "allow" || kind === "stopped";
}

/**
 * What one agent in a task needs, in words. Null for a shell, a chat, one
 * that exited, and one sitting at its prompt with nothing said: nobody asked
 * it anything, or the user has read its answer.
 */
export function paneMode(p: PaneInfo): Mode | null {
  if (p.kind !== "agent" || p.task_id === CHAT_TASK_ID) return null;
  const said = p.hand_back?.text ?? "";
  if (p.running && p.notice) return noticeMode(p);
  if (decides(p)) return { kind: "decide", word: "Decide:", text: said };
  if (!p.running) return null;
  if (p.activity === "asking")
    return { kind: "allow", word: "Allow:", text: "it asks to run something" };
  if (p.activity === "working") return { kind: "working", word: "Working", text: "" };
  if (settled(p))
    return p.hand_back?.state === "done"
      ? { kind: "done", word: "Done:", text: said }
      : { kind: "waiting", word: "Waiting:", text: waitsFor(p.hand_back) };
  if (p.activity === "done" && p.held)
    return { kind: "waiting", word: "Waiting:", text: "Layer is asking it why it stopped" };
  if (p.activity === "done")
    return { kind: "stopped", word: "Stopped:", text: "it hasn't said why" };
  return null;
}

/** Whom it waits for and, for an answer in Slack, why none can reach it (SLK-6). */
function waitsFor(back: PaneInfo["hand_back"]): string {
  const problem = back?.slack?.problem;
  return problem ? `${back.text} (${problem})` : (back?.text ?? "");
}

function noticeMode(p: PaneInfo): Mode {
  if (p.notice === "trust_prompt")
    return { kind: "allow", word: "Allow:", text: "it asks to trust its folder" };
  if (p.notice === "resume_prompt")
    return { kind: "allow", word: "Allow:", text: "it asks how to resume its conversation" };
  const text = p.notice === "usage_limit" ? "out of budget" : (p.stuck ?? "going in circles");
  return { kind: "stopped", word: "Stopped:", text };
}

/** The one of a task's agents that needs you most. */
export function taskMode(panes: readonly PaneInfo[]): Mode | null {
  let first: Mode | null = null;
  for (const p of panes) {
    const mode = paneMode(p);
    if (mode && (!first || KINDS.indexOf(mode.kind) < KINDS.indexOf(first.kind))) first = mode;
  }
  return first;
}
