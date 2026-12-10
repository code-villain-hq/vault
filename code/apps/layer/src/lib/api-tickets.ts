import { invoke } from "@tauri-apps/api/core";
import type { Task, Ticket } from "./types";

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
