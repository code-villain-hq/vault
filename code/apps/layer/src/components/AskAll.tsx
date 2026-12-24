import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import type { AskAll as Status } from "../lib/types";
import { Confirm, ErrorMessage, useFailure } from "./ui";

/** "3 open agents and 53 closed ones". */
function whom({ open, closed }: Status): string {
  const agents = (n: number) => (n === 1 ? "agent" : "agents");
  if (closed === 0) return `${open} open ${agents(open)}`;
  if (open === 0) return `${closed} closed ${agents(closed)}`;
  return `${open} open ${agents(open)} and ${closed} closed ${closed === 1 ? "one" : "ones"}`;
}

/**
 * Asks every agent in a task that stopped without saying why what is next
 * (HAND-7). Shown while there are any, and while they are being asked.
 */
export function AskAll() {
  const [status, setStatus] = useState<Status | null>(null);
  const [asking, setAsking] = useState(false);
  const { error, clear, fail } = useFailure();

  useEffect(() => {
    const p = listen<Status>("ask-all", (e) => setStatus(e.payload));
    // Failed, the button comes with the next change.
    void api.askAllStatus().then(setStatus, () => {});
    return () => void p.then((off) => off());
  }, []);

  const stop = useCallback(() => {
    clear();
    api.askAllStop().then(setStatus, fail);
  }, [clear, fail]);

  if (!status) return null;
  const count = status.open + status.closed;
  if (!status.running && count === 0) return <ErrorMessage>{error}</ErrorMessage>;

  return (
    <>
      <ErrorMessage>{error}</ErrorMessage>
      {status.running ? (
        <>
          <span className="sub" role="status">
            Asking what's next: {status.left} left{status.why && `, ${status.why}`}
          </span>
          <button className="ui-button" onClick={stop}>
            Stop asking
          </button>
        </>
      ) : (
        <button
          className="ui-button"
          title="Agents in tasks that stopped without saying why"
          onClick={() => {
            clear();
            setAsking(true);
          }}
        >
          Ask what's next ({count})
        </button>
      )}
      {asking && (
        <Confirm
          title="Ask what's next?"
          danger={false}
          confirmLabel={`Ask ${count}`}
          busyLabel="Asking…"
          onCancel={() => setAsking(false)}
          onConfirm={async () => setStatus(await api.askAll())}
          body={
            <>
              This asks {whom(status)} that stopped without saying why. Each answer costs a turn.
              {status.closed > 0 &&
                " Closed ones are opened a few at a time, and closed again once they have answered."}{" "}
              What needs you comes under Needs you.
            </>
          }
        />
      )}
    </>
  );
}
