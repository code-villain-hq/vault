/**
 * Each repository's lessons (§32), for the mock harness: the first
 * repository has seven open lessons and a review history, so Work on
 * lessons leads; the rest have none. From reviews takes a moment and adds one.
 */
import { emit } from "@tauri-apps/api/event";
import type { Project, Task } from "../lib/types";
import type { Lesson, RepoLessons } from "../lib/types-review";

type Args = Record<string, unknown>;

const HOUR = 3_600_000;

function lesson(id: string, text: string, source: string, evidence: string, hours: number): Lesson {
  return {
    id,
    repo: "github.com/acme/api",
    text,
    evidence,
    source,
    written_at: Date.now() - hours * HOUR,
    taken_by: null,
    taken_name: null,
  };
}

const empty = (): RepoLessons => ({
  enough: 5,
  task: null,
  proposing: false,
  reviews: { findings: 0, tasks: 0, unread: 0 },
  lessons: [],
});

export function lessonsAnswers(projects: Project[], tasks: () => Task[]) {
  const by: Record<string, RepoLessons> = {};
  const first = projects[0]?.id;
  if (first) {
    by[first] = {
      ...empty(),
      reviews: { findings: 48, tasks: 9, unread: 4 },
      lessons: [
        lesson(
          "l1",
          "Ran only the unit tests before pushing; CI failed on the migration test. Run `make test-db` when a migration changes.",
          "Claude Code in DT-21532 Hotel search filters",
          "PR #93, CI failed twice",
          2,
        ),
        lesson(
          "l2",
          "A token refresh that runs without the session lock in src/session.rs signs one tab out. Take the lock around every refresh.",
          "reviews",
          "4 findings, fixed each time",
          20,
        ),
        lesson(
          "l3",
          "Reviews should not flag unwrap() in tests under tests/: the team wants a test to stop at the first surprise.",
          "reviews",
          "Dismissed 6 times",
          30,
        ),
        lesson(
          "l4",
          "The PR description left out how to try the change, and reviewers asked each time. The template should ask for it.",
          "you",
          "",
          50,
        ),
        lesson(
          "l5",
          "New endpoints came without an OpenAPI entry, and the client generator broke. Add it in the same commit.",
          "Codex in DT-21610 Booking export",
          "PR #101, 3 review comments",
          80,
        ),
        lesson(
          "l6",
          "Read src/db/migrations/ before changing a query: two findings turned on a column a migration renamed.",
          "reviews",
          "Missed before twice",
          120,
        ),
        lesson(
          "l7",
          "Fixtures were edited by hand and went out of step with the schema. Regenerate them with `make fixtures`.",
          "you",
          "",
          200,
        ),
      ],
    };
  }
  const of = (a: Args): RepoLessons => (by[a.projectId as string] ??= empty());
  let next = 100;
  const tidy = (text: unknown) => {
    const t = typeof text === "string" ? text.trim() : "";
    if (!t) throw new Error("a lesson needs some text");
    return t;
  };
  return {
    lessons_all: () => {
      for (const p of projects) by[p.id] ??= empty();
      return structuredClone(by);
    },
    lesson_add: (a: Args) => {
      const r = of(a);
      r.lessons.unshift(lesson(`l${next++}`, tidy(a.text), "you", "", 0));
      return structuredClone(r);
    },
    lesson_edit: (a: Args) => {
      const r = of(a);
      const at = r.lessons.find((l) => l.id === a.id);
      if (at) at.text = tidy(a.text);
      return structuredClone(r);
    },
    lesson_delete: (a: Args) => {
      const r = of(a);
      r.lessons = r.lessons.filter((l) => l.id !== a.id);
      return structuredClone(r);
    },
    lessons_from_reviews: async (a: Args) => {
      const r = of(a);
      if (!r.reviews.findings) {
        throw new Error("no review of this repository has found anything yet");
      }
      await new Promise((done) => setTimeout(done, 1200));
      r.lessons.unshift(
        lesson(
          `l${next++}`,
          "An API handler read the workspace id from the request body instead of the session, and three requests reached another workspace. Take it from the session.",
          "reviews",
          "3 findings, missed before once",
          0,
        ),
      );
      r.reviews.unread = 0;
      void emit("lessons:changed", "");
      return 1;
    },
    // Stands in with the first task: the mock makes no new one.
    lessons_work: (a: Args) => {
      const r = of(a);
      const task = tasks()[0];
      if (!task) throw new Error("the mock has no task to stand in");
      const repo = projects.find((p) => p.id === a.projectId)?.name ?? "";
      r.task = { id: task.id, name: `Lessons for ${repo}`, here: true, lessons: r.lessons.length };
      r.lessons = [];
      void emit("lessons:changed", "");
      return structuredClone(task);
    },
  };
}
