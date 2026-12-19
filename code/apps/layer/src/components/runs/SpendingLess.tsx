import { listen } from "@tauri-apps/api/event";
import { memo, useEffect, useMemo, useState } from "react";
import { api } from "../../lib/api";
import { formatCost } from "../../lib/runs";
import {
  guardTally,
  learnedTotals,
  perTurn,
  spendingByAgent,
  spendingByRepo,
  type CostSide,
} from "../../lib/spending";
import type { ProjectNotes } from "../../lib/types-notes";
import type { Run } from "../../lib/types-runs";
import { HOLDOUT_RUNS, type HoldoutSaving } from "../../lib/usage";
import { useStore } from "../../store";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** "$0.42 a turn · 14 runs", or a dash with nothing priced. */
function side(s: CostSide) {
  const each = perTurn(s);
  if (each === null) return <span className="faint">—</span>;
  return (
    <>
      {formatCost(each)} a turn <span className="faint">· {plural(s.runs, "run")}</span>
    </>
  );
}

/** How far a side has got toward the runs the saving needs. */
function Progress({ runs }: { runs: number }) {
  const done = Math.min(runs, HOLDOUT_RUNS);
  return (
    <span
      className="spend-progress"
      title="Runs started with every tool, of those the saving needs"
    >
      {done} of {HOLDOUT_RUNS}
      <i>
        <b style={{ width: `${(done / HOLDOUT_RUNS) * 100}%` }} />
      </i>
    </span>
  );
}

function Stat({ label, value, note }: { label: string; value: string; note: React.ReactNode }) {
  return (
    <div className="run-stat">
      <div className="label">{label}</div>
      <div className="value">{value}</div>
      <div className="note">{note}</div>
    </div>
  );
}

/**
 * What spending less came to (ECON-9): the saving the holdout measures, the
 * tools and facts Layer learned per repository, and what the loop guard did,
 * over the runs the Usage view's filters leave.
 */
export const SpendingLess = memo(function SpendingLess({
  runs,
  saved,
  agentName,
}: {
  runs: Run[];
  saved: HoldoutSaving | null;
  agentName: (id: string) => string;
}) {
  const projects = useStore((s) => s.projects);
  const setView = useStore((s) => s.setView);
  const fail = useStore((s) => s.fail);
  const [notes, setNotes] = useState<ProjectNotes[] | null>(null);

  useEffect(() => {
    let current = true;
    const load = () => {
      api
        .listRepoNotes()
        .then((n) => {
          if (current) setNotes(n);
        })
        .catch(fail);
    };
    load();
    // Learning happens as agents end; a fact forgotten in Repos goes too.
    const ends = listen("runs:changed", load);
    const forgets = listen("notes:changed", load);
    return () => {
      current = false;
      void ends.then((un) => un());
      void forgets.then((un) => un());
    };
  }, [fail]);

  const agents = useMemo(() => spendingByAgent(runs), [runs]);
  const guard = useMemo(() => guardTally(runs), [runs]);
  const repos = useMemo(() => spendingByRepo(notes ?? []), [notes]);
  const totals = useMemo(() => learnedTotals(repos), [repos]);
  const name = (id: string) => projects.find((p) => p.id === id)?.name ?? id;

  const savedValue =
    saved?.saving === null || saved?.saving === undefined
      ? "—"
      : saved.saving >= 0
        ? `${Math.round(saved.saving * 100)}% less`
        : `${Math.round(-saved.saving * 100)}% more`;
  const savedNote = !saved
    ? "once a run is drawn either way"
    : saved.saving === null
      ? `measuring: ${Math.min(saved.held, HOLDOUT_RUNS)} of ${HOLDOUT_RUNS} runs with every tool`
      : `a turn, against ${plural(saved.held, "run")} with every tool`;

  return (
    <div className="spend">
      <div className="run-stats">
        <Stat label="Saved per turn" value={savedValue} note={savedNote} />
        <Stat
          label="Tools left out"
          value={String(totals.tools)}
          note={
            totals.toolRepos
              ? `in ${plural(totals.toolRepos, "repository", "repositories")}`
              : "none learned yet"
          }
        />
        <Stat
          label="Facts given"
          value={String(totals.given)}
          note={
            totals.learned
              ? `of ${totals.learned} learned${totals.factRepos ? `, in ${plural(totals.factRepos, "repository", "repositories")}` : ""}`
              : "none learned yet"
          }
        />
        <Stat
          label="Loop guard"
          value={String(guard.redirects)}
          note={
            guard.watched === 0 ? (
              "no watched run ended yet"
            ) : (
              <>
                {guard.redirects === 1 ? "redirect" : "redirects"} over{" "}
                {plural(guard.watched, "run")}
                {guard.stuck > 0 && (
                  <span className="spend-warn">; {guard.stuck} still needed you</span>
                )}
              </>
            )
          }
        />
      </div>

      <h3>By agent</h3>
      {agents.length === 0 ? (
        <p className="spend-empty">
          No run has ended yet that Claude Code, Codex or Copilot CLI started spared or held out.
        </p>
      ) : (
        <table className="run-table spend-table">
          <thead>
            <tr>
              <th>Agent</th>
              <th title="Runs drawn to start with every tool: the measure">With every tool</th>
              <th title="Runs started without the tools their repositories never use">Spared</th>
              <th>Measured</th>
            </tr>
          </thead>
          <tbody>
            {agents.map((a) => (
              <tr key={a.agent}>
                <td>{agentName(a.agent)}</td>
                <td>{side(a.held)}</td>
                <td>{side(a.spared)}</td>
                <td>
                  <Progress runs={a.held.runs} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      <h3>By repository</h3>
      {notes !== null && repos.length === 0 ? (
        <p className="spend-empty">
          Nothing learned yet. Layer learns from each Claude Code, Codex or Copilot CLI session as
          it ends: a tool goes once five sessions never used it, a fact once three ran into it.
        </p>
      ) : (
        <table className="run-table spend-table">
          <thead>
            <tr>
              <th>Repository</th>
              <th>Left out</th>
              <th>Facts</th>
              <th title="The most sessions any one agent had here">Learned from</th>
            </tr>
          </thead>
          <tbody>
            {repos.map((r) => (
              <tr key={r.projectId}>
                <td>{name(r.projectId)}</td>
                <td className="spend-tools">
                  {r.leftOut.length === 0 ? (
                    <span className="faint">nothing yet</span>
                  ) : (
                    r.leftOut.map((l) => (
                      <div key={l.agent}>
                        {l.tools.map((t) => (
                          <span key={t} className="ui-chip">
                            {t}
                          </span>
                        ))}{" "}
                        <span className="faint">{agentName(l.agent)}</span>
                      </div>
                    ))
                  )}
                </td>
                <td>
                  {r.given + r.learning === 0 ? (
                    <span className="faint">—</span>
                  ) : (
                    <>
                      {r.given} given
                      {r.learning > 0 && <span className="faint"> · {r.learning} learning</span>}
                    </>
                  )}
                </td>
                <td>{plural(r.sessions, "session")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <p className="spend-hint">
        A repository's facts, and forgetting one, are in{" "}
        <button type="button" className="ui-link" onClick={() => setView("repos")}>
          Repos
        </button>
        , under its Notes.
      </p>
    </div>
  );
});
