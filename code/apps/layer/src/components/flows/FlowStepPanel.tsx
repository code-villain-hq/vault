import { openUrl } from "@tauri-apps/plugin-opener";
import { useState } from "react";
import { api } from "../../lib/api";
import { copyText } from "../../lib/clipboard";
import {
  askInFlowChat,
  dataDiff,
  formatMs,
  msSoFar,
  redrawPrompt,
  stepPrompt,
  useFlows,
} from "../../lib/flows";
import { ago } from "../../lib/time";
import type { Flow } from "../../lib/types-flows";
import { ErrorMessage, useFailure } from "../ui";

/**
 * The current step (FLOW-7): what happens there, the data it carries next
 * to the step before, where it ends or branches, its code, and the notes
 * people left on it (FLOW-8).
 */
export function FlowStepPanel({ flow, order, at }: { flow: Flow; order: number[]; at: number }) {
  const i = order[at];
  const step = flow.steps[i];
  const service = flow.services[step.service];
  const map = flow.map === true;
  const target = step.to != null ? flow.services[step.to] : undefined;
  // A map's calls are in no order, so one is never told against another.
  const before = !map && at > 0 ? flow.steps[order[at - 1]] : undefined;
  const diff = map ? { kept: step.data, added: [], dropped: [] } : dataDiff(before, step);
  const total = map ? 0 : msSoFar(flow, order, at);
  const link = flow.links[i] ?? null;
  const notes = flow.notes.filter((n) => n.step === i);
  const put = useFlows((s) => s.put);
  const failure = useFailure();
  const [note, setNote] = useState("");
  const [empty, setEmpty] = useState(false);

  const ask = (prompt: string) => {
    failure.clear();
    askInFlowChat(flow.id, prompt).catch(failure.fail);
  };
  const add = async () => {
    const text = note.trim();
    if (!text) return setEmpty(true);
    failure.clear();
    try {
      put(await api.flowNoteAdd(flow.id, i, text));
      setNote("");
    } catch (e) {
      failure.fail(e);
    }
  };
  const drop = async (id: string) => {
    failure.clear();
    try {
      put(await api.flowNoteDelete(flow.id, id));
    } catch (e) {
      failure.fail(e);
    }
  };
  const where = step.file ? `${step.file}${step.line ? `:${step.line}` : ""}` : null;

  return (
    <section className="flow-panel" aria-label={map ? "The open call" : "The current step"}>
      <header className="flow-panel-head">
        <h3>{step.title}</h3>
        <span className="flow-muted">
          {map
            ? `${service?.name ?? "?"} calls ${target?.name ?? "?"} by ${step.via ?? "other"}`
            : `in ${service?.name ?? "?"}`}
        </span>
        <span className="flow-time">
          {[step.ms != null && `~${formatMs(step.ms)}`, total > 0 && `${formatMs(total)} so far`]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </header>

      {flow.stale.includes(i) && (
        <div className="flow-stale" role="status">
          <span>
            {where ?? "Its file"} changed since this {map ? "map" : "flow"} was drawn.
          </span>
          <button type="button" className="ui-button" onClick={() => ask(redrawPrompt(flow))}>
            Redraw
          </button>
        </div>
      )}

      <p className="flow-what">{step.what}</p>

      {(step.data.length > 0 || diff.dropped.length > 0) && (
        <>
          <div className="flow-small">
            {map
              ? "What wires it up"
              : `Data it carries${before ? " (changes since the step before)" : ""}`}
          </div>
          <div className="flow-chips">
            {diff.kept.map((d) => (
              <span key={d} className="flow-chip">
                {d}
              </span>
            ))}
            {diff.added.map((d) => (
              <span key={d} className="flow-chip added">
                + {d}
              </span>
            ))}
            {diff.dropped.map((d) => (
              <span key={d} className="flow-chip dropped" title="No longer carried">
                {d}
              </span>
            ))}
          </div>
        </>
      )}

      {step.branch && <p className="flow-branch">⑂ {step.branch}</p>}
      {step.end && (
        <p className={`flow-ends ${step.end}`}>
          {step.end === "good"
            ? "The flow ends here, as it should."
            : "The flow ends here: it failed."}
        </p>
      )}

      <div className="flow-code">
        {where && <code>{where}</code>}
        {where && (
          <button
            type="button"
            className="ui-button"
            title={link ? "On GitHub, at the commit it was drawn from" : "Copies the path"}
            onClick={() => (link ? void openUrl(link) : void copyText(where))}
          >
            {link ? "Open code" : "Copy path"}
          </button>
        )}
        <button type="button" className="ui-button" onClick={() => ask(stepPrompt(flow, i))}>
          {map ? "Ask about this call" : "Ask about this step"}
        </button>
      </div>

      <div className="flow-small">Notes</div>
      {notes.map((n) => (
        <div key={n.id} className="flow-note">
          <span>{n.text}</span>
          <span className="flow-muted">
            {n.by} · {ago(n.at)}
          </span>
          <button
            type="button"
            className="ui-link"
            aria-label="Delete note"
            onClick={() => void drop(n.id)}
          >
            Delete
          </button>
        </div>
      ))}
      <div className="flow-note-add">
        <input
          className="ui-field"
          value={note}
          maxLength={500}
          placeholder={`What someone should know about this ${map ? "call" : "step"}`}
          onChange={(e) => {
            setNote(e.target.value);
            setEmpty(false);
          }}
          onKeyDown={(e) => e.key === "Enter" && void add()}
        />
        <button type="button" className="ui-button" onClick={() => void add()}>
          Add note
        </button>
      </div>
      {empty && <ErrorMessage>Write the note first.</ErrorMessage>}
      {failure.error && <ErrorMessage>{failure.error}</ErrorMessage>}
    </section>
  );
}
