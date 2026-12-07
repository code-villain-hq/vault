/**
 * What each repository's reviews taught (REVW-28 to REVW-30), for the mock
 * harness: the first repository has kept lessons and a history, the rest
 * have none. Propose takes a moment and brings one lesson.
 */
import type { Project } from "../lib/types";
import type { Lesson, RepoLessons } from "../lib/types-review";

type Args = Record<string, unknown>;

export function lessonsAnswers(projects: Project[]) {
  const by: Record<string, RepoLessons> = {};
  const first = projects[0]?.id;
  if (first) {
    by[first] = {
      findings: 48,
      tasks: 9,
      unread: 2,
      lessons: [
        {
          id: "l1",
          kind: "look_for",
          text: "A token refresh that runs without holding the session lock in src/session.rs: two tabs refresh at once and one is signed out.",
          evidence: "From 4 findings, fixed each time",
          proposed: false,
        },
        {
          id: "l2",
          kind: "dont_flag",
          text: "unwrap() and expect() in tests under tests/: the team wants a test to stop at the first surprise.",
          evidence: "Dismissed 6 times",
          proposed: false,
        },
        {
          id: "l3",
          kind: "always_read",
          text: "src/db/migrations/: findings about queries turned on a column a migration renamed.",
          evidence: "Missed before twice",
          proposed: false,
        },
      ],
    };
  }
  const of = (a: Args): RepoLessons =>
    (by[a.projectId as string] ??= { findings: 0, tasks: 0, unread: 0, lessons: [] });
  let next = 100;
  return {
    review_lessons: (a: Args) => structuredClone(of(a)),
    review_lesson_keep: (a: Args) => {
      const r = of(a);
      const l = a.lesson as Lesson;
      const text = l.text.trim().replace(/\s+/g, " ");
      if (!text) throw new Error("a lesson needs some words");
      const at = r.lessons.find((x) => l.id && x.id === l.id);
      if (at) Object.assign(at, { kind: l.kind, text, proposed: false });
      else r.lessons.push({ ...l, id: `l${next++}`, text, proposed: false });
      return structuredClone(r);
    },
    review_lesson_delete: (a: Args) => {
      const r = of(a);
      r.lessons = r.lessons.filter((l) => l.id !== a.id);
      return structuredClone(r);
    },
    review_lessons_propose: async (a: Args) => {
      const r = of(a);
      if (!r.findings) throw new Error("no review of this repository has found anything yet");
      await new Promise((done) => setTimeout(done, 1200));
      r.lessons = r.lessons.filter((l) => !l.proposed);
      r.lessons.push({
        id: `l${next++}`,
        kind: "look_for",
        text: "An API handler that reads the workspace id from the request body instead of the session: three findings were requests that reached another workspace.",
        evidence: "From 3 findings, missed before once",
        proposed: true,
      });
      r.unread = 0;
      return structuredClone(r);
    },
    review_lessons_to_repo: () => ".github/instructions/review-lessons.instructions.md",
  };
}
