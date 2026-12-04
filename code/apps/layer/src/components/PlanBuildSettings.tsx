import type { AgentStatus, ModelChoice, PlanBuildPrefs } from "../lib/types";
import { useStore } from "../store";
import { Field, Switch } from "./ui";
import { useUiPrefs } from "./useUiPrefs";

const NONE: PlanBuildPrefs = { on: false, plan: "", build: "", light: "" };

/**
 * Settings → Agents: Plan, then build (ACP-23), for each agent whose
 * conversations have a plan mode. The models are the ones the agent last
 * offered a conversation (BOT-17): an agent names them to nothing else.
 */
export function PlanBuildSettings() {
  const agents = useStore((s) => s.agents);
  const settings = useStore((s) => s.settings);
  const { ui, saveUi, failedUnder } = useUiPrefs<"plan-build">();
  if (!settings || !ui) return null;
  const planners = agents.filter((a) => a.plans);
  if (planners.length === 0) return null;
  const all = ui.plan_build ?? {};

  function save(id: string, patch: Partial<PlanBuildPrefs>) {
    const next = { ...(all[id] ?? NONE), ...patch };
    void saveUi({ plan_build: { ...all, [id]: next } }, "plan-build");
  }

  return (
    <Field
      label="Plan, then build"
      hint="In a conversation's plan mode the agent plans on one model, and the plan ends by naming the model to build it on: the usual one, the planning one for risky work, or a lighter one for small work. Outside a plan it runs on the build model. Picking another model in a conversation turns this off there."
    >
      <div className="col">
        {planners.map((a) => (
          <PlanBuildRow
            key={a.id}
            agent={a}
            prefs={all[a.id] ?? NONE}
            models={settings.agent_models[a.id] ?? []}
            save={(patch) => save(a.id, patch)}
          />
        ))}
      </div>
      {failedUnder("plan-build")}
    </Field>
  );
}

function PlanBuildRow({
  agent,
  prefs,
  models,
  save,
}: {
  agent: AgentStatus;
  prefs: PlanBuildPrefs;
  models: ModelChoice[];
  save: (patch: Partial<PlanBuildPrefs>) => void;
}) {
  const missing = prefs.on && (!prefs.plan || !prefs.build);
  const terminal =
    agent.id === "claude"
      ? " In a terminal, Claude Code plans on Opus and builds on Sonnet (its opusplan) when these are Opus and Sonnet."
      : "";
  return (
    <div className="col">
      <Switch
        label={agent.name}
        detail={
          missing
            ? "Choose the model it plans on and the one it builds on."
            : `For conversations started from now on.${terminal}`
        }
        checked={prefs.on}
        onChange={(on) => save({ on })}
      />
      {prefs.on &&
        (models.length === 0 ? (
          <span className="muted">
            Open a conversation with {agent.name} once, and the models it offers show here.
          </span>
        ) : (
          <div className="row">
            <ModelSelect
              label="Plans on"
              value={prefs.plan}
              models={models}
              onChange={(plan) => save({ plan })}
            />
            <ModelSelect
              label="Builds on"
              value={prefs.build}
              models={models}
              onChange={(build) => save({ build })}
            />
            <ModelSelect
              label="Small work on"
              value={prefs.light}
              models={models}
              none="Same as building"
              onChange={(light) => save({ light })}
            />
          </div>
        ))}
    </div>
  );
}

function ModelSelect({
  label,
  value,
  models,
  none,
  onChange,
}: {
  label: string;
  value: string;
  models: ModelChoice[];
  none?: string;
  onChange: (value: string) => void;
}) {
  // A model saved before this agent named its models, or one it no longer offers.
  const unknown = value !== "" && !models.some((m) => m.value === value);
  return (
    <label className="col">
      <span className="muted">{label}</span>
      <select
        className="ui-field"
        aria-label={label}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      >
        <option value="">{none ?? "Choose…"}</option>
        {models.map((m) => (
          <option key={m.value} value={m.value}>
            {m.name}
          </option>
        ))}
        {unknown && <option value={value}>{value} (not offered now)</option>}
      </select>
    </label>
  );
}
