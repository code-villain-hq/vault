import { useEffect, useMemo, useState } from "react";
import { api } from "../../lib/api";
import { githubPrRepo } from "../../lib/github-source";
import { projectOf } from "../../lib/tracker";
import type { AuthoredPr, Ticket, TicketType } from "../../lib/types";
import { useStore } from "../../store";
import { IssueTypeIcon, type TypeMap } from "../IssueType";
import { creatableTypes, preferredCreatable } from "../task-forms/creatable";
import { ErrorMessage, Field, Modal, useFailure } from "../ui";
import { OptimizeDescription } from "./OptimizeDescription";
import { useProjectChoice } from "./ProjectField";
import { RequiredFieldPickers, useRequiredFields } from "./RequiredFields";

export function FileIssueDialog({
  epic,
  issueTypes,
  types,
  onClose,
  onFiled,
  pr,
  onStarted,
}: {
  /** Set when filing under an epic. Absent means a ticket in a project you pick. */
  epic: { key: string; summary: string } | null;
  issueTypes: TicketType[];
  types: TypeMap;
  onClose: () => void;
  onFiled?: (issue: Ticket) => void;
  /**
   * One of your pull requests with no ticket (REV-7): the ticket is written
   * from it, and filing it also makes the PR's task, linked to it.
   */
  pr?: AuthoredPr;
  onStarted?: (taskId: string, commentError: string | null) => void;
}) {
  const refreshIssues = useStore((s) => s.refreshIssues);
  // Filing fails in the dialog, above its buttons (NOTE-6).
  const failure = useFailure();

  const place = useProjectChoice();
  const [newSummary, setNewSummary] = useState(pr ? summaryOf(pr.title) : "");
  const [newDesc, setNewDesc] = useState(pr ? `Pull request: ${pr.url}` : "");
  const [newType, setNewType] = useState("");
  const [filingBusy, setFilingBusy] = useState(false);

  const creatable = useMemo(() => creatableTypes(issueTypes), [issueTypes]);
  // An epic already says which project. Otherwise the last one filed in, then
  // the board's own key.
  const projectKey = epic ? projectOf(epic.key) : place.project;

  useEffect(() => {
    if (newType && creatable.some((t) => t.name === newType)) return;
    setNewType(preferredCreatable(creatable)?.name ?? "");
  }, [creatable, newType]);

  const typeId = creatable.find((t) => t.name === newType)?.id;
  // Fields the dialog fills itself. Parent is one of them only when an epic
  // was named — a ticket filed on its own does not have one, and a project
  // that insists on a parent should say so.
  const rf = useRequiredFields(projectKey, typeId, [
    "summary",
    "description",
    "issuetype",
    "project",
    "reporter",
    ...(epic ? ["parent"] : []),
  ]);
  const descriptionRequired = rf.descriptionRequired;

  const missing = [
    ...rf.missing,
    ...(descriptionRequired && !newDesc.trim() ? [{ id: "description", name: "Description" }] : []),
  ];

  async function fileIssue() {
    // The same conditions as the button. Enter in the summary called this
    // directly, so a second Enter — or key repeat — filed a second ticket.
    if (filingBusy || !newSummary.trim() || !newType || !projectKey || missing.length > 0) return;
    setFilingBusy(true);
    failure.clear();
    try {
      const req = {
        summary: newSummary.trim(),
        description: newDesc.trim(),
        issue_type: newType,
        project_key: epic ? null : projectKey,
        parent_key: epic?.key ?? null,
        fields: rf.fields(),
      };
      if (pr) {
        const made = await api.ticketTaskForPr(
          githubPrRepo(pr),
          pr.head,
          pr.base,
          pr.title,
          pr.url,
          req,
        );
        onClose();
        await refreshIssues();
        onStarted?.(made.id, made.comment_error);
        return;
      }
      const issue = await api.fileTicket(req);
      onClose();
      await refreshIssues();
      // Straight into the start-work dialog: filing it is usually the first
      // half of picking it up.
      onFiled?.(issue);
    } catch (e) {
      failure.fail(e);
    } finally {
      setFilingBusy(false);
    }
  }

  return (
    <Modal
      title={
        pr
          ? `A ticket for ${pr.repo}#${pr.number}`
          : epic
            ? `New ticket in ${epic.key}`
            : "New ticket"
      }
      onClose={onClose}
      footer={
        <>
          <button className="ui-button" onClick={onClose}>
            Cancel
          </button>
          <button
            className="ui-button ui-button-primary"
            disabled={
              filingBusy || !newSummary.trim() || !newType || !projectKey || missing.length > 0
            }
            title={
              missing.length > 0
                ? `${missing.map((f) => f.name).join(", ")} required by this project`
                : undefined
            }
            onClick={() => void fileIssue()}
          >
            {filingBusy ? "Filing…" : pr ? "File and start task" : "File ticket"}
          </button>
        </>
      }
    >
      <div className="muted" style={{ marginBottom: 12, lineHeight: 1.6 }}>
        {pr ? (
          <>
            Written from the pull request. Once it is filed, a task opens on <b>{pr.head}</b>,
            linked to it, and the ticket gets the pull request's link.
          </>
        ) : epic ? (
          <>
            Filed under <b>{epic.key}</b>
            {epic.summary ? ` — ${epic.summary}` : ""}, in that epic's own{" "}
            {place.github ? "repository" : "project"}.
          </>
        ) : (
          <>Filed in the {place.github ? "repository" : "project"} you pick, with no parent epic.</>
        )}{" "}
        {!pr && "Nothing is checked out; the start-work dialog opens once it exists."}
      </div>

      {!epic && place.field("ticket")}

      <Field label="Summary">
        <input
          className="ui-field"
          autoFocus
          value={newSummary}
          onChange={(e) => setNewSummary(e.target.value)}
          placeholder="What needs doing"
          onKeyDown={(e) => {
            if (e.key === "Enter") void fileIssue();
          }}
        />
      </Field>

      <Field label="Type">
        <div className="type-row">
          {creatable.map((t) => (
            <button
              key={t.id}
              className={`ui-chip type-pick${newType === t.name ? " active" : ""}`}
              onClick={() => setNewType(t.name)}
            >
              <IssueTypeIcon types={types} name={t.name} size={15} />
              {t.name}
            </button>
          ))}
        </div>
      </Field>

      <RequiredFieldPickers rf={rf} refused="the ticket — file it" />

      <Field
        label="Description"
        hint={
          descriptionRequired
            ? "Required by this project. Becomes the ticket body and an agent's briefing."
            : "Optional. Becomes the ticket body and an agent's briefing."
        }
      >
        <textarea
          className="ui-field"
          rows={5}
          value={newDesc}
          onChange={(e) => setNewDesc(e.target.value)}
          placeholder="What needs doing, and how you would know it is done."
        />
        <OptimizeDescription
          summary={newSummary}
          description={newDesc}
          kind="ticket"
          onChange={setNewDesc}
          disabled={filingBusy}
        />
      </Field>
      <ErrorMessage>{failure.error}</ErrorMessage>
    </Modal>
  );
}

/** A PR's title as a ticket's: without a conventional-commit prefix. */
function summaryOf(title: string): string {
  return title.replace(/^[a-z]+(\([^)]*\))?!?:\s*/i, "").trim();
}
