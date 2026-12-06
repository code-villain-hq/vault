import { useState, type ReactNode } from "react";
import type { AgentAnswer, ReviewFinding as Finding } from "../../lib/types-review";
import { Ago } from "../Ago";
import { awaiting } from "./sentFixes";
import "./thread.css";

/** Who says a line of a finding's thread, and the ink of its dot. */
type Who = "reviewer" | "verifier" | "you" | "agent";

interface Said {
  who: Who;
  /** The step it stands for on the step line. */
  step: string;
  /** A word for how it went: the dot's ink. */
  tone: "accent" | "ok" | "warn" | "muted";
  /** For the order: when it was said; the reviewer's and verifier's come first. */
  at: number;
  body: ReactNode;
}

const NAME: Record<Who, string> = {
  reviewer: "Reviewer",
  verifier: "Verifier",
  you: "You",
  agent: "Agent",
};

function when(ms: number) {
  return <Ago since={new Date(ms).toISOString()} />;
}

/** What the verifier made of it (REVW-6, REVW-19), as it would say it. */
function Verifier({ f }: { f: Finding }) {
  const [why, setWhy] = useState(false);
  const tier =
    f.tier === "must_fix" ? "must fix" : f.tier === "should_fix" ? "worth a look" : "could fix";
  switch (f.check) {
    case "confirmed":
      // Kept against an agent's dispute (REVW-23): its reason answers the agent's.
      if (f.disputed_before) {
        return (
          <>
            <p className="rv-th-head">Still holds, against the agent's answer: {tier}.</p>
            {f.check_note && <p className="rv-read">{f.check_note}</p>}
          </>
        );
      }
      return (
        <>
          <p className="rv-th-head">
            Agrees: {tier}.
            {f.check_note && (
              <>
                {" "}
                <button
                  type="button"
                  className="rv-kept-why"
                  aria-expanded={why}
                  onClick={() => setWhy((w) => !w)}
                >
                  {why ? "Hide why" : "Why"}
                </button>
              </>
            )}
          </p>
          {why && <p className="rv-read">{f.check_note}</p>}
        </>
      );
    case "disputed":
      return (
        <>
          <p className="rv-th-head">Doubts it, so it doesn't block.</p>
          {f.check_note && <p className="rv-read">{f.check_note}</p>}
        </>
      );
    default:
      return <p className="rv-th-head">Didn't answer, so it doesn't block.</p>;
  }
}

/** What an agent answered (REVW-23). */
function Answered({ a, name }: { a: AgentAnswer; name: string }) {
  return (
    <>
      <p className="rv-th-head">
        <b>{name}</b>{" "}
        {a.answer === "fixed" ? (
          <>
            fixed it in <code>{a.commit}</code>
          </>
        ) : (
          "disagrees"
        )}{" "}
        · {when(a.at_ms)}
      </p>
      {a.why && <p className="rv-read">{a.why}</p>}
    </>
  );
}

/** "Sent it to …", with what it was asked folded under it. */
function Sent({ name, at, asked }: { name: string; at: number | null; asked: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <p className="rv-th-head">
        Sent it to <b>{name}</b>
        {at !== null && <> · {when(at)}</>}
        {asked && (
          <>
            {" · "}
            <button
              type="button"
              className="rv-kept-why"
              aria-expanded={open}
              onClick={() => setOpen((o) => !o)}
            >
              {open ? "Hide what it was asked" : "What it was asked"}
            </button>
          </>
        )}
      </p>
      {open && <p className="rv-read rv-th-asked">{asked}</p>}
    </>
  );
}

const VERIFIER_TONE = {
  confirmed: "ok",
  disputed: "warn",
  unverified: "muted",
  rejected: "muted",
} as const;

/**
 * A finding's story so far, in the order it happened: who found it, what
 * the verifier said, what was sent, what the agent answered. Shown as one
 * box under another, nobody could tell who had said what.
 */
export function threadOf(
  f: Finding,
  nameOf: (a: AgentAnswer) => string,
  sentName: string | null,
): Said[] {
  const out: Said[] = [{ who: "reviewer", step: "Found", tone: "accent", at: 0, body: null }];
  // The round before this review (REVW-23): sent, disputed, then weighed again.
  if (f.disputed_before) {
    const a = f.disputed_before;
    out.push({
      who: "you",
      step: "Sent",
      tone: "muted",
      at: 1,
      body: <Sent name={nameOf(a)} at={null} asked="" />,
    });
    out.push({
      who: "agent",
      step: "Agent answered",
      tone: "warn",
      at: 2,
      body: <Answered a={a} name={nameOf(a)} />,
    });
  }
  out.push({
    who: "verifier",
    step: f.disputed_before ? "Verified again" : "Verified",
    tone: VERIFIER_TONE[f.check],
    at: 3,
    body: <Verifier f={f} />,
  });
  if (f.sent) {
    out.push({
      who: "you",
      step: "Sent",
      tone: "muted",
      at: f.sent.at_ms,
      body: <Sent name={sentName ?? f.sent.agent} at={f.sent.at_ms} asked={f.sent.asked} />,
    });
  }
  if (f.answer) {
    const a = f.answer;
    out.push({
      who: "agent",
      step: "Agent answered",
      tone: a.answer === "fixed" ? "ok" : "warn",
      at: a.at_ms,
      body: <Answered a={a} name={nameOf(a)} />,
    });
  }
  return out.sort((a, b) => a.at - b.at);
}

/** Where the finding stands now: the step after the thread's last. */
export function nowStep(f: Finding, sentName: string | null): string {
  if (f.dismissed) return "Dismissed";
  if (f.answer?.answer === "fixed" && !awaiting(f)) return "The next review checks it";
  if (awaiting(f)) return `Waiting on ${sentName ?? f.sent?.agent ?? "the agent"}`;
  return "Your call";
}

/** Found ✓ · Verified ✓ · Sent ✓ · → Your call. */
export function StepLine({ steps, now }: { steps: string[]; now: string }) {
  return (
    <ol className="rv-steps-line" aria-label="Where this finding stands">
      {steps.map((s, i) => (
        // oxlint-disable-next-line react/no-array-index-key -- a step can come twice (sent back), always in this order
        <li key={i}>
          {s} <span className="rv-steps-done">✓</span>
        </li>
      ))}
      <li className="rv-steps-now">→ {now}</li>
    </ol>
  );
}

/** One line of the thread: the speaker on the left, what they said on the right. */
export function ThreadRow({
  who,
  tone,
  label,
  children,
}: {
  who: Who | "call";
  tone: Said["tone"] | "primary";
  label?: string;
  children: ReactNode;
}) {
  return (
    <div className={`rv-th rv-th-${who}`}>
      <span className="rv-th-who">
        <i className={`rv-th-dot rv-th-${tone}`} aria-hidden />
        {label ?? (who === "call" ? "Your call" : NAME[who])}
      </span>
      <div className="rv-th-body">{children}</div>
    </div>
  );
}
