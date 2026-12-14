import { useState, type ReactNode } from "react";
import { readOneOf, write } from "../../lib/persist";
import { SOURCE_NAMES, sourceWords } from "../../lib/signal-words";
import { hasTicket, NEEDS_A_LOOK, needsALook, useSignals } from "../../lib/signals";
import { ago } from "../../lib/time";
import {
  SIGNAL_RANGES,
  type SignalProblem,
  type SignalsView as View,
} from "../../lib/types-signals";
import { useStore } from "../../store";
import { ChevronIcon } from "../icons";
import { ContextMenu, type MenuItem } from "../menu";
import { BusyLabel } from "../ui";
import { RANGE_LABEL, SignalCard } from "./SignalCard";
import "./signals.css";

const TABS = ["look", "ticket", "known", "dismissed"] as const;
type Tab = (typeof TABS)[number];
const GROUPS = ["state", "repo", "source"] as const;
type Group = (typeof GROUPS)[number];

/**
 * Signals (§31): what is going wrong in the services your repositories
 * run, as a triage list. Needs a look by where each problem stands, Known
 * and Dismissed as their own tabs (SIG-6).
 */
export function SignalsView() {
  const view = useSignals((s) => s.view);
  const range = useSignals((s) => s.range);
  const setRange = useSignals((s) => s.setRange);
  const refresh = useSignals((s) => s.refresh);
  const refreshing = useSignals((s) => s.refreshing);
  const error = useSignals((s) => s.error);
  const [tab, setTabState] = useState<Tab>("look");
  const [group, setGroupState] = useState<Group>(() => readOneOf("signalsGroup", GROUPS, "state"));
  const [shut, setShut] = useState<Record<string, boolean>>({});
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const setGroup = (g: Group) => {
    setGroupState(g);
    write("signalsGroup", g);
  };

  // No spinner while the first read comes (WIN-4): nothing, then the view.
  if (!view) return error ? <Empty title="Signals can't be read">{error}</Empty> : null;
  const empty = whyEmpty(view);
  if (empty) return empty;

  const look = view.problems.filter(needsALook);
  const ticketed = view.problems.filter(hasTicket);
  const known = view.problems.filter((p) => p.state === "known" && !hasTicket(p));
  const dismissed = view.problems.filter((p) => p.state === "dismissed");
  const shown =
    tab === "look" ? look : tab === "ticket" ? ticketed : tab === "known" ? known : dismissed;
  const sections: { id: string; heading: string; problems: SignalProblem[] }[] =
    group === "repo"
      ? [...new Set(shown.map((p) => p.repoName))].sort().map((name) => ({
          id: `repo:${name}`,
          heading: name,
          problems: shown.filter((p) => p.repoName === name),
        }))
      : group === "source"
        ? (["posthog", "loki"] as const)
            .map((kind) => ({
              id: `source:${kind}`,
              heading: SOURCE_NAMES[kind],
              problems: shown.filter((p) => p.source === kind),
            }))
            .filter((s) => s.problems.length > 0)
        : tab === "look"
          ? NEEDS_A_LOOK.map((n) => ({
              id: n.state,
              heading: n.heading,
              problems: look.filter((p) => p.state === n.state),
            })).filter((s) => s.problems.length > 0)
          : [{ id: tab, heading: "", problems: shown }];
  const broken = view.sources.filter((s) => s.error);

  return (
    <div className="wide">
      <div className="wide-head">
        <h2>Signals</h2>
        <span className="sub">Group</span>
        <span className="ui-segmented" role="group" aria-label="Group by">
          {(
            [
              ["state", "Where it stands"],
              ["repo", "Repository"],
              ["source", "Source"],
            ] as const
          ).map(([g, label]) => (
            <button
              key={g}
              type="button"
              className="ui-segment"
              aria-pressed={group === g}
              onClick={() => setGroup(g)}
            >
              {label}
            </button>
          ))}
        </span>
        <span className="sub">Over</span>
        <button
          type="button"
          className="ui-button"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            setMenu({
              x: r.left,
              y: r.bottom + 4,
              items: SIGNAL_RANGES.map((o) => ({
                label: `${o === range ? "✓ " : ""}${capital(RANGE_LABEL[o])}`,
                onSelect: () => setRange(o),
              })),
            });
          }}
        >
          {capital(RANGE_LABEL[range])} ▾
        </button>
        <div className="spacer" />
        <button type="button" className="ui-button" onClick={() => void refresh()}>
          <BusyLabel busy={refreshing} idle="Refresh" working="Reading…" />
        </button>
      </div>

      <div className="ui-tabs sub-tabs" role="tablist">
        {(
          [
            ["look", "Needs a look", look.length],
            ["ticket", "Has ticket", ticketed.length],
            ["known", "Known", known.length],
            ["dismissed", "Dismissed", dismissed.length],
          ] as const
        ).map(([t, label, n]) => (
          <button
            key={t}
            type="button"
            className="ui-tab"
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTabState(t)}
          >
            {label}
            {n > 0 && <span className="ui-tab-count">{n}</span>}
          </button>
        ))}
      </div>

      {error && <p className="review-note warn">{error}</p>}
      {broken.map((s) => (
        <p key={`${s.repo}:${s.environment}`} className="review-note warn">
          {s.repoName} · {s.environment}: {sourceWords(s.kind, s.error, s.readAt)}
        </p>
      ))}
      {view.sources.some((s) => s.more) && (
        <p className="review-note">
          Some sources had more lines than one read takes, so their counts are “at least”.
        </p>
      )}

      {shown.length === 0 ? (
        <Quiet view={view} tab={tab} />
      ) : (
        sections.map((s) =>
          s.heading ? (
            <section key={s.id} className="review-list">
              <button
                type="button"
                className="review-list-head"
                onClick={() => setShut((c) => ({ ...c, [s.id]: !c[s.id] }))}
              >
                <span className={`chev${shut[s.id] ? "" : " open"}`}>
                  <ChevronIcon />
                </span>
                <span className="title">{s.heading}</span>
                <span className="count">{s.problems.length}</span>
              </button>
              {!shut[s.id] && (
                <div className="review-list-body">
                  {s.problems.map((p) => (
                    <SignalCard key={p.id} p={p} />
                  ))}
                </div>
              )}
            </section>
          ) : (
            <div key={s.id} className="review-list-body">
              {s.problems.map((p) => (
                <SignalCard key={p.id} p={p} />
              ))}
            </div>
          ),
        )
      )}
      {menu && <ContextMenu {...menu} onClose={() => setMenu(null)} />}
    </div>
  );
}

const capital = (s: string) => s[0].toUpperCase() + s.slice(1);

function Empty({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="empty">
      <h2>{title}</h2>
      {children}
    </div>
  );
}

/** Why the view has nothing to list, before it lists anything (SIG-14). */
function whyEmpty(view: View) {
  const s = useStore.getState();
  if (!view.connected)
    return (
      <Empty title="No logs connected">
        <p>Connect Grafana or PostHog to see the errors your repositories' services log.</p>
        <button
          type="button"
          className="ui-button ui-button-primary"
          onClick={() => s.toggleSettings(true, "observability")}
        >
          Open Settings → Logs
        </button>
      </Empty>
    );
  if (view.sources.length === 0)
    return (
      <Empty title="No repository says where its problems are">
        <p>
          Give each repository a Loki stream selector or a PostHog project per environment in Repos
          {view.unset.length > 0 && <>: {view.unset.join(", ")}</>}.
        </p>
        <button
          type="button"
          className="ui-button ui-button-primary"
          onClick={() => s.setView("repos")}
        >
          Open Repos
        </button>
      </Empty>
    );
  return null;
}

/** An empty tab: all quiet, and when each source was last read (SIG-14). */
function Quiet({ view, tab }: { view: View; tab: Tab }) {
  if (tab !== "look")
    return (
      <p className="review-note">
        {tab === "ticket"
          ? "No problem has a ticket yet."
          : tab === "known"
            ? "Nothing else in this range."
            : "Nothing is dismissed."}
      </p>
    );
  return (
    <div className="sig-quiet-note">
      <p className="review-note">Nothing needs a look.</p>
      {view.sources.map((s) => (
        <p key={`${s.repo}:${s.environment}`} className="review-note">
          {s.repoName} · {s.environment}: {s.readAt ? `read ${ago(s.readAt)}` : "not read yet"}
        </p>
      ))}
      {view.unset.length > 0 && (
        <p className="review-note">Not watched, no source set in Repos: {view.unset.join(", ")}.</p>
      )}
    </div>
  );
}
