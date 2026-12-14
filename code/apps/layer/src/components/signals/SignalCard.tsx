import { openUrl } from "@tauri-apps/plugin-opener";
import { useState, type MouseEvent } from "react";
import { api } from "../../lib/api";
import {
  countWords,
  frameWords,
  hotFrom,
  investigatePrompt,
  ownFrame,
  SOURCE_NAMES,
  sourceWords,
  squeeze,
  standingWords,
  startedWords,
} from "../../lib/signal-words";
import { useSignals } from "../../lib/signals";
import type { SignalProblem, SignalStack } from "../../lib/types-signals";
import { useStore } from "../../store";
import { ContextMenu, type MenuItem } from "../menu";

/** Bars a card's sparkline draws at most; the chart draws every bucket. */
const SPARK_BARS = 24;

export const RANGE_MS = { "1h": 3_600_000, "24h": 86_400_000, "7d": 604_800_000 } as const;
export const RANGE_LABEL = {
  "1h": "last hour",
  "24h": "last 24 hours",
  "7d": "last 7 days",
} as const;

/** Bars as tall as their share of the largest, the hot ones in the status colour. */
function Bars({ values, hot, height }: { values: number[]; hot: number | null; height: number }) {
  const top = Math.max(1, ...values);
  return values.map((v, i) => (
    <i
      // oxlint-disable-next-line react/no-array-index-key -- a range's buckets, in order
      key={i}
      className={`${hot !== null && i >= hot ? "hot" : ""}${v === 0 ? " zero" : ""}`}
      style={{ height: `${Math.max(1, Math.round((v / top) * height))}px` }}
    />
  ));
}

/**
 * One problem (SIG-7): its message and when it started, the facts under
 * it, then where it stands with what to do about it. Opening it shows the
 * chart and the newest lines, or for PostHog the newest stack trace (SIG-9).
 */
export function SignalCard({ p }: { p: SignalProblem }) {
  const range = useSignals((s) => s.range);
  const dismiss = useSignals((s) => s.dismiss);
  const agents = useStore((s) => s.agents);
  const fail = useStore((s) => s.fail);
  const select = useStore((s) => s.select);
  // The task its Investigate chat started, or one started on its ticket.
  const task = useStore(
    (s) =>
      s.tasks.find(
        (t) =>
          (p.chat !== null && t.chat === p.chat) ||
          (p.ticket !== null && t.issue_key === p.ticket.key),
      )?.id ?? null,
  );
  // The Investigate chat, while its pane is still there (SIG-10).
  const chat = useStore(
    (s) => (p.chat !== null ? s.panes.find((x) => x.cwd === p.chat)?.id : undefined) ?? null,
  );
  const [open, setOpen] = useState(false);
  // Lines for Loki, the stack for PostHog: one toggle shows either.
  const [shown, setShown] = useState(true);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const now = Date.now();
  const rangeMs = RANGE_MS[range];
  const started = startedWords(p, rangeMs, now);
  const standing = standingWords(p, now);
  const broken = sourceWords(p.source, p.sourceError, p.readAt);
  const evidence = p.source === "posthog" ? !!p.stack?.frames.length : p.lines.length > 0;
  const spark = squeeze(p.buckets, SPARK_BARS);

  async function investigate(agentId: string) {
    try {
      const pane = await api.signalInvestigate(
        p.id,
        agentId,
        investigatePrompt(p, RANGE_LABEL[range], now),
      );
      const s = useStore.getState();
      await s.refreshPanes();
      s.setView("chat");
      s.showPane(pane.id);
    } catch (e) {
      fail(e);
    }
  }

  function chooseAgent(e: MouseEvent<HTMLButtonElement>) {
    e.stopPropagation();
    const installed = agents.filter((a) => a.installed && a.terminal);
    const r = e.currentTarget.getBoundingClientRect();
    setMenu({
      x: r.left,
      y: r.bottom + 4,
      items: installed.length
        ? installed.map((a) => ({ label: a.name, onSelect: () => void investigate(a.id) }))
        : [{ label: "No agent is installed", onSelect: () => {}, disabled: true }],
    });
  }

  const stop = (e: MouseEvent) => e.stopPropagation();
  // The card folds on a click; what sits on it acts or is read instead,
  // including selecting a line. Its keys only fold it from the card itself.
  const boundary = { onClick: stop };

  return (
    <div
      className={`review-card sig-card${open ? " focused" : ""}`}
      data-signal={p.id}
      role="button"
      tabIndex={0}
      aria-expanded={open}
      onClick={() => setOpen((o) => !o)}
      onKeyDown={(e) => {
        if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          setOpen((o) => !o);
        }
      }}
    >
      <div className="head">
        <span className="title">{p.name}</span>
        <span className={`when${started.long ? " long" : ""}`}>{started.text}</span>
      </div>
      <div className="meta">
        <span className="repo">{p.repoName}</span>
        <span>{p.environment}</span>
        <span>{countWords(p)}</span>
        <span className="sig-spark" aria-hidden="true">
          <Bars values={spark} hot={hotFrom(p, spark.length, rangeMs, now)} height={14} />
        </span>
        <span className="spacer" />
        {p.link && (
          <button
            type="button"
            className="ui-link"
            onClick={(e) => {
              stop(e);
              void openUrl(p.link ?? "").catch(fail);
            }}
          >
            {p.source === "posthog" ? SOURCE_NAMES.posthog : "Grafana"} ↗
          </button>
        )}
      </div>
      {broken && <div className="sig-broken">{broken}</div>}
      <div className="review-state">
        <span className={`said${standing.tone ? ` ${standing.tone}` : ""}`}>{standing.text}</span>
        {p.ticket && (
          <span className="sig-ticket" {...boundary}>
            ·
            {p.ticket.url ? (
              <button
                type="button"
                className="ui-link sig-task"
                onClick={() => void openUrl(p.ticket?.url ?? "").catch(fail)}
              >
                {p.ticket.key} ↗
              </button>
            ) : (
              <span className="sig-task">{p.ticket.key}</span>
            )}
            filed
          </span>
        )}
        <span className="spacer" />
        {open && evidence && (
          <span className="review-toggles">
            <button
              type="button"
              className="ui-button review-toggle"
              aria-expanded={shown}
              onClick={(e) => {
                stop(e);
                setShown((l) => !l);
              }}
            >
              {p.source === "posthog" ? "Stack" : "Logs"}
            </button>
          </span>
        )}
        <span className="sig-actions" {...boundary}>
          {p.state === "dismissed" ? (
            <button
              type="button"
              className="ui-button"
              onClick={() => void dismiss(p.id, false).catch(fail)}
            >
              Restore
            </button>
          ) : (
            <button
              type="button"
              className="ui-button sig-quiet"
              onClick={() => void dismiss(p.id, true).catch(fail)}
            >
              Dismiss
            </button>
          )}
          {task ? (
            <button type="button" className="ui-button" onClick={() => select(task)}>
              Open task
            </button>
          ) : chat ? (
            <button
              type="button"
              className="ui-button"
              onClick={() => {
                const s = useStore.getState();
                s.setView("chat");
                s.showPane(chat);
              }}
            >
              Open chat
            </button>
          ) : (
            <button type="button" className="ui-button" onClick={chooseAgent}>
              Investigate ▾
            </button>
          )}
        </span>
      </div>
      {open && (
        <div className="sig-detail" {...boundary}>
          <Chart p={p} rangeMs={rangeMs} now={now} />
          {shown && p.source === "posthog" && p.stack && <Stack stack={p.stack} />}
          {shown && p.source !== "posthog" && p.lines.length > 0 && (
            <pre className="sig-lines">
              {p.lines.map((l) => (
                <span key={`${l.time}:${l.line}`}>
                  <span className="at">{new Date(l.time).toLocaleTimeString("en-GB")}</span>
                  {l.line}
                  {"\n"}
                </span>
              ))}
            </pre>
          )}
        </div>
      )}
      {menu && (
        // React's events bubble out of a portal, so a pick would also fold the card.
        <span {...boundary}>
          <ContextMenu {...menu} onClose={() => setMenu(null)} />
        </span>
      )}
    </div>
  );
}

/**
 * The newest exception's stack (SIG-9), innermost first, the first frame in
 * the service's own code picked out: that is where to look.
 */
function Stack({ stack }: { stack: SignalStack }) {
  const own = ownFrame(stack.frames);
  return (
    <div className="sig-stack">
      {(stack.kind || stack.message) && (
        <div className="sig-exception">
          {stack.kind && <b>{stack.kind}</b>}
          {stack.kind && stack.message && ": "}
          {stack.message}
        </div>
      )}
      <pre className="sig-lines">
        {stack.frames.map((f, i) => (
          <span
            // oxlint-disable-next-line react/no-array-index-key -- a stack's frames, in order; one function can repeat
            key={i}
            className={i === own ? "own" : f.inApp ? undefined : "lib"}
          >
            {frameWords(f)}
            {"\n"}
          </span>
        ))}
      </pre>
    </div>
  );
}

/** How often it happened over the range, with the repository's releases marked (SIG-9). */
function Chart({ p, rangeMs, now }: { p: SignalProblem; rangeMs: number; now: number }) {
  const from = now - rangeMs;
  const half = rangeMs >= 86_400_000 * 2 ? "3½d" : rangeMs > 3_600_000 ? "12h" : "30m";
  return (
    <div className="sig-chart">
      <div className="bars">
        <Bars values={p.buckets} hot={hotFrom(p, p.buckets.length, rangeMs, now)} height={56} />
        {p.releases.map((r) => (
          <span
            key={r.tag}
            className="release"
            style={{ left: `${Math.min(100, Math.max(0, ((r.at - from) / rangeMs) * 100))}%` }}
            title={new Date(r.at).toLocaleString("en-GB")}
          >
            <span>{r.tag}</span>
          </span>
        ))}
      </div>
      <div className="axis">
        <span>
          {rangeMs <= 3_600_000 ? "1h ago" : rangeMs <= 86_400_000 ? "24h ago" : "7d ago"}
        </span>
        <span>{half}</span>
        <span>now</span>
      </div>
    </div>
  );
}
