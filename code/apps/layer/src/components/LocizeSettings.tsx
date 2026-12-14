import { useState } from "react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { ChangeRow, ConnectRow, IN_KEYCHAIN, useFold, Yours } from "./SharedSettings";
import { ErrorMessage, Field, useFailure } from "./ui";

/**
 * Locize, for the translation tools agents use (LOC-1). Kept on this Mac
 * only, like PostHog: the project and the key are yours, so the card has no
 * Theirs half.
 */
export function LocizeSource() {
  const settings = useStore((s) => s.settings);
  const refreshSettings = useStore((s) => s.refreshSettings);
  const unlink = useFailure();
  const connecting = useFailure();
  const connected = settings?.locize_connected ?? false;
  const saved = settings?.locize;
  const [project, setProject] = useState(saved?.project_id ?? "");
  const [version, setVersion] = useState(saved?.version ?? "latest");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [languages, setLanguages] = useState<number | null>(null);
  const { folded, change, fold } = useFold(connected);

  function cancel() {
    setProject(saved?.project_id ?? "");
    setVersion(saved?.version ?? "latest");
    setKey("");
    connecting.clear();
    fold();
  }

  async function connect() {
    setBusy(true);
    connecting.clear();
    try {
      setLanguages(await api.locizeConnect(project.trim(), version.trim(), key.trim()));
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
      await api.disconnect("locize");
      setLanguages(null);
      await refreshSettings();
    } catch (e) {
      unlink.fail(e);
    }
  }

  return (
    <div className="card" style={{ marginBottom: 14 }}>
      <h3>Locize</h3>
      {connected && (
        <div className="row" style={{ marginBottom: 14 }}>
          <span className="ui-status">connected</span>
          <span className="muted">
            {saved?.project_id}
            {languages !== null && ` · ${languages} language${languages === 1 ? "" : "s"}`}
          </span>
          <div className="spacer" />
          <button className="ui-button ui-button-danger" onClick={() => void disconnect()}>
            Disconnect
          </button>
        </div>
      )}
      <ErrorMessage>{unlink.error}</ErrorMessage>
      <p className="muted" style={{ marginTop: 0 }}>
        Agents read this project's translations, and change and publish them when you agree. They
        never see the key.
      </p>
      <Yours
        rows={[
          ["Project", saved?.project_id ?? null],
          ["Version", saved?.version ?? null],
          ["API key", IN_KEYCHAIN],
        ]}
        folded={folded}
      >
        <Field label="Project id" hint="Project settings → the id under the project's name.">
          <input
            className="ui-field"
            value={project}
            onChange={(e) => setProject(e.target.value)}
            placeholder="00000000-0000-0000-0000-000000000000"
          />
        </Field>
        <Field label="Version" hint="Which version tools use when they name none.">
          <input
            className="ui-field"
            value={version}
            onChange={(e) => setVersion(e.target.value)}
            placeholder="latest"
          />
        </Field>
        <Field
          label="API key"
          hint="Project settings → API Keys. It needs to read, write and publish. Stored in your keychain."
        >
          <input
            className="ui-field"
            type="password"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={connected ? "•••••••• (leave blank to keep)" : "API key"}
          />
        </Field>
      </Yours>
      {folded ? (
        <ChangeRow note="The project or the key: they are tried together." onClick={change} />
      ) : (
        <ConnectRow
          connected={connected}
          busy={busy}
          disabled={!project.trim() || (!key.trim() && !connected)}
          onConnect={() => void connect()}
          onCancel={cancel}
        />
      )}
      <ErrorMessage>{connecting.error}</ErrorMessage>
    </div>
  );
}
