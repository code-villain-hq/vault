import { useState } from "react";
import { answers, type Card } from "../../lib/cards";
import { useLair } from "../../lib/henchman-lair";
import { useOrders } from "../../lib/henchman-orders";
import { useStore } from "../../store";
import { ErrorMessage } from "../ui";
import { AtWork } from "./AtWork";
import { OrdersDialog } from "./Orders";
import { useNeeds, type Act } from "./useNeeds";

/** Lines of "Done for you" shown before "N more". */
const SHOWN = 5;

/**
 * The lair (HEN-5): beside the Henchman, only what the user can do, what
 * the Henchman did for them, and what is at work now. Everything else is
 * in Work, one link away.
 */
export function LairColumn({
  answering,
  onAnswer,
}: {
  /** The cards are open beside it. */
  answering: boolean;
  /** Open the cards (HAND-4), at this one if named. */
  onAnswer: (id: string | null) => void;
}) {
  const tasks = useStore((s) => s.tasks);
  const select = useStore((s) => s.select);
  const setView = useStore((s) => s.setView);
  const lair = useLair((s) => s.lair);
  const standing = useOrders((s) =>
    s.orders ? s.orders.orders.length + s.orders.left_alone.length : 0,
  );
  const { list, word, text, acts, failure, dialogs } = useNeeds();
  const [orders, setOrders] = useState(false);
  const [more, setMore] = useState(false);
  const did = lair?.did ?? [];
  const count = list.length;
  const named = new Set(list.flatMap(tasksOf));
  const others = tasks.filter((t) => !named.has(t.id)).length;

  return (
    <aside className="lair" aria-label="The lair">
      <section>
        <h2 className="lair-h">
          Needs you {count > 0 && <span className="n">{count}</span>}
          {count > 0 && !answering && (
            <button className="ui-link lair-answer" onClick={() => onAnswer(null)}>
              Answer
            </button>
          )}
        </h2>
        {count === 0 && <div className="lair-calm">Nothing needs you.</div>}
        {list.map((card, i) => {
          // A question is answered on its card.
          const [act, ...also] =
            card.kind === "permission" || answers(card) !== null
              ? [{ label: "Answer", run: () => onAnswer(card.id) }, ...acts(card)]
              : acts(card);
          return (
            <NeedRow
              key={card.id}
              first={i === 0}
              k={card.key}
              at={card.at}
              word={word(card)}
              text={text(card)}
              title={card.title}
              act={act}
              also={also}
            />
          );
        })}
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
      {dialogs}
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
  word,
  text,
  title,
  act,
  also,
}: {
  first: boolean;
  k: string | null;
  at?: string;
  /** What it wants of you, before the text (HAND-3). */
  word: string | null;
  text: string;
  title?: string;
  act: Act;
  /** Its other actions, as links beside the first. */
  also: Act[];
}) {
  const acts = (
    <>
      <button
        className={first ? "ui-button ui-button-primary" : "ui-link"}
        title={act.title}
        onClick={act.run}
      >
        {act.label}
      </button>
      {also.map((a) => (
        <button key={a.label} className="ui-link" title={a.title} onClick={a.run}>
          {a.label}
        </button>
      ))}
    </>
  );
  return (
    <div className={`lair-need needs-you${first ? " first" : ""}`} title={title}>
      <span className="k">{k}</span>
      {!first && <span className="side">{acts}</span>}
      {at && <span className="when">{when(at)}</span>}
      <div className="t">
        {word && <span className="mode-word">{word} </span>}
        {text}
      </div>
      {first && <div className="acts">{acts}</div>}
    </div>
  );
}

/** The tasks a row already names, which "N others in Work" leaves out. */
function tasksOf(card: Card): string[] {
  switch (card.kind) {
    case "decision":
      return [card.decision.task.id];
    case "permission":
    case "wait":
      return card.wait.task ? [card.wait.task.id] : [];
    case "held":
      return [card.row.task_id];
    case "backlog":
      return card.rows.map((r) => r.task_id);
    default:
      return [];
  }
}

/** "10:42" today, "Nov 14" before. */
function when(iso: string): string {
  const d = new Date(iso);
  return d.toDateString() === new Date().toDateString()
    ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString([], { month: "short", day: "numeric" });
}
