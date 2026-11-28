import { invoke } from "@tauri-apps/api/core";
import type { ReviewStarted, ReviewState } from "./types-review";

/**
 * Layer's review before push (§30), split from `api.ts` like `api-spec.ts`
 * and spread into `api`, so a call is still `api.taskReview`.
 */
export const reviewApi = {
  taskReview: (taskId: string) => invoke<ReviewState>("task_review", { taskId }),
  /** Returns at once; `review:changed` follows each step. */
  taskReviewStart: (taskId: string) => invoke<ReviewStarted>("task_review_start", { taskId }),
  taskReviewDismiss: (taskId: string, findingId: string, dismissed: boolean) =>
    invoke<void>("task_review_dismiss", { taskId, findingId, dismissed }),
  /** Typed into `paneId` when given; returned either way, to start an agent with (REVW-9). */
  taskReviewFix: (taskId: string, findingIds: string[], paneId: string | null) =>
    invoke<string>("task_review_fix", { taskId, findingIds, paneId }),
};
