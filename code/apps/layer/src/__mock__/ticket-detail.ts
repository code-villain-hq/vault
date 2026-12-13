// The task's Ticket tab (TKT-25, TKT-26) against the mock world: a ticket
// read whole, its assignee, and comments posted to it.
import type { JiraPerson, TicketComment, TicketDetail } from "../lib/types-ticket";
import type { World } from "./world";

const ME: JiraPerson = { account_id: "acc-you", name: "You" };
const PEOPLE: JiraPerson[] = [
  ME,
  { account_id: "acc-ada", name: "Ada Moreau" },
  { account_id: "acc-lin", name: "Lin Okafor" },
  { account_id: "acc-sam", name: "Sam Reyes" },
];

const DESCRIPTION = `Two logins from the same browser within a second both pass the limiter, and the second one **overwrites** the first session.

### Steps

1. Open two tabs on \`/login\`.
2. Submit both at once.
   - Same browser, same account.
3. The first tab is signed out.

Expected: one session wins, the other is refused with \`429\`. See [the incident](https://example.com/incident) and @Ada Moreau's notes.

| Where | Seen |
| --- | --- |
| staging | yes |
| production | twice |`;

export function ticketDetailAnswers(world: World) {
  // Nobody has the release checklist yet, so its tab leads with Assign to me.
  const assignees: Record<string, JiraPerson | null> = { "ACME-141": null };
  const comments: Record<string, TicketComment[]> = {
    "ACME-123": [
      {
        id: "c1",
        author: "Ada Moreau",
        created: new Date(Date.now() - 26 * 3600_000).toISOString(),
        body: "Seen on staging too. Probably the Redis `INCR` without `EXPIRE` in one go.",
      },
      {
        id: "c2",
        author: "You",
        created: new Date(Date.now() - 2 * 3600_000).toISOString(),
        body: "Taking it. Fix in `api/src/auth/limit.ts`.",
      },
    ],
  };
  const find = (key: unknown) => {
    const t = [...world.issues, ...world.elsewhere].find((i) => i.key === key);
    if (!t)
      throw new Error(
        `Jira 404: Issue ${String(key)} does not exist or you do not have permission to see it.`,
      );
    return t;
  };
  return {
    jira_ticket: (a: Record<string, unknown>): TicketDetail => {
      const t = find(a.key);
      return {
        key: t.key,
        url: t.url,
        summary: t.summary,
        description: t.key === "ACME-123" ? DESCRIPTION : t.description,
        status: t.status,
        status_category: t.status_category,
        issue_type: t.issue_type,
        priority: t.priority,
        assignee: t.key in assignees ? (assignees[t.key] ?? null) : ME,
        epic_key: t.epic_key,
        comments: comments[t.key] ?? [],
        comments_more: 0,
        me: ME.account_id,
      };
    },
    jira_assignable: (a: Record<string, unknown>): JiraPerson[] => {
      const q = (typeof a.query === "string" ? a.query : "").toLowerCase();
      return PEOPLE.filter((p) => p.name.toLowerCase().includes(q));
    },
    jira_assign: (a: Record<string, unknown>): null => {
      const t = find(a.key);
      const person = PEOPLE.find((p) => p.account_id === a.accountId) ?? null;
      assignees[t.key] = person;
      t.assignee = person?.name ?? null;
      return null;
    },
    jira_comment: (a: Record<string, unknown>): null => {
      const t = find(a.key);
      (comments[t.key] ??= []).push({
        id: `c${Date.now()}`,
        author: "You",
        created: new Date().toISOString(),
        body: typeof a.text === "string" ? a.text : "",
      });
      return null;
    },
  };
}
