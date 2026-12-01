import { create } from "zustand";
import { api } from "./api";
import type { ReviewProgress, TheirReviewState } from "./types-review";

/** What a card names its pull request by: `owner/name`, number and link. */
export interface TheirTarget {
  repo: string;
  number: number;
  url: string;
}

/** Events name a review by `pull:` and its card's link. */
const PREFIX = "pull:";

/**
 * Layer's reviews of other people's pull requests (REV-15), by card link.
 * A card reads its own when it shows; `their-review:changed` reads again
 * one already read (`Watchers.tsx`), and a running one's steps come as
 * `their-review:progress`. Nothing is polled.
 */
interface TheirReviews {
  byUrl: Record<string, TheirReviewState>;
  targets: Record<string, TheirTarget>;
  /** Cards whose repository is not one of yours: Review with Layer found nothing to fetch it into. */
  unregistered: Record<string, true>;
  /** Start a review; true when it started or one already runs. */
  start: (pr: TheirTarget) => Promise<boolean>;
  load: (pr: TheirTarget) => Promise<void>;
  set: (url: string, state: TheirReviewState) => void;
  changed: (id: string) => void;
  progress: (id: string, progress: ReviewProgress) => void;
}

export const useTheirReviews = create<TheirReviews>((set, get) => ({
  byUrl: {},
  targets: {},
  unregistered: {},
  start: async (pr) => {
    const started = await api.theirReviewStart(pr.repo, pr.number, pr.url);
    set((s) => {
      const unregistered = { ...s.unregistered };
      if (started === "not_registered") unregistered[pr.url] = true;
      else delete unregistered[pr.url];
      return { unregistered };
    });
    await get().load(pr);
    return started !== "not_registered";
  },
  load: async (pr) => {
    set((s) => ({ targets: { ...s.targets, [pr.url]: pr } }));
    const state = await api.theirReview(pr.repo, pr.number, pr.url);
    get().set(pr.url, state);
  },
  set: (url, state) => set((s) => ({ byUrl: { ...s.byUrl, [url]: state } })),
  changed: (id) => {
    const target = id.startsWith(PREFIX) ? get().targets[id.slice(PREFIX.length)] : undefined;
    if (target)
      void get()
        .load(target)
        .catch(() => {});
  },
  progress: (id, progress) =>
    set((s) => {
      const url = id.startsWith(PREFIX) ? id.slice(PREFIX.length) : "";
      const state = s.byUrl[url];
      // Only into a review still running: a late report must not bring
      // back the steps of one that has finished.
      if (!state?.progress) return s;
      return { byUrl: { ...s.byUrl, [url]: { ...state, progress } } };
    }),
}));
