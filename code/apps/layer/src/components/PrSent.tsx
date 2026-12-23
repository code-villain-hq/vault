import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import type { FeedbackSent, LastSent } from "../lib/types";
import { Ago } from "./Ago";

/** What was last sent to an agent about one pull request, and when (NEWS-6). */
export function PrSent({
  taskId,
  checkoutId,
  number,
}: {
  taskId: string;
  checkoutId: string;
  number: number;
}) {
  const [last, setLast] = useState<LastSent>();
  useEffect(() => {
    let stop = false;
    // A record beside the button, not worth an error of its own.
    const load = () =>
      void api
        .lastFeedbackSent(taskId)
        .then((all) => !stop && setLast(all[checkoutId]))
        .catch(() => {});
    load();
    const p = listen<FeedbackSent>("prs:sent", (e) => e.payload.task_id === taskId && load());
    return () => {
      stop = true;
      void p.then((un) => un());
    };
  }, [taskId, checkoutId]);

  // Another pull request on the same branch starts afresh.
  if (last?.number !== number) return null;
  return (
    <div className="muted" style={{ marginTop: 6 }}>
      Sent to {last.agent} <Ago since={last.at} />: {last.what}
    </div>
  );
}
