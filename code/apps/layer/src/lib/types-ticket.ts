// One Jira ticket as the task's Ticket tab shows it (TKT-25), mirroring
// `integrations/jira/detail.rs`.

export interface JiraPerson {
  account_id: string;
  name: string;
}

export interface TicketComment {
  id: string;
  author: string;
  created: string | null;
  /** Markdown, from Jira's rich text. */
  body: string;
}

export interface TicketDetail {
  key: string;
  url: string;
  summary: string;
  /** Markdown, from Jira's rich text. */
  description: string;
  status: string;
  status_category: string;
  issue_type: string;
  priority: string | null;
  assignee: JiraPerson | null;
  epic_key: string | null;
  comments: TicketComment[];
  /** Comments Jira has beyond the 200 read. */
  comments_more: number;
  /** The token's own account. */
  me: string;
}
