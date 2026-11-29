import { useState } from "react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { ChangeRow, ConnectRow, IN_KEYCHAIN, useFold, Yours } from "./SharedSettings";
import { ErrorMessage, Field, useFailure } from "./ui";

const US = "https://us.posthog.com";
const EU = "https://eu.posthog.com";

/** Which of the three a saved host is. */
function region(host: string | undefined): "us" | "eu" | "self" {
  if (!host || host === US) return "us";
  return host === EU ? "eu" : "self";
}

/**
 * PostHog's error tracking, for Signals (SIG-2). Kept on this Mac only: the
 * host and the key are yours, not the workspace's, so the card has no
 * Theirs half.
 */
export function PosthogSource() {
  const settings = useStore((s) => s.settings);
  const refreshSettings = useStore((s) => s.refreshSettings);
  const unlink = useFailure();
  const connecting = useFailure();
  const connected = settings?.posthog_connected ?? false;
  const saved = settings?.posthog?.host;
  const [where, setWhere] = useState(region(saved));
  const [own, setOwn] = useState(where === "self" ? (saved ?? "") : "");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [projects, setProjects] = useState<number | null>(null);
  const { folded, change, fold } = useFold(connected);
  const host = where === "us" ? US : where === "eu" ? EU : own.trim();

  function cancel() {
    setWhere(region(saved));
    setOwn(region(saved) === "self" ? (saved ?? "") : "");
    setKey("");
    connecting.clear();
    fold();
  }

  async function connect() {
    setBusy(true);
    connecting.clear();
    try {
      setProjects(await api.posthogConnect(host, key.trim()));
      setKey("");
      await refreshSettings();
      fold();
    } catch (e) {
      connecting.fail(e);
    } finally {
      setBusy(false);
    }
  }

  async function disconnect() {
    unlink.clear();
    try {
      await api.disconnect("posthog");
      setProjects(null);
      await refreshSettings();
    } catch (e) {
      unlink.fail(e);
    }
  }

  return (
    <div className="card" style={{ marginBottom: 14 }}>
      <h3>PostHog</h3>
      {connected && (
        <div className="row" style={{ marginBottom: 14 }}>
          <span className="ui-status">connected</span>
          <span className="muted">
            {saved}
            {projects !== null && ` · ${projects} project${projects === 1 ? "" : "s"}`}
          </span>
          <div className="spacer" />
          <button className="ui-button ui-button-danger" onClick={() => void disconnect()}>
            Disconnect
          </button>
        </div>
      )}
      <ErrorMessage>{unlink.error}</ErrorMessage>
      <p className="muted" style={{ marginTop: 0 }}>
        Errors from PostHog's error tracking, as problems in Signals. Each repository says which
        project is its own in Repos.
      </p>
      <Yours
        rows={[
          ["PostHog", saved ?? null],
          ["Personal API key", IN_KEYCHAIN],
        ]}
        folded={folded}
      >
        <Field label="PostHog" hint="Where you open PostHog.">
          <select
            className="ui-field"
            value={where}
            onChange={(e) => setWhere(e.target.value as "us" | "eu" | "self")}
          >
            <option value="us">PostHog Cloud US (us.posthog.com)</option>
            <option value="eu">PostHog Cloud EU (eu.posthog.com)</option>
            <option value="self">Self-hosted</option>
          </select>
        </Field>
        {where === "self" && (
          <Field label="Address" hint="https only: the key is sent to it.">
            <input
              className="ui-field"
              value={own}
              onChange={(e) => setOwn(e.target.value)}
              placeholder="https://posthog.acme.com"
            />
          </Field>
        )}
        <Field
          label="Personal API key"
          hint="Account settings → Personal API keys, with the scopes error_tracking:read, query:read and project:read. Stored in your keychain."
        >
          <input
            className="ui-field"
            type="password"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={connected ? "•••••••• (leave blank to keep)" : "phx_…"}
          />
        </Field>
      </Yours>
      {folded ? (
        <ChangeRow note="The address or the key: they are tried together." onClick={change} />
      ) : (
        <ConnectRow
          connected={connected}
          busy={busy}
          disabled={!host || (!key.trim() && !connected)}
          onConnect={() => void connect()}
          onCancel={cancel}
        />
      )}
      <ErrorMessage>{connecting.error}</ErrorMessage>
    </div>
  );
}
