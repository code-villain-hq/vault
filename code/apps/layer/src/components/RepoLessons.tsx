import { useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import type { Project } from "../lib/types";
import type { Lesson, LessonKind, RepoLessons as Lessons } from "../lib/types-review";
import { useStore } from "../store";
import { ContextMenu } from "./menu";
import { Confirm, ErrorMessage, useFailure } from "./ui";
import "./lessons.css";

/** The most a lesson may say, as `review_lessons::LESSON_MAX` has it. */
const LESSON_MAX = 400;

const KIND: Record<LessonKind, string> = {
  look_for: "Look for",
  dont_flag: "Don't flag",
  always_read: "Always read",
};

/** Every repository's lessons, read when the Repos view opens (REVW-29). */
export function useRepoLessons(projects: Project[]) {
  const [lessons, setLessons] = useState<Record<string, Lessons>>({});
  const fail = useStore((s) => s.fail);
  const ids = projects.map((p) => p.id).join(",");
  useEffect(() => {
    let gone = false;
    void Promise.all(
      ids
        .split(",")
        .filter(Boolean)
        .map((id) => api.reviewLessons(id).then((l) => [id, l] as const)),
    )
      .then((rows) => {
        if (!gone) setLessons(Object.fromEntries(rows));
      })
      .catch(fail);
    return () => {
      gone = true;
    };
  }, [ids, fail]);
  const put = (id: string, l: Lessons) => setLessons((all) => ({ ...all, [id]: l }));
  return [lessons, put] as const;
}

/** The repo row's button: how many lessons, and whether one waits on you. */
export function LessonsButton({
  lessons,
  open,
  onToggle,
}: {
  lessons: Lessons | undefined;
  open: boolean;
  onToggle: () => void;
}) {
  const kept = lessons?.lessons.filter((l) => !l.proposed).length ?? 0;
  const proposed = lessons?.lessons.filter((l) => l.proposed).length ?? 0;
  return (
    <button
      className={`ui-button${open ? " active" : ""}${proposed ? " lessons-waiting" : ""}`}
      title={
        proposed
          ? `${proposed} proposed lesson${proposed === 1 ? "" : "s"} to keep or drop`
          : "What Layer's reviews of this repository taught"
      }
      onClick={onToggle}
    >
      {kept ? `${kept} lesson${kept === 1 ? "" : "s"}` : "Lessons"}
    </button>
  );
}

/**
 * What Layer's reviews of one repository taught (REVW-29, REVW-30): lessons
 * proposed from its review history, which you keep, edit or drop. Only the
 * kept ones reach a review.
 */
export function RepoLessons({
  project,
  lessons,
  onChanged,
}: {
  project: Project;
  lessons: Lessons | undefined;
  onChanged: (l: Lessons) => void;
}) {
  const failure = useFailure();
  const tasks = useStore((s) => s.tasks);
  const [proposing, setProposing] = useState(false);
  const [busy, setBusy] = useState(false);
  // A lesson's id while it is edited.
  const [editing, setEditing] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [kind, setKind] = useState<LessonKind>("look_for");
  const [deleting, setDeleting] = useState<Lesson | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [written, setWritten] = useState<string | null>(null);
  const putButton = useRef<HTMLButtonElement>(null);

  const list = lessons?.lessons ?? [];
  const kept = list.filter((l) => !l.proposed);
  const findings = lessons?.findings ?? 0;
  const on = tasks.filter((t) => t.checkouts.some((c) => c.project_id === project.id));

  async function run(work: Promise<Lessons>) {
    setBusy(true);
    failure.clear();
    try {
      onChanged(await work);
      return true;
    } catch (e) {
      failure.fail(e);
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function propose() {
    setProposing(true);
    await run(api.reviewLessonsPropose(project.id));
    setProposing(false);
  }

  function start(l: Lesson) {
    failure.clear();
    setEditing(l.id);
    setText(l.text);
    setKind(l.kind);
  }

  async function save(l: Lesson) {
    if (busy) return;
    if (!text.trim()) return;
    if (text === l.text && kind === l.kind) {
      setEditing(null);
      return;
    }
    if (await run(api.reviewLessonKeep(project.id, { ...l, text, kind }))) setEditing(null);
  }

  async function putIn(taskId: string, name: string) {
    failure.clear();
    setWritten(null);
    try {
      const path = await api.reviewLessonsToRepo(project.id, taskId);
      setWritten(
        `Written to ${path} in ${name}. It goes into ${project.name} with that task's commits.`,
      );
    } catch (e) {
      failure.fail(e);
    }
  }

  function onPut() {
    if (on.length === 1) {
      void putIn(on[0].id, on[0].name);
      return;
    }
    const r = putButton.current?.getBoundingClientRect();
    if (r) setMenu({ x: r.left, y: r.bottom + 4 });
  }

  const subline =
    findings === 0
      ? `No review of ${project.name} has found anything yet. Lessons come from what its reviews find and how each finding ends.`
      : `From ${findings} finding${findings === 1 ? "" : "s"} in ${lessons?.tasks ?? 0} task${lessons?.tasks === 1 ? "" : "s"}${
          lessons?.unread ? ` · ${lessons.unread} new since the last proposal` : ""
        }. The reviewer and its verifiers read the kept ones on every review of ${project.name}.`;

  return (
    <div className="repo-notes repo-lessons">
      <div className="lessons-head">
        <span className="lessons-title">What reviews of {project.name} taught</span>
        <div className="spacer" />
        <button
          ref={putButton}
          className="ui-button"
          disabled={kept.length === 0 || on.length === 0}
          title={
            kept.length === 0
              ? "Keep a lesson first"
              : on.length === 0
                ? `Open a task on ${project.name} first: the lessons go in with its commits`
                : "Write the kept lessons into a task's working copy, as review instructions Copilot reads too"
          }
          onClick={onPut}
        >
          Put in the repo
        </button>
        <button
          className="ui-button ui-button-primary"
          disabled={findings === 0 || proposing}
          title="Claude Code reads the review history and proposes lessons for you to keep or drop"
          onClick={() => void propose()}
        >
          {proposing ? "Proposing…" : "Propose lessons"}
        </button>
      </div>
      <div className="lessons-sub">{subline}</div>
      {findings > 0 && list.length === 0 && !proposing && (
        <div className="muted lessons-empty">
          Nothing learned yet. Propose lessons reads its {findings} finding
          {findings === 1 ? "" : "s"}.
        </div>
      )}
      {list.map((l) =>
        editing === l.id ? (
          // oxlint-disable-next-line jsx-a11y/no-static-element-interactions -- not a control: it hears its fields' Esc, and focus leaving them
          <div
            key={l.id}
            className="repo-note-edit"
            onBlur={(e) => {
              if (e.currentTarget.dataset.cancelled) return;
              if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
              void save(l);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.stopPropagation();
                e.currentTarget.dataset.cancelled = "1";
                failure.clear();
                setEditing(null);
              }
            }}
          >
            <select
              className="ui-field lesson-kind-pick"
              value={kind}
              onChange={(e) => setKind(e.target.value as LessonKind)}
            >
              {(Object.keys(KIND) as LessonKind[]).map((k) => (
                <option key={k} value={k}>
                  {KIND[k]}
                </option>
              ))}
            </select>
            <textarea
              className="ui-field"
              autoFocus
              value={text}
              maxLength={LESSON_MAX}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && e.metaKey) {
                  e.preventDefault();
                  void save(l);
                }
              }}
            />
            <div className="note-actions">
              <span className="muted">
                {text.length}/{LESSON_MAX} · saves when you leave it or press ⌘Enter · Esc puts it
                back
              </span>
            </div>
          </div>
        ) : (
          <div key={l.id} className={`repo-lesson${l.proposed ? " proposed" : ""}`}>
            <span className={`lesson-kind lesson-${l.kind}`}>{KIND[l.kind]}</span>
            <div className="lesson-body">
              <div className="note-text">{l.text}</div>
              <div className="note-meta">
                {l.proposed && <span>Proposed</span>}
                {l.evidence && <span>{l.evidence}</span>}
              </div>
            </div>
            <div className="lesson-actions">
              {l.proposed ? (
                <>
                  <button
                    className="ui-button"
                    disabled={busy}
                    onClick={() => void run(api.reviewLessonDelete(project.id, l.id))}
                  >
                    Drop
                  </button>
                  <button
                    className="ui-button ui-button-primary"
                    disabled={busy}
                    onClick={() => void run(api.reviewLessonKeep(project.id, l))}
                  >
                    Keep
                  </button>
                </>
              ) : (
                <>
                  <button className="ui-link" disabled={busy} onClick={() => start(l)}>
                    Edit
                  </button>
                  <button
                    className="ui-link lesson-delete"
                    disabled={busy}
                    onClick={() => setDeleting(l)}
                  >
                    Delete
                  </button>
                </>
              )}
            </div>
          </div>
        ),
      )}
      {written && <div className="lessons-written">{written}</div>}
      <ErrorMessage>{failure.error}</ErrorMessage>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={on.map((t) => ({ label: t.name, onSelect: () => void putIn(t.id, t.name) }))}
          onClose={() => setMenu(null)}
          ignore={putButton}
        />
      )}
      {deleting && (
        <Confirm
          title="Delete lesson"
          confirmLabel="Delete lesson"
          body={
            <>
              No later review of <b>{project.name}</b> will be told this:
              <div className="confirm-detail">{deleting.text}</div>
              This can't be undone.
            </>
          }
          busyLabel="Deleting…"
          onConfirm={() => run(api.reviewLessonDelete(project.id, deleting.id))}
          onCancel={() => setDeleting(null)}
        />
      )}
    </div>
  );
}
