import type { ReactNode } from "react";
import type { AgentAnswer } from "../../lib/types-review";
import { Ago } from "../Ago";
import type { Following, SentFixes } from "./sentFixes";

function plural(n: number, one: string, many = `${one}s`) {
  return `${n} ${n === 1 ? one : many}`;
}

/**
 * Who has the fixes and what it is doing (REVW-22), so the tab does not look
 * as it did before they were sent.
 */
export function SentLine({
  sent,
  name,
  following,
  since,
  stale,
  onOpen,
}: {
  sent: SentFixes;
  /** As the picker names it now: a new agent names its conversation later. */
  name: string;
  following: Following;
  since: string | undefined;
  /** It has committed already: the heading says Out of date. */
  stale: boolean;
  onOpen: (() => void) | null;
}) {
  const what = sent.ids.length === 1 ? "the fix" : `the ${sent.ids.length} fixes`;
  const at = (iso: string) => <Ago since={iso} />;
  let says: ReactNode;
  let open = "Open the agent";
  switch (following) {
    case "working":
      says = (
        <>
          is working on {what} · sent {at(new Date(sent.at).toISOString())}.
          {!stale && " When it commits, review again."}
        </>
      );
      break;
    case "asking":
      says = <>is asking you something about {what}.</>;
      break;
    case "answered":
      says = <>answered without a commit · {since ? at(since) : null}</>;
      open = "Read its answer";
      break;
    case "gone":
      says = <>stopped without a commit.</>;
      break;
  }
  return (
    <div className={`rv-sentline rv-sentline-${following}`}>
      <span className="rv-sentdot" />
      <span className="rv-sentsays">
        <b>{name}</b> {says}
      </span>
      {onOpen && (
        <button className="ui-button" onClick={onOpen}>
          {open}
        </button>
      )}
    </div>
  );
}

/**
 * What the agent answered on the tab (REVW-23), counted: "fixed 1 finding in
 * c91e4f2, disputes 1". It outlasts a restart, as the answers are kept with
 * the review.
 */
export function AnswerLine({
  answers,
  name,
  stale,
  onOpen,
}: {
  answers: AgentAnswer[];
  name: string;
  stale: boolean;
  onOpen: (() => void) | null;
}) {
  const fixed = answers.filter((a) => a.answer === "fixed");
  const disputed = answers.length - fixed.length;
  const commits = new Set(fixed.map((a) => a.commit));
  const parts: string[] = [];
  if (fixed.length > 0) {
    const one = commits.size === 1 ? ` in ${[...commits][0]}` : "";
    parts.push(`fixed ${plural(fixed.length, "finding")}${one}`);
  }
  if (disputed > 0)
    parts.push(
      fixed.length > 0 ? `disputes ${disputed}` : `disputes ${plural(disputed, "finding")}`,
    );
  if (fixed.length === 0 && !stale) parts.push("without a commit");
  const latest = Math.max(...answers.map((a) => a.at_ms));
  return (
    <div className={`rv-sentline rv-sentline-${disputed > 0 ? "answered" : "working"}`}>
      <span className="rv-sentdot" />
      <span className="rv-sentsays">
        <b>{name}</b> {parts.join(", ")} · <Ago since={new Date(latest).toISOString()} />
        {!stale && disputed > 0 && ". Review again to have its reasons checked."}
      </span>
      {onOpen && (
        <button className="ui-button" onClick={onOpen}>
          Open the agent
        </button>
      )}
    </div>
  );
}
