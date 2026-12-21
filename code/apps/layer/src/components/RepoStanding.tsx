import { ago } from "../lib/time";
import type { RepoHealth } from "../lib/types";

/** The clone's default branch against origin's, when it is not level. */
export function Standing({ h, branch }: { h: RepoHealth | undefined; branch: string }) {
  if (!h || h.behind === null || h.ahead === null) return null;
  if (h.ahead > 0) {
    return (
      <span
        className="ui-status ui-status-warn"
        title={`Your clone's ${branch} has ${h.ahead} commit${h.ahead === 1 ? "" : "s"} origin does not${h.behind ? `, and is ${h.behind} behind` : ""}. Sync leaves it alone; Rebase onto origin brings it level.`}
      >
        {h.ahead} own commit{h.ahead === 1 ? "" : "s"}
        {h.behind > 0 && ` · ${h.behind} behind`}
      </span>
    );
  }
  if (h.behind > 0) {
    return (
      <span
        className="ui-chip"
        title={`Your clone's ${branch} is ${h.behind} commit${h.behind === 1 ? "" : "s"} behind origin. Sync fast-forwards it.`}
      >
        ↓{h.behind}
      </span>
    );
  }
  return null;
}

/** Whether the app's copy exists, and when a Sync last reached origin. */
export function CopyState({ h, now }: { h: RepoHealth | undefined; now: number }) {
  if (!h) return null;
  if (!h.store) {
    return (
      <span className="rstore warn" title="Sync makes it, if the clone is there">
        no copy yet
      </span>
    );
  }
  return (
    <span className="rstore" title={`The app's copy: ${h.store}`}>
      {h.synced_at ? `synced ${ago(h.synced_at * 1000, now)}` : "not synced yet"}
    </span>
  );
}
