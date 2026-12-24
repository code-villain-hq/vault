import { useCallback, useEffect, useRef, useState } from "react";
import { useAnswering } from "../../lib/answering";
import { api, errMessage } from "../../lib/api";
import { answers, onScreen, shortcut, type Card } from "../../lib/cards";
import { paneName } from "../../lib/derive";
import { useLair } from "../../lib/henchman-lair";
import type { PaneInfo } from "../../lib/types";
import type { AcpChoice } from "../../lib/types-acp";
import { useStore } from "../../store";
import { Ago } from "../Ago";
import { ErrorMessage } from "../ui";
import { useNeeds } from "./useNeeds";

/** A key or a click made twice must not answer the card that has just come up. */
const SETTLE_MS = 400;

/**
 * What needs the user, one at a time (HAND-4), in place of the Henchman's
 * conversation: the same list as the lair's Needs you beside it.
 */
export function CardsView({ onClose }: { onClose: () => void }) {
  const { list, word, text, acts, open, failure, dialogs } = useNeeds();
  const refreshPanes = useStore((s) => s.refreshPanes);
  const setLair = useLair((s) => s.set);
  const refreshWaiting = useStore((s) => s.refreshWaiting);
  const {
    shown,
    skipped,
    typed,
    sent,
    show,
    skip: toBack,
    type,
    sending,
    taken,
    leave,
  } = useAnswering();
  // Why an answer was refused, on its own card; and said once above another,
  // which may be on screen by then.
  const [refusals, setRefusals] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<string | null>(null);
  const [last, setLast] = useState<Card | null>(null);

  const left = list.filter((c) => !sent.has(c.id));
  const { card, gone } = onScreen(left, { shown, last, skipped, sent });
  // Held from the moment it is drawn: an older question arriving would
  // otherwise take the place of one being answered.
  useEffect(() => {
    if (card && card.id !== shown) show(card.id);
  }, [card, shown, show]);
  if (card && card !== last) setLast(card);

  // A task is often named after its ticket, whose key is beside it already.
  const title = card?.title?.split("\n")[0] ?? "";
  const name =
    card?.key && title.startsWith(card.key) ? title.slice(card.key.length).trim() : title;

  // Its own words, after what it wants when an agent waits: "Allow: it asks…".
  const asks =
    card && [card.kind === "decision" ? null : word(card), text(card)].filter(Boolean).join(" ");

  const to = card ? answers(card) : null;
  const since = useRef(0);
  useEffect(() => {
    since.current = performance.now();
  }, [card?.id]);

  // Back from a task they opened here: what they say there from now on is not
  // about its card.
  useEffect(() => leave(null), [leave]);

  const skip = useCallback(
    (c: Card) => {
      setNotice(null);
      toBack(c.id);
    },
    [toBack],
  );

  // Its task opened from here: what the user says there answers the card.
  const visit = useCallback(
    (c: Card) => {
      const task = c.kind === "need" ? c.need.taskId : null;
      leave(c.kind === "need" && task ? { need: c.need.id, task } : null);
      open(c);
    },
    [leave, open],
  );

  const settle = useCallback(
    async (c: Card, send: () => Promise<unknown>) => {
      if (performance.now() - since.current < SETTLE_MS) return;
      setNotice(null);
      sending(c.id, true);
      try {
        await send();
        taken(c.id);
      } catch (e) {
        const why = errMessage(e);
        setRefusals((was) => ({ ...was, [c.id]: why }));
        setNotice(`${c.key ?? "It"}: ${why}`);
        // Back in the list, and next in it: not in place of the card on
        // screen, whose answer may be half typed.
        sending(c.id, false);
      }
      await Promise.all([refreshPanes(), refreshWaiting()]).catch(() => {});
    },
    [refreshPanes, refreshWaiting, sending, taken],
  );

  const answer = useCallback(
    (c: Card, words: string) => {
      if (!words.trim()) return;
      if (c.kind === "decision") {
        const { paneId, hand } = c.decision;
        void settle(c, () => api.answerDecision(paneId, hand.id, words));
      } else if (c.kind === "need") {
        void settle(c, async () => setLair(await api.answerNeed(c.need.id, words)));
      } else if (c.kind === "wait" && c.wait.pane && answers(c)) {
        const pane = c.wait.pane.id;
        void settle(c, () => api.tellAgent(pane, words));
      }
    },
    [settle, setLair],
  );

  useEffect(() => {
    if (!card) return;
    function onKey(e: KeyboardEvent) {
      if (!card || e.defaultPrevented || document.querySelector('[role="dialog"]')) return;
      const at = e.target instanceof HTMLElement ? e.target : null;
      const typing = !!at?.closest("input, textarea, select, [contenteditable]");
      const options = card.kind === "decision" && !gone ? card.decision.hand.options : [];
      const mod = e.metaKey || e.ctrlKey || e.altKey;
      const does = shortcut({ key: e.key, typing, mod }, options.length);
      if (does === null || e.repeat) return;
      e.preventDefault();
      if (does === "close") onClose();
      else if (performance.now() - since.current < SETTLE_MS) return;
      else if (does === "skip") skip(card);
      else if (does === "open") visit(card);
      else answer(card, options[does.pick].label);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [card, gone, answer, visit, skip, onClose]);

  return (
    <div className="cards">
      <div className="cards-head">
        <button className="ui-link" title="Back to the conversation (Esc)" onClick={onClose}>
          Close
        </button>
        {card && !gone && (
          <span className="muted">
            {left.indexOf(card) + 1} of {left.length}
          </span>
        )}
      </div>
      <ErrorMessage>{failure.error ?? (card && refusals[card.id] ? null : notice)}</ErrorMessage>
      {!card && <p className="cards-none">Nothing needs you.</p>}
      {card && (
        <article className="card-one" key={card.id} aria-label={card.key ?? undefined}>
          <header>
            <span className="k">{card.key}</span>
            {name && <span className="name">{name}</span>}
          </header>
          {card.at && (
            <div className="who">
              {card.kind === "decision" && `${card.decision.who} asks · `}
              {card.kind === "need" && "The Henchman asks · "}
              {card.kind === "wait" && card.wait.pane && `${paneName(card.wait.pane)} stopped · `}
              <Ago since={card.at} />
            </div>
          )}
          <ErrorMessage>
            {gone
              ? "It has moved on since it asked. Nothing was sent."
              : (refusals[card.id] ?? null)}
          </ErrorMessage>
          {card.kind === "permission" && !gone ? (
            <Permission pane={card.pane} settle={(send) => settle(card, send)} />
          ) : (
            <p className="ask">{asks}</p>
          )}
          {card.kind === "decision" && (
            <Decide card={card} gone={gone} onAnswer={(words) => answer(card, words)} />
          )}
          {card.kind === "wait" && card.wait.pane && to && <LastSaid pane={card.wait.pane} />}
          {to && (
            <Reply
              to={to}
              gone={gone}
              typed={typed[card.id] ?? ""}
              onType={(words) => type(card.id, words)}
              onAnswer={(words) => answer(card, words)}
            />
          )}
          <footer>
            {!to &&
              card.kind !== "permission" &&
              acts(card).map((a, i) => (
                <button
                  key={a.label}
                  className={i === 0 ? "ui-button ui-button-primary" : "ui-button"}
                  title={a.title}
                  onClick={a.run}
                >
                  {a.label}
                </button>
              ))}
            <button
              className="ui-link"
              title="To the back of the list (S)"
              onClick={() => skip(card)}
            >
              Skip
            </button>
            {card.kind === "need" && !gone && (
              <button
                className="ui-link"
                title="Already done, or not yours: nothing is sent"
                onClick={() =>
                  void settle(card, async () => setLair(await api.henchmanNeedDone(card.need.id)))
                }
              >
                Nothing to answer
              </button>
            )}
            {(to || card.kind === "permission") && !(card.kind === "need" && !card.need.taskId) && (
              <button className="ui-link" title="Open it in Work (O)" onClick={() => visit(card)}>
                {card.key === "Chat" ? "Open chat" : "Open task"}
              </button>
            )}
          </footer>
        </article>
      )}
      {dialogs}
    </div>
  );
}

function Decide({
  card,
  gone,
  onAnswer,
}: {
  card: Extract<Card, { kind: "decision" }>;
  gone: boolean;
  onAnswer: (words: string) => void;
}) {
  const { background, options, suggested, why } = card.decision.hand;
  return (
    <>
      {background && <p className="background">{background}</p>}
      {options.length > 0 && (
        <div className="options">
          {options.map((o, i) => (
            <button
              key={o.label}
              className="option"
              disabled={gone}
              onClick={() => onAnswer(o.label)}
            >
              <kbd>{i + 1}</kbd>
              <span className="label">
                {o.label}
                {o.detail && <span className="detail">{o.detail}</span>}
                {suggested === i && (
                  <span className="detail suggested">Suggested{why ? `: ${why}` : ""}</span>
                )}
              </span>
            </button>
          ))}
        </div>
      )}
    </>
  );
}

/** What an agent that stopped last said: what the answer is to (HAND-6). */
function LastSaid({ pane }: { pane: PaneInfo }) {
  const [said, setSaid] = useState("");
  useEffect(() => {
    let on = true;
    void api
      .agentSaid(pane.id)
      .then((words) => on && setSaid(words))
      .catch(() => {});
    return () => void (on = false);
  }, [pane.id]);
  if (!said) return null;
  return <p className={`background said${pane.acp ? "" : " term"}`}>{said}</p>;
}

/** An answer in words, to the agent that asks or to the Henchman (HAND-6). */
function Reply({
  to,
  gone,
  typed,
  onType,
  onAnswer,
}: {
  to: "agent" | "henchman";
  /** It moved on: what was typed is still there to read and copy. */
  gone: boolean;
  typed: string;
  onType: (words: string) => void;
  onAnswer: (words: string) => void;
}) {
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        onAnswer(typed);
      }}
    >
      <input
        className="ui-input"
        aria-label="Your answer"
        placeholder={to === "henchman" ? "Answer the Henchman…" : "Answer its agent…"}
        value={typed}
        readOnly={gone}
        onChange={(e) => onType(e.target.value)}
      />
      <button className="ui-button" disabled={gone || !typed.trim()}>
        Send
      </button>
    </form>
  );
}

/**
 * An agent's own permission question, with its own options (ACP-5). Clicked,
 * never picked with a key: what it allows is run at once.
 */
function Permission({
  pane,
  settle,
}: {
  pane: PaneInfo;
  settle: (send: () => Promise<unknown>) => Promise<void>;
}) {
  const [asks, setAsks] = useState<{ index: number; title: string; options: AcpChoice[] } | null>(
    null,
  );
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    let gone = false;
    api
      .acpView(pane.id, null)
      .then((v) => {
        const open = v.entries.filter((e) => e.kind === "question" && !e.answer).pop();
        if (gone) return;
        if (open?.kind === "question") setAsks(open);
        else setFailed("It is no longer asking.");
      })
      .catch((e: unknown) => {
        if (!gone) setFailed(errMessage(e));
      })
      // Read, not left on screen: its next turn is news again.
      .finally(() => void api.ptyDetach(pane.id).catch(() => {}));
    return () => {
      gone = true;
    };
  }, [pane.id]);
  if (failed) return <ErrorMessage>{failed}</ErrorMessage>;
  if (!asks) return <p className="muted">Reading what it asks…</p>;
  return (
    <>
      <p className="ask">{asks.title}</p>
      <div className="options">
        {asks.options.map((o) => (
          <button
            key={o.id}
            className="option"
            onClick={() => void settle(() => api.acpAnswer(pane.id, asks.index, o.id))}
          >
            <span className="label">{o.name}</span>
          </button>
        ))}
      </div>
    </>
  );
}
