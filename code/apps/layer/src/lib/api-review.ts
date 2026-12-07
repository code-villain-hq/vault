import { invoke } from "@tauri-apps/api/core";
import type {
  Lesson,
  RepoLessons,
  ReviewStarted,
  ReviewState,
  TheirReviewState,
  TheirStart,
} from "./types-review";

/**
 * Layer's review before push (§30), split from `api.ts` like `api-spec.ts`
 * and spread into `api`, so a call is still `api.taskReview`.
 */
export const reviewApi = {
  /** A repository's lessons from its reviews (REVW-29). */
  reviewLessons: (projectId: string) => invoke<RepoLessons>("review_lessons", { projectId }),
  /** Keep a lesson: a proposed one, an edit, or a new one (empty id). */
  reviewLessonKeep: (projectId: string, lesson: Lesson) =>
    invoke<RepoLessons>("review_lesson_keep", { projectId, lesson }),
  reviewLessonDelete: (projectId: string, id: string) =>
    invoke<RepoLessons>("review_lesson_delete", { projectId, id }),
  /** Claude Code reads the repository's review history; takes a minute. */
  reviewLessonsPropose: (projectId: string) =>
    invoke<RepoLessons>("review_lessons_propose", { projectId }),
  /** Writes them into the task's working copy; returns the file's path in it (REVW-30). */
  reviewLessonsToRepo: (projectId: string, taskId: string) =>
    invoke<string>("review_lessons_to_repo", { projectId, taskId }),

  taskReview: (taskId: string) => invoke<ReviewState>("task_review", { taskId }),
  /** Returns at once; `review:changed` follows each step. */
  taskReviewStart: (taskId: string) => invoke<ReviewStarted>("task_review_start", { taskId }),
  taskReviewDismiss: (taskId: string, findingId: string, dismissed: boolean) =>
    invoke<void>("task_review_dismiss", { taskId, findingId, dismissed }),
  /** Typed into `paneId` when given; returned either way, to start an agent with (REVW-9). */
  /** `edits`: the user's words for a finding's fix, by its id (REVW-21). With
   * `draft`, put in the agent's box rather than sent. */
  taskReviewFix: (
    taskId: string,
    findingIds: string[],
    edits: Record<string, string>,
    paneId: string | null,
    draft = false,
  ) => invoke<string>("task_review_fix", { taskId, findingIds, edits, paneId, draft }),

  /** Layer's review of someone else's pull request (REV-15); `repo` is `owner/name`. */
  theirReview: (repo: string, number: number, url: string) =>
    invoke<TheirReviewState>("their_review", { repo, number, url }),
  /** Returns at once; `their-review:changed` follows each step. */
  theirReviewStart: (repo: string, number: number, url: string) =>
    invoke<TheirStart>("their_review_start", { repo, number, url }),
  theirReviewDismiss: (
    repo: string,
    number: number,
    url: string,
    findingId: string,
    dismissed: boolean,
  ) =>
    invoke<TheirReviewState>("their_review_dismiss", { repo, number, url, findingId, dismissed }),
  /** One review from your account: the picks with your words (REV-17). */
  theirReviewPost: (
    repo: string,
    number: number,
    url: string,
    picks: { id: string; comment: string }[],
    requestChanges: boolean,
  ) => invoke<TheirReviewState>("their_review_post", { repo, number, url, picks, requestChanges }),
};
