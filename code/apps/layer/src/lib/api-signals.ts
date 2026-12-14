import { invoke } from "@tauri-apps/api/core";
import type { PaneInfo } from "./types";
import type { PosthogProject } from "./types-integrations";
import type { SignalRange, SignalSource, SignalsView } from "./types-signals";

/**
 * Signals (§31), split from `api.ts` like `api-review.ts` and spread into
 * `api`, so a call is still `api.signalsView`.
 */
export const signalsApi = {
  signalsView: (range: SignalRange) => invoke<SignalsView>("signals_view", { range }),
  /** Returns at once; `signals:changed` follows the read (SIG-5). */
  signalsRefresh: () => invoke<void>("signals_refresh"),
  signalDismiss: (id: string, dismissed: boolean) =>
    invoke<void>("signal_dismiss", { id, dismissed }),
  /** A chat on the problem, kept with it so a ticket it files shows on the card (SIG-10). */
  signalInvestigate: (id: string, agentId: string, prompt: string) =>
    invoke<PaneInfo>("signal_investigate", { id, agentId, prompt }),
  /** How many projects the key can read; verified before it is kept (SIG-2). */
  posthogConnect: (host: string, key: string) => invoke<number>("posthog_connect", { host, key }),
  /** How many languages the project has; verified before the key is kept (LOC-1). */
  locizeConnect: (projectId: string, version: string, key: string) =>
    invoke<number>("locize_connect", { projectId, version, key }),
  posthogProjects: () => invoke<PosthogProject[]>("posthog_projects"),
  /** Checked against Grafana's labels or PostHog's projects before it is saved (SIG-3). */
  setSignalSources: (projectId: string, sources: SignalSource[]) =>
    invoke<void>("set_signal_sources", { projectId, sources }),
};
