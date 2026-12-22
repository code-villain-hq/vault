import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import type { AcpStanding, AcpVersion, AgentStatus } from "../lib/types";
import { useStore } from "../store";
import { HenchmanSettings } from "./henchman/HenchmanSettings";
import { PlanBuildSettings } from "./PlanBuildSettings";
import { BusyLabel, ErrorMessage, Field, Switch, useFailure } from "./ui";
import { useUiPrefs } from "./useUiPrefs";

/** The pane limit's choices (PANE-2): the default, and up to `MAX_PANES` in `pty.rs`. */
const PANE_LIMITS = [32, 48, 64];

/** A pill only where something is wrong (ACP-17): an agent that works stays quiet. */
const PILL: Partial<Record<AcpStanding, [string, string]>> = {
  older: ["Too old", "ui-status-danger"],
  newer: ["Not checked yet", "ui-status-warn"],
  unknown: ["Version unknown", "ui-status-warn"],
};

/** The program an ACP command runs: `claude-agent-acp`, `opencode`. */
const program = (v: AcpVersion) => v.command.split(" ")[0];

/** The line under an agent: whether it runs as a conversation here, and what to do if not. */
function conversation(agent: AgentStatus, v: AcpVersion | undefined): string | null {
  if (!agent.installed) return "Install it to use it.";
  if (!v) return null;
  const at = `${program(v)} ${v.version}`;
  switch (v.standing) {
    case "supported":
      return `Runs as a conversation too (${at}).`;
    case "older":
      return `${at}. As a conversation it needs ${v.checked}: update it first.`;
    case "newer":
      return `${at}, a major release past the ${v.checked} checked: it may go wrong as a conversation.`;
    case "unknown":
      return `${program(v)} said no version. As a conversation it was checked with ${v.checked}.`;
    case "missing":
      return `As a conversation it needs ${program(v)}.`;
  }
}

/**
 * Settings → Agents: the agents on this Mac and where each stands as a
 * conversation (ACP-17), how their terminals behave, and where their tasks'
 * folders go.
 */
export function AgentSettings() {
  const settings = useStore((s) => s.settings);
  const refreshSettings = useStore((s) => s.refreshSettings);
  const { ui, saveUi, failedUnder } = useUiPrefs<"terminals" | "pane-limit">();
  const folder = useFailure();
  const [root, setRoot] = useState("");
  const rootSaved = settings
    ? settings.worktree_root_is_default
      ? ""
      : settings.worktree_root
    : null;
  useEffect(() => {
    if (rootSaved !== null) setRoot(rootSaved);
  }, [rootSaved]);

  async function saveRoot(path: string) {
    folder.clear();
    try {
      await api.setWorktreeRoot(path.trim() || null);
      await refreshSettings();
    } catch (e) {
      folder.fail(e);
    }
  }

  async function pickRoot() {
    const picked = await openDialog({ directory: true, title: "Task folder location" });
    if (typeof picked === "string") {
      setRoot(picked);
      await saveRoot(picked);
    }
  }

  if (!settings || !ui) return null;
  return (
    <>
      <AgentList />
      <PlanBuildSettings />
      <HenchmanSettings />

      <Field
        label="Terminals"
        hint="Agents are resumed rather than restarted where their CLI supports it."
      >
        <div className="switch-list">
          <Switch
            label="Put terminals back when the app reopens"
            detail="Panes open last time reopen in the same worktrees."
            checked={ui.restore_panes}
            onChange={(v) => void saveUi({ restore_panes: v }, "terminals")}
          />
          <Switch
            label="Trust the folders this app creates"
            detail="Answers Claude Code's trust question before it asks, for worktrees and chat folders this app made."
            checked={ui.trust_agent_dirs}
            onChange={(v) => void saveUi({ trust_agent_dirs: v }, "terminals")}
          />
          <Switch
            label="Start Claude Code in auto mode"
            detail="Claude decides which commands and edits are safe and asks only about the rest. Off: it starts in Manual mode and asks before each command and edit. For agents started from now on."
            checked={ui.agents_auto_mode}
            onChange={(v) => void saveUi({ agents_auto_mode: v }, "terminals")}
          />
          <Switch
            label="Keep agents in their task folder"
            detail="macOS's sandbox lets an agent read only its task, your repos and its settings in your home folder, change files only in its task, the repos' copies and its own folders, and keeps it from your SSH keys and AWS sign-ins. Off: it can read and change anything you can. Builds that need more, like a global install, fail in it. For agents started from now on."
            checked={ui.agents_sandbox}
            onChange={(v) => void saveUi({ agents_sandbox: v }, "terminals")}
          />
          {ui.agents_sandbox && (
            <Switch
              label="Let agents push"
              detail="Agents in the sandbox can push and open pull requests as you: they read your SSH config, known hosts and public keys, and gh's settings, never your private key files. Keys have to be in an SSH agent such as Secretive; one without Touch ID signs for them without asking. For agents started from now on."
              checked={ui.agents_push}
              onChange={(v) => void saveUi({ agents_push: v }, "terminals")}
            />
          )}
          {ui.agents_sandbox && (
            <Switch
              label="Let agents use AWS"
              detail="Agents in the sandbox can read ~/.aws and renew its sign-ins, so they can do in AWS whatever your profiles can. They can't change your profiles. For agents started from now on."
              checked={ui.agents_aws}
              onChange={(v) => void saveUi({ agents_aws: v }, "terminals")}
            />
          )}
          <Switch
            label="Leave out tools a repository's agents never use"
            detail="Claude Code starts without the built-in tools its sessions in that repository have not used for ten prompts over several sessions, which makes every request smaller. One start in five still gets every tool, to measure what this saves and to give a tool back once the work needs it."
            checked={ui.spend_less_tools}
            onChange={(v) => void saveUi({ spend_less_tools: v }, "terminals")}
          />
          <Switch
            label="Tell agents what earlier sessions ran into"
            detail="When three sessions in a repository fail the same way and find what works, like a test command that is only installed under another launcher, Claude Code starts knowing it. Every fact is in Notes, where you can forget it. One start in five goes without, to measure what this saves."
            checked={ui.spend_less_facts}
            onChange={(v) => void saveUi({ spend_less_facts: v }, "terminals")}
          />
          <Switch
            label="Step in when an agent goes in circles"
            detail="When Claude Code keeps editing and failing the same way, far past how long its turns in that repository usually take, Haiku looks at what it did (its commands and file names, never the code) and Layer tells it once to try something materially different. If it is still stuck, the pane says it needs you. Layer never stops a turn. It waits until five turns in a repository have ended well."
            checked={ui.spend_less_guard}
            onChange={(v) => void saveUi({ spend_less_guard: v }, "terminals")}
          />
          <Switch
            label="Let agents read terminal output"
            detail="A dev server's log or a test run, instead of starting a second copy. Off until you want it: a shell's scrollback holds everything typed in it."
            checked={ui.agents_read_panes}
            onChange={(v) => void saveUi({ agents_read_panes: v }, "terminals")}
          />
        </div>
        {failedUnder("terminals")}
      </Field>

      <Field
        label="Most terminals running at once"
        hint="It stops a bug, or an agent, from starting more than this Mac can hold. Terminals that have ended don't count."
      >
        <div className="ui-segmented">
          {PANE_LIMITS.map((n) => (
            <button
              key={n}
              className="ui-segment"
              aria-pressed={ui.pane_limit === n}
              onClick={() => void saveUi({ pane_limit: n }, "pane-limit")}
            >
              {n}
            </button>
          ))}
        </div>
        {failedUnder("pane-limit")}
      </Field>

      <Field
        label="Task folder location"
        hint={
          <>
            Each task gets a folder here, with a worktree for every repository it touches. Now{" "}
            <code>{settings.worktree_root}</code>
            {settings.worktree_root_is_default ? " (default)" : ""}.
          </>
        }
      >
        <div className="row">
          <input
            className="ui-field"
            value={root}
            placeholder="(default: ~/.villain-worktrees)"
            onChange={(e) => setRoot(e.target.value)}
            onBlur={() => void saveRoot(root)}
          />
          <button className="ui-button" onClick={() => void pickRoot()}>
            Browse…
          </button>
        </div>
        <ErrorMessage>{folder.error}</ErrorMessage>
      </Field>
    </>
  );
}

/**
 * Every agent Layer knows, where it is on this Mac, and its ACP mode's
 * version against the one checked (ACP-17). The list of agents and the ACP
 * versions were two tabs, General and ACP, naming the same four agents.
 */
function AgentList() {
  const agents = useStore((s) => s.agents);
  const [versions, setVersions] = useState<AcpVersion[] | null>(null);
  const [busy, setBusy] = useState(false);
  const failure = useFailure();

  async function check() {
    setBusy(true);
    failure.clear();
    try {
      setVersions(await api.acpVersions());
    } catch (e) {
      failure.fail(e);
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    void check();
    // Once, as the tab opens; "Check again" after an update.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <Field
      label="Agents on this Mac"
      hint="Each runs in a terminal. One that runs as a conversation (ACP) is checked against the version Layer was tried with."
    >
      <div className="col">
        {agents.map((a) => {
          const v = versions?.find((x) => x.id === a.id);
          const line = conversation(a, v);
          const pill = a.installed && v ? PILL[v.standing] : undefined;
          return (
            <div key={a.id} className="row agent-row">
              <div className="col agent-row-name">
                <span>
                  {a.name}{" "}
                  {a.path ? (
                    <code>{a.path}</code>
                  ) : (
                    <span className="muted">not found on PATH</span>
                  )}
                </span>
                {line && <span className="muted">{line}</span>}
              </div>
              <div className="spacer" />
              {pill && <span className={`ui-status ${pill[1]}`}>{pill[0]}</span>}
            </div>
          );
        })}
        <div className="row">
          <button className="ui-button" disabled={busy} onClick={() => void check()}>
            <BusyLabel busy={busy} idle="Check again" working="Checking…" />
          </button>
        </div>
        <ErrorMessage>{failure.error}</ErrorMessage>
      </div>
    </Field>
  );
}
