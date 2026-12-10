import { openUrl } from "@tauri-apps/plugin-opener";
import { useMemo, useState } from "react";
import { api } from "../../lib/api";
import { taskOfPr } from "../../lib/derive";
import { githubPrRepo } from "../../lib/github-source";
import { goTo } from "../../lib/goto";
import { ticketKeyIn } from "../../lib/grouping";
import type { AuthoredPr } from "../../lib/types";
import { useStore } from "../../store";
import { typeMap } from "../IssueType";
import { FileIssueDialog } from "../tickets/FileIssueDialog";
import { BusyLabel, ErrorMessage, useFailure } from "../ui";

/**
 * Your open pull requests that no task holds (REV-20), so every one of them
 * is in Work. One whose branch or title names a ticket gets Start task; one
 * with none gets a ticket written from it, filed, and its task.
 */
export function PrsWithNoTask() {
  const queue = useStore((s) => s.reviewQueue);
  const taskPrs = useStore((s) => s.prs);
  const tasks = useStore((s) => s.tasks);
  const projects = useStore((s) => s.projects);
  const loose = useMemo(
    () =>
      (queue?.sources ?? [])
        .flatMap((s) => (s.authored && !s.authored.error ? s.authored.prs : []))
        .filter((pr) => !taskOfPr(pr, taskPrs, tasks, projects)),
    [queue, taskPrs, tasks, projects],
  );
  const [ticketing, setTicketing] = useState<AuthoredPr | null>(null);
  if (loose.length === 0) return null;
  return (
    <>
      <div className="section-head" title="Your open pull requests that no task holds">
        Pull requests with no task
        <span className="count">{loose.length}</span>
      </div>
      {loose.map((pr) => (
        <LoosePr key={pr.url} pr={pr} onTicket={() => setTicketing(pr)} />
      ))}
      {ticketing && <TicketFor pr={ticketing} onClose={() => setTicketing(null)} />}
    </>
  );
}

function LoosePr({ pr, onTicket }: { pr: AuthoredPr; onTicket: () => void }) {
  const fail = useStore((s) => s.fail);
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPrs = useStore((s) => s.refreshPrs);
  const failure = useFailure();
  const [starting, setStarting] = useState(false);
  const key = ticketKeyIn(pr.head) ?? ticketKeyIn(pr.title);

  async function start() {
    setStarting(true);
    failure.clear();
    try {
      const made = await api.taskForPr(githubPrRepo(pr), pr.head, pr.base, pr.title, pr.url);
      await refreshTasks();
      goTo(`pr:${made.id}`);
      void refreshPrs();
    } catch (e) {
      failure.fail(e);
    } finally {
      setStarting(false);
    }
  }

  return (
    <div className="ws" title={pr.url}>
      <div className="ws-title">
        <span className="dot" />
        <span className="label">{pr.title}</span>
      </div>
      <div className="ws-meta">
        <button
          type="button"
          className="ui-link branch"
          title="Open it on GitHub"
          onClick={() => void openUrl(pr.url).catch((e) => fail(e))}
        >
          {pr.repo}#{pr.number}
        </button>
        <div className="spacer" />
        {key ? (
          <button
            type="button"
            className="ui-link"
            disabled={starting}
            title={`A task on ${pr.head}, linked to ${key}`}
            onClick={() => void start()}
          >
            <BusyLabel busy={starting} idle="Start task" working="Starting…" />
          </button>
        ) : (
          <button
            type="button"
            className="ui-link"
            title="Write and file a ticket for it, then start its task"
            onClick={onTicket}
          >
            File a ticket…
          </button>
        )}
      </div>
      <ErrorMessage>{failure.error}</ErrorMessage>
    </div>
  );
}

function TicketFor({ pr, onClose }: { pr: AuthoredPr; onClose: () => void }) {
  const issueTypes = useStore((s) => s.issueTypes);
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPrs = useStore((s) => s.refreshPrs);
  const toast = useStore((s) => s.toast);
  const types = useMemo(() => typeMap(issueTypes), [issueTypes]);
  return (
    <FileIssueDialog
      epic={null}
      issueTypes={issueTypes}
      types={types}
      pr={pr}
      onClose={onClose}
      onStarted={(id, commentError) => {
        void refreshTasks().then(() => goTo(`pr:${id}`));
        void refreshPrs();
        if (commentError)
          toast(
            "info",
            `The ticket was filed, but the pull request's link is not on it: ${commentError}`,
          );
      }}
    />
  );
}
