import { useState } from "react";
import { api } from "../../lib/api";
import { day } from "../../lib/routines";
import type { Does, Limits, Routine, RoutinePatch, Starts } from "../../lib/types-routines";
import { useStore } from "../../store";
import { BusyLabel, ErrorMessage, Field, useFailure } from "../ui";

type Save = (patch: RoutinePatch, undo?: () => void) => Promise<void>;

const STARTS: [Starts, string][] = [
  ["schedule", "On a schedule"],
  ["ticket", "On a ticket"],
];

const DOES: [Does, string][] = [
  ["plan", "Plan, then ask you"],
  ["pr", "Straight to a pull request"],
];

/** Each limit, with what happens past it (ROUT-18). */
const LIMITS: [keyof Limits, string, string][] = [
  ["at_once", "At work at once", "More wait their turn, oldest first."],
  ["per_day", "Started a day", "The rest wait for the next day."],
  ["prs", "Pull requests, each run", "Drafts, without asking you."],
  ["comments", "Comments, each run", "On its own ticket only."],
  ["tickets", "Tickets it files, each run", "Past it, the run asks you."],
  ["slack", "Slack posts, each run", "To the channel set in Settings → Slack."],
];

/**
 * A routine's limits (ROUT-18), each saved when it loses focus. A routine
 * on a schedule has no task, so it is shown only `only`.
 */
export function LimitsField({
  r,
  save,
  only,
}: {
  r: Routine;
  save: Save;
  only?: (keyof Limits)[];
}) {
  function limit(key: keyof Limits, value: string) {
    const n = Math.round(Number(value));
    if (!Number.isFinite(n) || n === r.limits[key]) return;
    void save({ limits: { ...r.limits, [key]: n } });
  }

  return (
    <Field label="Limits" hint="What its runs do without asking you, 0 to 20 each.">
      <div className="routine-limits">
        {LIMITS.filter(([key]) => !only || only.includes(key)).map(([key, text, past]) => (
          <label key={key} className="routine-limit" title={past}>
            <input
              key={`${key}-${r.limits[key]}`}
              className="ui-field routine-time"
              type="number"
              min={0}
              max={20}
              defaultValue={r.limits[key]}
              onBlur={(e) => limit(key, e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
              }}
            />
            <span>{text}</span>
          </label>
        ))}
      </div>
    </Field>
  );
}

/**
 * What starts a routine (ROUT-12). On a ticket is offered while the
 * workspace has a tracker; one already on a ticket keeps it, saying why it
 * reads nothing.
 */
export function StartsField({ r, save }: { r: Routine; save: Save }) {
  const tracker = useStore((s) => s.settings?.tracker ?? null);
  return (
    <Field
      label="Starts"
      hint={
        r.starts === "ticket"
          ? "When a ticket gets its label in the tracker, from anywhere."
          : tracker
            ? "On its schedule, or when a ticket gets a label."
            : "On its schedule. Connect a tracker in Settings → Tickets to start on a ticket."
      }
    >
      <div className="ui-segmented">
        {STARTS.map(([value, label]) => (
          <button
            key={value}
            className="ui-segment"
            aria-pressed={r.starts === value}
            disabled={value === "ticket" && !tracker && r.starts !== "ticket"}
            onClick={() => r.starts !== value && void save({ starts: value })}
          >
            {label}
          </button>
        ))}
      </div>
    </Field>
  );
}

/**
 * A routine on a ticket (ROUT-13, ROUT-14, ROUT-18): which tickets, what
 * it does with them, its limits, and the tickets it holds or that wait.
 */
export function TicketFields({ r, save }: { r: Routine; save: Save }) {
  const [project, setProject] = useState(r.project);
  const [label, setLabel] = useState(r.label);

  return (
    <>
      <Field
        label="Which tickets"
        hint="Not done, not an epic, nobody else's, and with no task here. Read every 5 minutes, oldest first."
      >
        <div className="routine-when">
          <input
            className="ui-field"
            aria-label="Project"
            placeholder="Project, or owner/repo"
            value={project}
            onChange={(e) => setProject(e.target.value)}
            onBlur={() => {
              if (project.trim() === r.project) return;
              void save({ project }, () => setProject(r.project));
            }}
          />
          <span className="muted">with the label</span>
          <input
            className="ui-field"
            aria-label="Label"
            placeholder="Label"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            onBlur={() => {
              if (label.trim() === r.label) return;
              void save({ label }, () => setLabel(r.label));
            }}
          />
        </div>
      </Field>
      <Reading r={r} />

      <Field
        label="What it does"
        hint={
          r.does === "plan"
            ? "Its agent writes a spec and waits for your Go on in the lair."
            : "Its agent implements the ticket and opens draft pull requests within the limits."
        }
      >
        <div className="ui-segmented">
          {DOES.map(([value, text]) => (
            <button
              key={value}
              className="ui-segment"
              aria-pressed={r.does === value}
              onClick={() => r.does !== value && void save({ does: value })}
            >
              {text}
            </button>
          ))}
        </div>
      </Field>

      <LimitsField r={r} save={save} />
    </>
  );
}

/** When it last read its tracker, and what it holds or keeps waiting. */
function Reading({ r }: { r: Routine }) {
  const [starting, setStarting] = useState(false);
  const failure = useFailure();

  async function startHeld() {
    setStarting(true);
    failure.clear();
    try {
      await api.routineStartHeld(r.id);
    } catch (e) {
      failure.fail(e);
    } finally {
      setStarting(false);
    }
  }

  const keys = (list: { key: string; title: string }[]) =>
    list.map((t) => (
      <span key={t.key} className="routine-ticket" title={t.title}>
        {t.key}
      </span>
    ));
  return (
    <div className="routine-reading">
      {r.read_error ? (
        <ErrorMessage>{r.read_error}</ErrorMessage>
      ) : (
        r.read_at && (
          <div className="muted">
            Read {day(r.read_at)}
            {r.more ? ". More than 50 had the label; the oldest 50 were read." : "."}
          </div>
        )
      )}
      {r.held.length > 0 && (
        <div className="routine-held">
          <span>
            {r.held.length === 1 ? "1 ticket" : `${r.held.length} tickets`} had the label when it
            was turned on:
          </span>
          {keys(r.held)}
          <button className="ui-button" disabled={starting} onClick={() => void startHeld()}>
            <BusyLabel busy={starting} idle="Start them" working="Starting…" />
          </button>
        </div>
      )}
      {r.waiting.length > 0 && (
        <div className="routine-held muted">
          <span>Waiting for room:</span>
          {keys(r.waiting)}
        </div>
      )}
      <ErrorMessage>{failure.error}</ErrorMessage>
    </div>
  );
}
