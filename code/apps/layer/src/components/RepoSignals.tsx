import { useEffect, useState } from "react";
import { api } from "../lib/api";
import type { PosthogProject, Project } from "../lib/types";
import type { SignalKind, SignalSource } from "../lib/types-signals";

/** What a folded source says: the selector, or the PostHog project and its filter. */
function sourceText(s: SignalSource, projects: PosthogProject[] | null): string {
  if ((s.kind ?? "loki") === "loki") return s.selector;
  const name = projects?.find((p) => p.id === s.project)?.name ?? `project ${s.project ?? "?"}`;
  return s.property ? `PostHog ${name}, ${s.property} = ${s.value ?? ""}` : `PostHog ${name}`;
}

/**
 * Where a repository's problems are, per environment (SIG-3): a Loki stream
 * selector, or a PostHog project with an optional property that tells the
 * environment apart. Saving checks each against Grafana's labels or the
 * key's projects first, so one that reads nothing is never kept.
 */
export function RepoSignals({
  p,
  loki,
  posthog,
  onSave,
}: {
  p: Project;
  /** Grafana is connected. */
  loki: boolean;
  posthog: boolean;
  onSave: (sources: SignalSource[]) => Promise<boolean>;
}) {
  const saved = p.signals ?? [];
  const [rows, setRows] = useState<SignalSource[] | null>(null);
  const [saving, setSaving] = useState(false);
  const [projects, setProjects] = useState<PosthogProject[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const usesPosthog = saved.some((s) => s.kind === "posthog");
  const editing = rows !== null;
  const fresh = (): SignalSource =>
    loki ? { environment: "", selector: "" } : { environment: "", kind: "posthog", selector: "" };
  const edit = (i: number, patch: Partial<SignalSource>) =>
    setRows((r) => (r ?? []).map((row, k) => (k === i ? { ...row, ...patch } : row)));

  // Asked of PostHog, not kept: only while editing, or to name the folded
  // sources' projects.
  useEffect(() => {
    if (!posthog || (!editing && !usesPosthog)) return;
    let live = true;
    api.posthogProjects().then(
      (ps) => live && (setProjects(ps), setUnread(null)),
      (e) => live && setUnread(String(e)),
    );
    return () => {
      live = false;
    };
  }, [posthog, editing, usesPosthog]);

  if (!rows)
    return (
      <div className="repo-sub repo-signals">
        <span className="muted">Signals</span>
        {saved.length === 0 ? (
          <span className="faint">no source</span>
        ) : (
          saved.map((s) => (
            <span key={s.environment} className="repo-signal" title={sourceText(s, projects)}>
              {s.environment} <code>{sourceText(s, projects)}</code>
            </span>
          ))
        )}
        <button
          type="button"
          className="ui-link"
          onClick={() =>
            setRows(saved.length ? saved : [{ ...fresh(), environment: "production" }])
          }
        >
          {saved.length ? "Edit" : "Set"}
        </button>
      </div>
    );

  return (
    <div className="repo-signals-edit">
      {rows.map((row, i) => {
        const kind = row.kind ?? "loki";
        return (
          // oxlint-disable-next-line react/no-array-index-key -- rows being typed have no ids yet, only their order
          <div key={i} className="repo-sub">
            <input
              className="ui-field repo-signal-env"
              aria-label="Environment"
              value={row.environment}
              placeholder="production"
              spellCheck={false}
              onChange={(e) => edit(i, { environment: e.target.value })}
            />
            {/* Offered only when both are connected, or a saved row is
                of one that no longer is. */}
            {(loki && posthog) || kind !== (loki ? "loki" : "posthog") ? (
              <select
                className="ui-field repo-signal-kind"
                aria-label="Source"
                value={kind}
                onChange={(e) => edit(i, { kind: e.target.value as SignalKind })}
              >
                <option value="loki">Loki</option>
                <option value="posthog">PostHog</option>
              </select>
            ) : null}
            {kind === "loki" ? (
              <input
                className="ui-field repo-signal-selector mono"
                aria-label="Loki stream selector"
                value={row.selector}
                placeholder='{app="api", env="production"}'
                spellCheck={false}
                onChange={(e) => edit(i, { selector: e.target.value })}
              />
            ) : (
              <>
                <select
                  className="ui-field repo-signal-selector"
                  aria-label="PostHog project"
                  value={row.project ?? ""}
                  onChange={(e) => edit(i, { project: e.target.value || null })}
                >
                  <option value="">{projects ? "Choose a project" : "Reading projects…"}</option>
                  {/* A saved project the key no longer lists stays choosable,
                      so the row says what it is; saving refuses it. */}
                  {row.project && !projects?.some((pr) => pr.id === row.project) && (
                    <option value={row.project}>project {row.project}</option>
                  )}
                  {projects?.map((pr) => (
                    <option key={pr.id} value={pr.id}>
                      {pr.name}
                    </option>
                  ))}
                </select>
                <input
                  className="ui-field repo-signal-prop mono"
                  aria-label="Event property"
                  title="An event property that tells this environment apart, if the project holds several"
                  value={row.property ?? ""}
                  placeholder="property"
                  spellCheck={false}
                  onChange={(e) => edit(i, { property: e.target.value || null })}
                />
                <input
                  className="ui-field repo-signal-prop mono"
                  aria-label="Property value"
                  value={row.value ?? ""}
                  placeholder="value"
                  spellCheck={false}
                  disabled={!row.property}
                  onChange={(e) => edit(i, { value: e.target.value || null })}
                />
              </>
            )}
            <button
              type="button"
              className="ui-link"
              onClick={() => setRows((r) => (r ?? []).filter((_, k) => k !== i))}
            >
              Remove
            </button>
          </div>
        );
      })}
      {unread && <div className="repo-sub ui-tint-warn">{unread}</div>}
      <div className="repo-sub">
        <button
          type="button"
          className="ui-link"
          onClick={() => setRows((r) => [...(r ?? []), fresh()])}
        >
          Add environment
        </button>
        <div className="spacer" />
        <button type="button" className="ui-button" onClick={() => setRows(null)}>
          Cancel
        </button>
        <button
          type="button"
          className="ui-button ui-button-primary"
          disabled={saving}
          onClick={async () => {
            setSaving(true);
            const ok = await onSave(rows);
            setSaving(false);
            if (ok) setRows(null);
          }}
        >
          {saving ? "Checking…" : "Save"}
        </button>
      </div>
    </div>
  );
}
