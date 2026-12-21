import { useMemo, useState } from "react";
import { api } from "../../lib/api";
import { goTo } from "../../lib/goto";
import { useLair } from "../../lib/henchman-lair";
import { useOrders } from "../../lib/henchman-orders";
import { waiting, type Waiting } from "../../lib/lair";
import { mergedRows, useMerged, type MergedRow } from "../../lib/merged";
import { useRoutines } from "../../lib/routines";
import type { TaskView } from "../../lib/types";
import type { HenchmanNeed } from "../../lib/types-henchman";
import type { RoutineRun } from "../../lib/types-routines";
import { useStore } from "../../store";
import { FinishTask } from "../FinishTask";
import { ErrorMessage, useFailure } from "../ui";
import { AtWork } from "./AtWork";
import { MergedDialog } from "./Merged";
import { OrdersDialog } from "./Orders";

/** Lines of "Done for you" shown before "N more". */
const SHOWN = 5;

/**
 * The lair (HEN-5): beside the Henchman, only what the user can do, what
 * the Henchman did for them, and what is at work now. Everything else is
 * in Work, one link away.
 */
export function LairColumn() {
  const tasks = useStore((s) => s.tasks);
  const panes = useStore((s) => s.panes);
  const prs = useStore((s) => s.prs);
  const select = useStore((s) => s.select);
  const setView = useStore((s) => s.setView);
  const lair = useLair((s) => s.lair);
  const setLair = useLair((s) => s.set);
  const standing = useOrders((s) =>
    s.orders ? s.orders.orders.length + s.orders.left_alone.length : 0,
  );
  const waits = useMemo(() => waiting(tasks, panes, prs), [tasks, panes, prs]);
  const [finishing, setFinishing] = useState<TaskView | null>(null);
  const [orders, setOrders] = useState(false);
  const [landed, setLanded] = useState(false);
  const [more, setMore] = useState(false);
  const failure = useFailure();
  const routines = useRoutines((s) => s.routines);
  const [going, setGoing] = useState<string | null>(null);

  const needs = useMemo(() => [...(lair?.needs ?? [])].reverse(), [lair]);
  // A routine's plans first, then its runs that ask (ROUT-21): the user's
  // to approve, never the Henchman's.
  const plans = useMemo(() => routineNeeds(routines?.runs ?? []), [routines]);
  const routineName = (run: RoutineRun) =>
    routines?.routines.find((r) => r.id === run.routine_id)?.name ?? "a routine";
  const merged = useMerged((s) => s.merged);
  const { held, backlog } = useMemo(() => mergedRows(merged, tasks), [merged, tasks]);
  const did = lair?.did ?? [];
  const count =
    plans.length + needs.length + waits.length + held.length + (backlog.length > 0 ? 1 : 0);
  const named = new Set([
    ...waits.flatMap((w) => (w.task ? [w.task.id] : [])),
    ...[...held, ...backlog].map((r) => r.task_id),
  ]);
  const others = tasks.filter((t) => !named.has(t.id)).length;

  async function done(need: HenchmanNeed) {
    failure.clear();
    try {
      setLair(await api.henchmanNeedDone(need.id));
    } catch (e) {
      failure.fail(e);
    }
  }

  async function keep(row: MergedRow) {
    failure.clear();
    try {
      await api.keepMergedTask(row.task_id);
    } catch (e) {
      failure.fail(e);
    }
  }

  async function goOn(run: RoutineRun) {
    failure.clear();
    setGoing(run.id);
    try {
      await api.routineGoOn(run.id);
    } catch (e) {
      failure.fail(e);
    } finally {
      setGoing(null);
    }
  }

  function openRun(run: RoutineRun) {
    const task = tasks.find((t) => t.id === run.task_id);
    if (task) select(task.id);
    else failure.fail(new Error("Its task is gone."));
  }

  function openWait(w: Waiting) {
    if (w.finish && w.task) setFinishing(w.task);
    else if (w.pane) goTo(`pane:${w.pane.task_id}:${w.pane.id}`);
    else if (w.task) select(w.task.id);
  }

  return (
    <aside className="lair" aria-label="The lair">
      <section>
        <h2 className="lair-h">Needs you {count > 0 && <span className="n">{count}</span>}</h2>
        {count === 0 && <div className="lair-calm">Nothing needs you.</div>}
        {plans.map((run, i) => (
          <NeedRow
            key={run.id}
            first={i === 0}
            k={run.ticket}
            at={run.ended ?? run.started}
            text={`${run.state === "plan" ? "Plan ready" : "Asks you"} · ${routineName(run)}${
              run.said ? `: ${run.said}` : ""
            }`}
            title={run.title}
            act={run.state === "plan" ? (going === run.id ? "Going on…" : "Go on") : "Open"}
            onAct={() => (run.state === "plan" ? void goOn(run) : openRun(run))}
            also={run.state === "plan" ? { label: "Open", onClick: () => openRun(run) } : undefined}
          />
        ))}
        {needs.map((n, i) => (
          <NeedRow
            key={n.id}
            first={plans.length === 0 && i === 0}
            k={n.key}
            at={n.at}
            text={n.text}
            act={n.taskId ? "Open" : null}
            onAct={() => n.taskId && select(n.taskId)}
            onDone={() => void done(n)}
          />
        ))}
        {waits.map((w, i) => (
          <NeedRow
            key={w.id}
            first={plans.length + needs.length === 0 && i === 0}
            k={w.key}
            text={w.why}
            title={w.task?.name}
            act={w.finish ? "Finish" : "Open"}
            onAct={() => openWait(w)}
          />
        ))}
        {held.map((r, i) => (
          <NeedRow
            key={r.task_id}
            first={plans.length + needs.length + waits.length === 0 && i === 0}
            k={r.task.issue_key ?? r.task.name}
            text={`Merged, not finished. ${r.why ?? ""}`}
            title={`${r.task.name}\n${r.why ?? ""}`}
            act="Open"
            onAct={() => select(r.task_id)}
            also={{ label: "Keep", onClick: () => void keep(r) }}
          />
        ))}
        {backlog.length > 0 && (
          <NeedRow
            first={count === 1}
            k="Merged earlier"
            text={`${backlog.length} ${
              backlog.length === 1 ? "task" : "tasks"
            } merged before Layer could finish them.`}
            act="Review"
            onAct={() => setLanded(true)}
          />
        )}
        <ErrorMessage>{failure.error}</ErrorMessage>
      </section>
      {did.length > 0 && (
        <section>
          <h2 className="lair-h">Done for you</h2>
          <div className="lair-dids">
            {(more ? did : did.slice(0, SHOWN)).map((d) => (
              <div key={`${d.at}${d.what}`} className="lair-did">
                <span className="at">{when(d.at)}</span>
                {d.taskId && d.key ? (
                  <button
                    className="k"
                    title={`Open ${d.key} in Work`}
                    onClick={() => select(d.taskId!)}
                  >
                    {d.key}
                  </button>
                ) : (
                  <span className="k">{d.key}</span>
                )}
                <span className="w" title={d.what}>
                  {d.what}
                </span>
              </div>
            ))}
          </div>
          {did.length > SHOWN && (
            <button className="ui-link lair-more" onClick={() => setMore(!more)}>
              {more ? "Fewer" : `${did.length - SHOWN} more`}
            </button>
          )}
        </section>
      )}
      <AtWork />
      <div className="lair-foot">
        {others > 0 && (
          <button className="ui-link" onClick={() => setView("work")}>
            {others} {count > 0 ? "others" : others === 1 ? "task" : "tasks"} in Work
          </button>
        )}
        <button className="ui-link" onClick={() => setOrders(true)}>
          {standing > 0
            ? `${standing} standing order${standing === 1 ? "" : "s"}`
            : "Standing orders"}
        </button>
      </div>
      {finishing && <FinishTask task={finishing} onClose={() => setFinishing(null)} />}
      {landed && <MergedDialog rows={backlog} onClose={() => setLanded(false)} />}
      {orders && <OrdersDialog onClose={() => setOrders(false)} />}
    </aside>
  );
}

/**
 * One thing that needs the user. The first has its action as the primary
 * button; the rest show theirs on hover, where the time was, so a row
 * never changes height under the pointer.
 */
function NeedRow({
  first,
  k,
  at,
  text,
  title,
  act,
  onAct,
  also,
  onDone,
}: {
  first: boolean;
  k: string | null;
  at?: string;
  text: string;
  title?: string;
  act: string | null;
  onAct: () => void;
  /** A second action, as a link beside the first. */
  also?: { label: string; onClick: () => void };
  onDone?: () => void;
}) {
  const acts = (
    <>
      {act && (
        <button className={first ? "ui-button ui-button-primary" : "ui-link"} onClick={onAct}>
          {act}
        </button>
      )}
      {also && (
        <button className="ui-link" onClick={also.onClick}>
          {also.label}
        </button>
      )}
      {onDone && (
        <button className="ui-link" title="Done, or not yours: it leaves the lair" onClick={onDone}>
          Done
        </button>
      )}
    </>
  );
  return (
    <div className={`lair-need${first ? " first" : ""}`} title={title}>
      <span className="k">{k}</span>
      {!first && <span className="side">{acts}</span>}
      {at && <span className="when">{when(at)}</span>}
      <div className="t">{text}</div>
      {first && <div className="acts">{acts}</div>}
    </div>
  );
}

/** Runs on a ticket the user must answer: plans ready first, then asks. */
function routineNeeds(runs: RoutineRun[]): RoutineRun[] {
  const mine = runs.filter((r) => r.task_id && (r.state === "plan" || r.state === "asking"));
  return [...mine.filter((r) => r.state === "plan"), ...mine.filter((r) => r.state === "asking")];
}

/** "10:42" today, "Nov 14" before. */
function when(iso: string): string {
  const d = new Date(iso);
  return d.toDateString() === new Date().toDateString()
    ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString([], { month: "short", day: "numeric" });
}
