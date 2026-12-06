/** An agent waiting for the person's yes to change something outside this Mac (MCP-10). */
export interface AgentAsk {
  id: number;
  /** `pull_requests`, `tickets`, `slack` or `finish`. */
  kind: string;
  /** The agent's name. */
  who: string;
  /** The task, or "a chat", it is in. */
  place: string;
  /** What it wants to do, after "wants to". */
  what: string;
  /** The call itself. */
  detail: string;
  /** Allow covers this one call: nothing says whose task it is. */
  once: boolean;
  at: number;
}
