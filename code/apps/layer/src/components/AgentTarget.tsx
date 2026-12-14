import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { paneName } from "../lib/derive";
import { useRunningAgentsOf } from "../lib/panes";
import type { PaneInfo, TaskView } from "../lib/types";
import { useStore } from "../store";

/**
 * Where a prompt about a task should go: an agent already running in it, or
 * a new one started with the prompt as its opening message.
 */
export function useAgentTarget(task: TaskView) {
  const agents = useStore((s) => s.agents);
  const refreshPanes = useStore((s) => s.refreshPanes);
  const setTab = useStore((s) => s.setTab);

  const running = useRunningAgentsOf(task.id);
  const installed = useMemo(() => agents.filter((a) => a.installed && a.terminal), [agents]);
  const [target, setTarget] = useState("");
  const [agentId, setAgentId] = useState("");
  const [scope, setScope] = useState<string | null>(null);

  // The first agent still running is most likely the one that did the work.
  // A pick that has since exited falls back to it.
  useEffect(() => {
    if (!running.some((p) => p.id === target)) setTarget(running[0]?.id ?? "");
  }, [running, target]);
  useEffect(() => {
    if (!installed.some((a) => a.id === agentId)) setAgentId(installed[0]?.id ?? "");
  }, [installed, agentId]);

  const pane = running.find((p) => p.id === target) ?? null;

  return {
    running,
    installed,
    target,
    setTarget,
    agentId,
    setAgentId,
    scope,
    setScope,
    pane,
    /** Nothing is running and nothing could be started. */
    stuck: running.length === 0 && !agentId,
    /**
     * Send through `deliver`, which types into the pane when given one and
     * otherwise returns the prompt to start an agent with. Returns the pane
     * that got it; name it with `paneName`, as the picker does.
     */
    async send(
      deliver: (paneId: string | null, scope: string | null) => Promise<string>,
    ): Promise<PaneInfo> {
      if (pane) {
        await deliver(pane.id, null);
        return pane;
      }
      const prompt = await deliver(null, scope);
      const started = await api.spawnAgent(task.id, agentId, scope, prompt);
      await refreshPanes();
      setTab("terminals");
      return started;
    },
  };
}

/** The selects for `useAgentTarget`, sized for a modal footer. */
export function AgentTargetFields({
  task,
  at,
  disabled,
}: {
  task: TaskView;
  at: ReturnType<typeof useAgentTarget>;
  disabled?: boolean;
}) {
  if (at.running.length === 0) {
    return (
      <>
        <label className="review-target">
          <span>Start</span>
          <select
            className="ui-field"
            value={at.agentId}
            onChange={(e) => at.setAgentId(e.target.value)}
            disabled={disabled}
          >
            {at.installed.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
        </label>
        <label className="review-target">
          <span>in</span>
          <select
            className="ui-field"
            value={at.scope ?? ""}
            onChange={(e) => at.setScope(e.target.value || null)}
            disabled={disabled}
          >
            <option value="">the task folder</option>
            {task.checkouts.map((c) => (
              <option key={c.id} value={c.id}>
                only {c.project_name}
              </option>
            ))}
          </select>
        </label>
      </>
    );
  }
  if (at.running.length === 1) return null;
  return (
    <label className="review-target">
      <span>Send to</span>
      <select
        className="ui-field"
        value={at.target}
        onChange={(e) => at.setTarget(e.target.value)}
        disabled={disabled}
      >
        {at.running.map((p) => (
          <option key={p.id} value={p.id}>
            {paneName(p)}
          </option>
        ))}
      </select>
    </label>
  );
}
