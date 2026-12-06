import { useState } from "react";
import { api } from "../lib/api";
import { useApprovals } from "../lib/approvals";
import { useStore } from "../store";
import { Modal } from "./ui";

/**
 * An agent wants to change something outside this Mac, and waits (MCP-10).
 * One question at a time; the rest queue behind it. Closing it is a no.
 */
export function AgentAsk() {
  const ask = useApprovals((s) => s.asks[0]);
  const [busy, setBusy] = useState(false);
  if (!ask) return null;

  async function answer(allow: boolean) {
    if (busy || !ask) return;
    setBusy(true);
    try {
      await api.approvalsAnswer(ask.id, allow);
    } catch (e) {
      // Already answered, or timed out: the next event drops it.
      useStore.getState().fail(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      key={ask.id}
      title={`${ask.who} wants to ${ask.what}`}
      onClose={() => void answer(false)}
      footer={
        <>
          {/* Deny takes the focus, so Enter never lets an agent through (WIN-3). */}
          <button
            className="ui-button"
            autoFocus
            disabled={busy}
            onClick={() => void answer(false)}
          >
            Deny
          </button>
          <button
            className="ui-button ui-button-primary"
            disabled={busy}
            onClick={() => void answer(true)}
          >
            {ask.once ? "Allow this once" : "Allow for this task"}
          </button>
        </>
      }
    >
      <div style={{ lineHeight: 1.6 }}>
        <p>
          {ask.once
            ? "Layer did not start it, so nothing remembers your answer."
            : `In ${ask.place}. Allow covers the rest of this task. Deny refuses this call, and it asks again next time.`}
        </p>
        <p className="muted">
          <code>{ask.detail}</code>
        </p>
      </div>
    </Modal>
  );
}
