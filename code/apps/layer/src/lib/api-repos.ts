import { invoke } from "@tauri-apps/api/core";
import type { Synced } from "./types";

/**
 * What a repository's row does with git (REPO-7, REPO-10, REPO-11), split
 * from `api.ts` along their own seam and spread into `api`.
 */
export const reposApi = {
  syncRepos: (projectIds: string[]) => invoke<Synced[]>("sync_repos", { projectIds }),
  /** Rebase a repo's default branch in the clone onto origin's (REPO-10). */
  rebaseRepo: (projectId: string) => invoke<Synced>("rebase_repo", { projectId }),
  /** Ask origin for its default branch and save it (REPO-11). */
  recheckDefaultBranch: (projectId: string) =>
    invoke<Synced>("recheck_default_branch", { projectId }),
};
