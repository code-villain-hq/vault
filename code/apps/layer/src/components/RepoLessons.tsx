import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { goTo } from "../lib/goto";
import { ago } from "../lib/time";
import type { Project } from "../lib/types";
import type { Lesson, RepoLessons as Lessons } from "../lib/types-review";
import { useStore } from "../store";
import { Confirm, ErrorMessage, useFailure } from "./ui";
import "./lessons.css";

/** The most a lesson may say, as `lessons::LESSON_MAX` has it (LESN-1). */
const LESSON_MAX = 500;
/** Lessons shown before "N more". */
const SHOWN = 6;

/**
 * Every repository's lessons, read when the Repos view opens and whenever
 * an agent, a review or another Mac changes them (`lessons:changed`).
 */
export function useRepoLessons(projects: Project[]) {
  const [lessons, setLessons] = useState<Record<string, Lessons>>({});
  const fail = useStore((s) => s.fail);
  const ids = projects.map((p) => p.id).join(",");
  const load = useCallback(() => {
    void api.lessonsAll().then(setLessons).catch(fail);
  }, [fail]);
  useEffect(() => {
    load();
    const p = listen("lessons:changed", load);
    return () => {
      void p.then((un) => un());
    };
  }, [ids, load]);
  const put = (id: string, l: Lessons) => setLessons((all) => ({ ...all, [id]: l }));
  return [lessons, put] as const;
}

/** The repo row's button: how many lessons are open (LESN-4, LESN-5). */
export function LessonsButton({
  lessons,
  open,
  onToggle,
}: {
  lessons: Lessons | undefined;
  open: boolean;
  onToggle: () => void;
}) {
  const n = lessons?.lessons.length ?? 0;
  const enough = !!lessons && !lessons.task && n >= lessons.enough;
  return (
    <button
      className={`ui-button${open ? " active" : ""}${enough ? " lessons-waiting" : ""}`}
      title={
        enough ? "Enough lessons to work on: open them" : "What working on this repository taught"
      }
      onClick={onToggle}
    >
      {n ? `${n} lesson${n === 1 ? "" : "s"}` : "Lessons"}
    </button>
  );
}

function from(l: Lesson): string {
  return l.source === "you" ? "You" : l.source === "reviews" ? "Reviews" : l.source;
}

/**
 * What working on one repository taught (§32), waiting to be made into
 * changes to it: Work on lessons starts the task that does (LESN-6).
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
  const agents = useStore((s) => s.agents);
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPanes = useStore((s) => s.refreshPanes);
  const [busy, setBusy] = useState(false);
  const [starting, setStarting] = useState(false);
  const [adding, setAdding] = useState(false);
  // A lesson's id while it is edited.
  const [editing, setEditing] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [deleting, setDeleting] = useState<Lesson | null>(null);
  const [all, setAll] = useState(false);
  const [added, setAdded] = useState<string | null>(null);

  const list = lessons?.lessons ?? [];
  const enough = lessons?.enough ?? 5;
  const reviews = lessons?.reviews ?? { findings: 0, tasks: 0, unread: 0 };
  const task = lessons?.task ?? null;
  const [reading, setReading] = useState(false);
  const proposing = !!lessons?.proposing || reading;
  const agent = agents.find((a) => a.installed && a.terminal);
  const shown = all ? list : list.slice(0, SHOWN);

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

  async function fromReviews() {
    failure.clear();
    setAdded(null);
    setReading(true);
    try {
      const n = await api.lessonsFromReviews(project.id);
      setAdded(
        n ? `Reviews added ${n} lesson${n === 1 ? "" : "s"}.` : "The reviews held no new lesson.",
      );
    } catch (e) {
      failure.fail(e);
    } finally {
      setReading(false);
    }
  }

  async function work() {
    if (!agent) return;
    setStarting(true);
    failure.clear();
    try {
      const t = await api.lessonsWork(project.id, agent.id);
      await Promise.all([refreshTasks(), refreshPanes()]);
      goTo(`task:${t.id}`);
    } catch (e) {
      failure.fail(e);
    } finally {
      setStarting(false);
    }
  }

  function startEdit(l: Lesson) {
    failure.clear();
    setAdding(false);
    setEditing(l.id);
    setText(l.text);
  }

  function startAdd() {
    failure.clear();
    setEditing(null);
    setAdding(true);
    setText("");
  }

  async function save(l: Lesson | null) {
    if (busy || !text.trim()) return;
    if (l && text === l.text) {
      setEditing(null);
      return;
    }
    const done = l
      ? await run(api.lessonEdit(project.id, l.id, text))
      : await run(api.lessonAdd(project.id, text));
    if (!done) return;
    setEditing(null);
    setAdding(false);
  }

  function editor(l: Lesson | null) {
    return (
      // oxlint-disable-next-line jsx-a11y/no-static-element-interactions -- not a control: it hears its field's Esc
      <div
        key={l?.id ?? "new"}
        className="repo-note-edit"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            failure.clear();
            setEditing(null);
            setAdding(false);
          }
        }}
      >
        <textarea
          className="ui-field"
          autoFocus
          value={text}
          maxLength={LESSON_MAX}
          placeholder="What went wrong, and what would prevent it"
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
            {text.length}/{LESSON_MAX} · ⌘Enter saves · Esc cancels
          </span>
          <div className="spacer" />
          <button
            className="ui-button"
            onClick={() => {
              setEditing(null);
              setAdding(false);
            }}
          >
            Cancel
          </button>
          <button
            className="ui-button ui-button-primary"
            disabled={busy || !text.trim()}
            onClick={() => void save(l)}
          >
            {l ? "Save" : "Add lesson"}
          </button>
        </div>
      </div>
    );
  }

  const leads = !task && list.length >= enough;
  const counts =
    reviews.findings === 0
      ? "Agents add lessons when you ask them, and reviews add them as findings pile up."
      : `Reviews add lessons from their ${reviews.findings} finding${reviews.findings === 1 ? "" : "s"} by themselves${
          reviews.unread ? `; ${reviews.unread} not read yet` : ""
        }.`;

  return (
    <div className="repo-notes repo-lessons">
      <div className="lessons-head">
        <span className="lessons-title">Lessons from work on {project.name}</span>
        <div className="spacer" />
        <button className="ui-button" disabled={adding} onClick={startAdd}>
          Add
        </button>
        <button
          className="ui-button"
          disabled={reviews.findings === 0 || proposing}
          title={
            reviews.findings === 0
              ? `No review of ${project.name} has found anything yet`
              : "Claude Code reads the review history and adds what keeps coming back"
          }
          onClick={() => void fromReviews()}
        >
          {proposing ? "Reading reviews…" : "From reviews"}
        </button>
        {!task && (
          <button
            className={`ui-button${leads ? " ui-button-primary" : ""}`}
            disabled={list.length === 0 || !agent || starting}
            title={
              !agent
                ? "Install an agent first"
                : list.length === 0
                  ? "No open lessons yet"
                  : `Start a task that turns these lessons into a pull request to ${project.name}`
            }
            onClick={() => void work()}
          >
            {starting ? "Starting…" : "Work on lessons"}
          </button>
        )}
      </div>
      <div className="lessons-sub">
        {list.length >= enough && !task
          ? `${list.length} lessons are enough to change ${project.name}: Work on lessons starts a task that puts them in its instructions, pull request template or lint rules, and opens a pull request.`
          : counts}
      </div>
      {task && (
        <div className="lessons-task">
          <div className="lesson-body">
            <div className="note-text">
              <b>{task.name}</b> is working on {task.lessons} lesson{task.lessons === 1 ? "" : "s"}.
            </div>
            <div className="note-meta">
              <span>
                {task.here
                  ? "They are done when its pull request merges and you finish the task."
                  : "It runs on another Mac in the workspace."}
              </span>
              {list.length > 0 && <span>New lessons wait for the next one.</span>}
            </div>
          </div>
          {task.here && (
            <button className="ui-button" onClick={() => goTo(`task:${task.id}`)}>
              Open task
            </button>
          )}
        </div>
      )}
      {adding && editor(null)}
      {list.length === 0 && !adding && !task && (
        <div className="muted lessons-empty">
          No lessons yet. Ask an agent to add one ("add this as a lesson"), or add one yourself.
        </div>
      )}
      {shown.map((l) =>
        editing === l.id ? (
          editor(l)
        ) : (
          <div key={l.id} className="repo-lesson">
            <div className="lesson-body">
              <div className="note-text">{l.text}</div>
              <div className="note-meta">
                <span>{from(l)}</span>
                {l.evidence && <span>{l.evidence}</span>}
                <span>{ago(l.written_at)}</span>
              </div>
            </div>
            <div className="lesson-actions">
              <button className="ui-link" disabled={busy} onClick={() => startEdit(l)}>
                Edit
              </button>
              <button
                className="ui-link lesson-delete"
                disabled={busy}
                onClick={() => setDeleting(l)}
              >
                Delete
              </button>
            </div>
          </div>
        ),
      )}
      {!all && list.length > SHOWN && (
        <button className="ui-link lessons-more" onClick={() => setAll(true)}>
          {list.length - SHOWN} more
        </button>
      )}
      {added && <div className="lessons-written">{added}</div>}
      <ErrorMessage>{failure.error}</ErrorMessage>
      {deleting && (
        <Confirm
          title="Delete lesson"
          confirmLabel="Delete lesson"
          body={
            <>
              Delete this lesson from <b>{project.name}</b>:
              <div className="confirm-detail">{deleting.text}</div>
              This can't be undone.
            </>
          }
          busyLabel="Deleting…"
          onConfirm={() => run(api.lessonDelete(project.id, deleting.id))}
          onCancel={() => setDeleting(null)}
        />
      )}
    </div>
  );
}
