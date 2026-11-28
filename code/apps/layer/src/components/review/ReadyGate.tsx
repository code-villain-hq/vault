import { useEffect, useState } from "react";
import { reviewSays, useReviews } from "../../lib/reviews";
import { Confirm } from "../ui";

/**
 * Ready for review on a draft asks first while Layer's review is not clean
 * (REVW-17), saying what it says, and goes ahead on the user's word. A
 * clean review, or none to speak of, marks it ready at once.
 */
export function useReadyGate(taskId: string) {
  const review = useReviews((s) => s.byTask[taskId]);
  const load = useReviews((s) => s.load);
  const [pending, setPending] = useState<(() => Promise<void>) | null>(null);
  useEffect(() => {
    void load(taskId).catch(() => {});
  }, [taskId, load]);

  const look =
    review?.verdict === "look"
      ? "Layer's review found nothing that must be fixed, but some worth a look"
      : null;
  const says = reviewSays(review)?.text ?? look;

  function ask(go: () => Promise<void>) {
    if (says) setPending(() => go);
    else void go();
  }

  const dialog = pending && (
    <Confirm
      title="Mark it ready for review?"
      body={
        <p style={{ margin: 0 }}>
          {says ?? "Layer's review is clean now"}. The pull request's description says the same.
        </p>
      }
      confirmLabel="Ready anyway"
      danger={false}
      onConfirm={pending}
      onCancel={() => setPending(null)}
    />
  );
  return { ask, dialog };
}
