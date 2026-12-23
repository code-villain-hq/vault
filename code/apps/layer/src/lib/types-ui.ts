// The app's own preferences (config.json's `ui`), mirrored from config/ui.rs.
import type { PlanBuildPrefs } from "./types-acp";

export type ThemeChoice =
  | "night"
  | "day"
  | "tokyo-night"
  | "cursor-dark"
  | "cursor-light"
  | "ayu-dark"
  | "ayu-light"
  | "system";

export interface UiPrefs {
  scale: number;
  /** The app's colours (SET-5); "system" follows the Mac's appearance. */
  theme: ThemeChoice;
  terminal_font_size: number;
  /** An ACP conversation's text, in px (ACP-15). */
  conversation_font_size: number;
  restore_panes: boolean;
  /** How many panes may run at once (PANE-2): 32 to 64. */
  pane_limit: number;
  trust_agent_dirs: boolean;
  sync_jira_status: boolean;
  /** A banner for a new review or an assigned ticket, while the window is in the background. */
  system_notifications: boolean;
  /** A banner when an agent stops to wait on you while the window is away, and the dock count. */
  notify_waiting_agents: boolean;
  agents_read_panes: boolean;
  /** Claude Code starts in its auto mode (PANE-18). */
  agents_auto_mode: boolean;
  /** Agents start in macOS's sandbox, writing only in their task folder (PANE-27). */
  agents_sandbox: boolean;
  agents_aws: boolean;
  agents_push: boolean;
  /** Claude Code starts without the tools its repositories never use (ECON-2). */
  spend_less_tools: boolean;
  /** Claude Code starts with the facts learned about its repositories (ECON-4). */
  spend_less_facts: boolean;
  /** Claude Code is redirected once when it goes in circles (ECON-6). */
  spend_less_guard: boolean;
  /** Keep the Mac from idle sleep while an agent is working (STATE-7). */
  keep_awake: boolean;
  /** Layer's review starts by itself after a push to a branch with an open PR (REVW-12). */
  review_after_push: boolean;
  /** Send what reviewers and CI say to the task's agent (NEWS-1). */
  send_pr_news: boolean;
  /** Bots whose review threads may be sent that way, by login (NEWS-2). */
  trusted_bots: string[];
  /** Send the replies in a Slack thread to the agent that waits for them (SLK-1). */
  send_slack_replies: boolean;
  /** Draw a diagram on the Review tab (REVW-27). */
  review_diagram: boolean;
  review_model: string;
  verify_model: string;
  /** Plan, then build, by agent id (ACP-23). */
  plan_build: Record<string, PlanBuildPrefs>;
}
