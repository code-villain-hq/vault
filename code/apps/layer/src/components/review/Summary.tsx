import { Fragment, type ReactNode } from "react";
import { summaryParts } from "../../lib/review-summary";
import type { ReviewRecord } from "../../lib/types-review";
import { Flow } from "./Flow";

/** `code` in backticks, as the reviewer writes names. */
function withCode(text: string): ReactNode {
  // Split on a capture, the names land at the odd places; each piece is
  // keyed by where it starts in the text.
  let at = 0;
  return text.split(/`([^`]+)`/).map((piece, place) => {
    const key = `${at}`;
    at += piece.length + 1;
    return place % 2 ? <code key={key}>{piece}</code> : <Fragment key={key}>{piece}</Fragment>;
  });
}

/**
 * What the branch does (REVW-26), one row per repository: its name, a
 * sentence, a few points, and in warning ink what it carries that the
 * requirements do not ask for, and how it flows when the reviewer drew it
 * (REVW-27). How well it does it is the findings' to say.
 */
export function ReviewSummary({ record }: { record: ReviewRecord | null | undefined }) {
  const parts = summaryParts(record);
  if (parts.length === 0) return null;
  return (
    <div className="rv-sum">
      {parts.map((p) => (
        <div key={p.repo ?? p.did} className={p.repo ? "rv-sum-row" : "rv-sum-row rv-sum-one"}>
          {p.repo && <span className="rv-sum-repo">{p.repo}</span>}
          <div>
            <p>{withCode(p.did)}</p>
            {(p.points.length > 0 || p.unrelated) && (
              <ul>
                {p.points.map((point) => (
                  <li key={point}>{withCode(point)}</li>
                ))}
                {p.unrelated && (
                  <li className="rv-sum-also">Also carries: {withCode(p.unrelated)}</li>
                )}
              </ul>
            )}
            {p.diagram && (
              <div className="rv-sum-flow">
                <span className="rv-sum-flow-label">How it flows</span>
                <Flow source={p.diagram} />
              </div>
            )}
          </div>
        </div>
      ))}
    </div>
  );
}
