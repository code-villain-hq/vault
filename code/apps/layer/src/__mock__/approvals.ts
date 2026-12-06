/**
 * Agents asking the person before they change Jira, GitHub or Slack (MCP-10),
 * for the mock harness. `__mock.ask({ what: "…" })` raises one the way the
 * backend does; answering one removes it and tells the window.
 */
import { emit } from "@tauri-apps/api/event";
import type { AgentAsk } from "../lib/types";

export function approvalAnswers() {
  let asks: AgentAsk[] = [];
  let next = 0;
  const changed = () => void emit("approvals:changed", structuredClone(asks));
  return {
    answers: {
      approvals_list: () => structuredClone(asks),
      approvals_answer: (a: { id?: number; allow?: boolean }) => {
        asks = asks.filter((k) => k.id !== a.id);
        changed();
        return null;
      },
    },
    /** What the backend does when a gated tool is called for the first time in a task. */
    ask: (over: Partial<AgentAsk> = {}) => {
      next += 1;
      asks.push({
        id: next,
        kind: "pull_requests",
        who: "Claude Code",
        place: "ACME-12",
        what: "push and open pull requests",
        detail: "open_prs: Fix the login redirect",
        once: false,
        at: Date.now(),
        ...over,
      });
      changed();
    },
  };
}
