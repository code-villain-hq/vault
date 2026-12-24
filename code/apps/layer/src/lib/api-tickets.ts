import { invoke } from "@tauri-apps/api/core";
import type { MergedTask } from "./merged";
import type { AskAll, Task, Ticket } from "./types";
import type { JiraPerson, TicketDetail } from "./types-ticket";

/** A ticket to file (`NewTicket` in `tickets.rs`). */
export interface NewTicketReq {
  summary: string;
  description: string;
  issue_type: string;
  project_key: string | null;
  parent_key: string | null;
  fields: Record<string, unknown> | null;
}

/**
 * Filing tickets and making a task for a pull request of yours (REV-7,
 * REV-20), split from `api.ts` along their own seam and spread into `api`.
 */
export const ticketsApi = {
  /** Tasks whose every pull request merged, not finished yet (TASK-24). */
  mergedTasks: () => invoke<MergedTask[]>("merged_tasks"),
  /** Finish one of them; what comes back is why it was not. */
  finishMergedTask: (taskId: string) => invoke<string | null>("finish_merged_task", { taskId }),
  keepMergedTask: (taskId: string) => invoke<void>("keep_merged_task", { taskId }),
  /** What an agent that stopped last said, and an answer to it (HAND-6). */
  agentSaid: (paneId: string) => invoke<string>("agent_said", { paneId }),
  tellAgent: (paneId: string, words: string) => invoke<void>("tell_agent", { paneId, words }),
  /** Ask every agent that stopped without saying why (HAND-7). */
  askAllStatus: () => invoke<AskAll>("ask_all_status"),
  askAll: () => invoke<AskAll>("ask_all"),
  askAllStop: () => invoke<AskAll>("ask_all_stop"),
  /** Answer an agent's decision (HAND-5); refused when it has moved on. */
  answerDecision: (paneId: string, handId: string, answer: string) =>
    invoke<void>("answer_decision", { paneId, handId, answer }),
  /** The task's Ticket tab (TKT-25, TKT-26). */
  jiraTicket: (key: string) => invoke<TicketDetail>("jira_ticket", { key }),
  jiraAssignable: (key: string, query: string) =>
    invoke<JiraPerson[]>("jira_assignable", { key, query }),
  jiraAssign: (key: string, accountId: string | null) =>
    invoke<void>("jira_assign", { key, accountId }),
  jiraComment: (key: string, text: string) => invoke<void>("jira_comment", { key, text }),
  fileTicket: (req: NewTicketReq) => invoke<Ticket>("file_ticket", { req }),
  /** The task for one of your pull requests, made on its branch if there is none (REV-7). */
  taskForPr: (repo: string, head: string, base: string, title: string, url: string) =>
    invoke<Task>("task_for_pr", { repo, head, base, title, url }),
  /**
   * For one of your pull requests with no ticket (REV-20): files `ticket`, then
   * makes the task on its branch linked to it, and links the PR on the ticket.
   */
  ticketTaskForPr: (
    repo: string,
    head: string,
    base: string,
    title: string,
    url: string,
    ticket: NewTicketReq,
  ) =>
    invoke<Task & { key: string; comment_error: string | null }>("ticket_task_for_pr", {
      repo,
      head,
      base,
      title,
      url,
      ticket,
    }),
};
