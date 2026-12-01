import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useState } from "react";
import { api } from "../../lib/api";
import { useTheirReviews, type TheirTarget } from "../../lib/their-reviews";
import type {
  ReviewFinding as Finding,
  TheirPosted,
  TheirReview as Review,
  TheirReviewState,
} from "../../lib/types-review";
import { useStore } from "../../store";
import { Ago } from "../Ago";
import { ChevronIcon } from "../icons";
import { BusyLabel, ErrorMessage, useFailure } from "../ui";
import { Grows, place, TIER } from "./ReviewFinding";
import { ReviewSteps } from "./ReviewSteps";
import { ReviewSummary } from "./Summary";
import "./review.css";
import "./their-review.css";

/** A card's pull request, as the section needs it. */
export interface TheirPr extends TheirTarget {
  head_sha: string;
  author: string;
}

const RISK_CLS: Record<string, string> = {
  low: "ui-status ui-status-ok",
  medium: "ui-status ui-status-warn",
  high: "ui-status ui-status-danger",
  critical: "ui-status ui-status-danger",
};

const TIER_RANK: Record<Finding["tier"], number> = { must_fix: 0, should_fix: 1, could_fix: 2 };

function plural(n: number, one: string, many = `${one}s`) {
  return `${n} ${n === 1 ? one : many}`;
}

/** Posted on the commit this review read: done, not offered again (REV-17). */
function postedHere(r: Review, id: string): TheirPosted | undefined {
  return r.posted.find((p) => p.id === id && p.sha === r.head_sha);
}

/** Posted on an earlier commit and found again: offered again (REV-18). */
function stillThere(r: Review, id: string): boolean {
  return r.posted.some((p) => p.id === id && p.sha !== r.head_sha);
}

/** What the review offers you, must-fix first (REV-16). */
export function toLookAt(r: Review): Finding[] {
  return r.record.findings
    .filter((f) => !f.dismissed && f.check !== "rejected" && !postedHere(r, f.id))
    .sort((a, b) => TIER_RANK[a.tier] - TIER_RANK[b.tier]);
}

/** The toggle's words: what Layer's review of this card stands at (REV-15 to REV-18). */
export function layerSays(
  state: TheirReviewState | undefined,
  head: string,
): { text: string; tone: "" | "warn" | "danger" | "ok" } {
  const p = state?.progress;
  if (p) {
    const at = p.steps.filter((s) => s.started_ms !== null).length;
    return {
      text: p.steps.length ? `Reviewing · ${at} of ${p.steps.length}` : "Reviewing",
      tone: "",
    };
  }
  const r = state?.review;
  if (!r) return { text: "Review with Layer", tone: "" };
  if (r.record.error && r.record.findings.length === 0)
    return { text: "Layer: failed", tone: "danger" };
  if (r.head_sha && head && r.head_sha.toLowerCase() !== head.toLowerCase())
    return { text: "Layer: out of date", tone: "warn" };
  const posted = r.posted.filter((x) => x.sha === r.head_sha).length;
  if (posted > 0) return { text: `Layer: ${posted} posted`, tone: "ok" };
  const look = toLookAt(r).length;
  return { text: look ? `Layer: ${look} to look at` : "Layer: nothing to look at", tone: "" };
}

/** Reads the card's review once it shows, so its toggle can say where it stands. */
export function useTheirReview(pr: TheirTarget): TheirReviewState | undefined {
  const state = useTheirReviews((s) => s.byUrl[pr.url]);
  const load = useTheirReviews((s) => s.load);
  const { repo, number, url } = pr;
  useEffect(() => {
    load({ repo, number, url }).catch(() => {});
  }, [load, repo, number, url]);
  return state;
}

/**
 * Your words for each finding, and what you picked, kept per review while
 * the app runs: the section closes with the card's other sections, and a
 * half-written comment must not go with it. Nothing is picked untouched
 * (REV-16).
 */
const drafts = new Map<string, string>();
const picked = new Map<string, string[]>();

function usePicked(key: string) {
  const [ids, setIds] = useState<string[]>(() => picked.get(key) ?? []);
  const [at, setAt] = useState(key);
  if (at !== key) {
    setAt(key);
    setIds(picked.get(key) ?? []);
  }
  return [
    ids,
    (next: string[]) => {
      picked.set(key, next);
      setIds(next);
    },
  ] as const;
}

function useDraft(key: string, fallback: string) {
  const [text, setText] = useState(() => drafts.get(key) ?? fallback);
  return [
    text,
    (next: string) => {
      drafts.set(key, next);
      setText(next);
    },
  ] as const;
}

function commentOf(key: string, f: Finding): string {
  return drafts.get(key) ?? (f.comment || f.detail);
}

/**
 * One finding (REV-16): its box, tier, title and place on a row; opened,
 * the lines it quotes, what's wrong, what the verifier said, and the
 * comment to post, to edit.
 */
function Row({
  r,
  f,
  draftKey,
  author,
  on,
  onPick,
  busy,
  onDismiss,
}: {
  r: Review;
  f: Finding;
  draftKey: string;
  author: string;
  on: boolean;
  onPick: ((on: boolean) => void) | null;
  busy: boolean;
  onDismiss: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [comment, setComment] = useDraft(draftKey, f.comment || f.detail);
  const fail = useStore((s) => s.fail);
  const posted = postedHere(r, f.id);
  const tier = TIER[f.tier];
  const offDiff = r.off_diff.includes(f.id);
  const marks = [offDiff && "not on a changed line", stillThere(r, f.id) && "still there"].filter(
    Boolean,
  );
  const row = (
    <div className="rv-find rv-picks">
      {onPick ? (
        <input
          type="checkbox"
          className="rv-pick"
          aria-label={`Pick ${f.title}`}
          checked={on}
          onChange={(e) => onPick(e.target.checked)}
        />
      ) : (
        <span />
      )}
      <span className={`${tier.cls} rv-pill`}>{tier.label}</span>
      <button
        type="button"
        className="rv-what"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronIcon size={14} />
        <b>{f.title}</b>
        <span>{place(f)}</span>
        {marks.length > 0 && <span className="their-mark">{marks.join(" · ")}</span>}
      </button>
      <span className="rv-acts">
        {posted ? (
          <button
            type="button"
            className="ui-link"
            title={posted.url}
            onClick={() =>
              void openUrl(posted.url).catch(() => fail("Couldn't open the browser. Try again."))
            }
          >
            Posted ↗
          </button>
        ) : (
          !open && (
            <button className="ui-button" disabled={busy} onClick={onDismiss}>
              {f.dismissed ? "Restore" : "Dismiss"}
            </button>
          )
        )}
      </span>
    </div>
  );
  if (!open) return <div className={`ui-row rv-row${on ? " rv-on" : ""}`}>{row}</div>;
  return (
    <div className="rv-opened">
      {row}
      {f.quote && (
        <pre className="rv-code">
          {f.quote.split("\n").map((text, i) => (
            // oxlint-disable-next-line react/no-array-index-key -- quoted lines, in order, never reordered
            <div key={i}>
              {f.line ? <span className="rv-n">{f.line + i}</span> : null}
              {text}
            </div>
          ))}
        </pre>
      )}
      {(f.detail || f.check_note) && (
        <div className="rv-why">
          {f.detail && <span className="rv-lbl">What's wrong</span>}
          {f.detail && <p className="rv-read">{f.detail}</p>}
          {f.check_note && (
            <p className="rv-kept">
              {f.check === "confirmed" ? <span className="rv-kept-mark">✓</span> : "Not confirmed:"}{" "}
              {f.check_note}
            </p>
          )}
        </div>
      )}
      {!posted && !f.dismissed && (
        <div className="rv-why">
          <span className="rv-lbl">
            {offDiff
              ? "Comment to post, in the review's text"
              : `Comment to post, on line ${f.line ?? ""}`}
          </span>
          <Grows value={comment} onChange={setComment} label="Comment to post" />
          <div className="rv-bar">
            <span className="rv-hint">Posted as you, on {author}'s pull request</span>
            <button className="ui-button" disabled={busy} onClick={onDismiss}>
              Dismiss
            </button>
          </div>
        </div>
      )}
      {f.dismissed && (
        <div className="rv-bar">
          <span className="rv-hint">Dismissed: not offered again</span>
          <button className="ui-button" disabled={busy} onClick={onDismiss}>
            Restore
          </button>
        </div>
      )}
    </div>
  );
}

/**
 * Layer's review of someone else's pull request, as a section of its card
 * (REV-15 to REV-18): what it found, picked one by one, and posted as one
 * review from your account.
 */
export function TheirReview({ pr }: { pr: TheirPr }) {
  const state = useTheirReview(pr);
  const unregistered = useTheirReviews((s) => s.unregistered[pr.url] ?? false);
  const start = useTheirReviews((s) => s.start);
  const setState = useTheirReviews((s) => s.set);
  const setView = useStore((s) => s.setView);
  const toast = useStore((s) => s.toast);
  const failure = useFailure();
  const [busy, setBusy] = useState(false);
  const [changes, setChanges] = useState(false);
  const [showDismissed, setShowDismissed] = useState(false);
  const r = state?.review ?? null;
  const reviewKey = `${pr.url}#${r?.record.started_ms ?? ""}`;
  const [ids, setIds] = usePicked(reviewKey);

  async function act(f: () => Promise<void>) {
    failure.clear();
    setBusy(true);
    try {
      await f();
    } catch (e) {
      failure.fail(e);
    } finally {
      setBusy(false);
    }
  }

  const again = () =>
    act(async () => {
      await start(pr);
    });

  if (unregistered && !state?.progress) {
    return (
      <div className="their-review">
        <p className="rv-read">
          Layer reviews from its own copy of a repository, and {pr.repo} isn't one of yours yet.
        </p>
        <div className="rv-bar">
          <button className="ui-button" onClick={() => setView("repos")}>
            Add repository
          </button>
          <button className="ui-button" disabled={busy} onClick={() => void again()}>
            Try again
          </button>
        </div>
        <ErrorMessage>{failure.error}</ErrorMessage>
      </div>
    );
  }
  if (state?.progress) {
    return (
      <div className="their-review">
        <ReviewSteps progress={state.progress} />
      </div>
    );
  }
  if (!r) {
    return (
      <div className="their-review">
        {failure.error ? (
          <ErrorMessage>{failure.error}</ErrorMessage>
        ) : (
          <p className="muted">Starting…</p>
        )}
      </div>
    );
  }

  const look = toLookAt(r);
  const open = look.filter((f) => !f.dismissed);
  const chosen = open.filter((f) => ids.includes(f.id));
  const dismissed = r.record.findings.filter((f) => f.dismissed);
  const outOfDate =
    pr.head_sha && r.head_sha && r.head_sha.toLowerCase() !== pr.head_sha.toLowerCase();
  const draftKey = (f: Finding) => `${reviewKey}:${f.id}`;

  const dismiss = (f: Finding) =>
    act(async () => {
      setState(
        pr.url,
        await api.theirReviewDismiss(pr.repo, pr.number, pr.url, f.id, !f.dismissed),
      );
      setIds(ids.filter((id) => id !== f.id));
    });

  const post = () =>
    act(async () => {
      const picks = chosen.map((f) => ({ id: f.id, comment: commentOf(draftKey(f), f) }));
      const next = await api.theirReviewPost(pr.repo, pr.number, pr.url, picks, changes);
      setState(pr.url, next);
      setIds([]);
      toast("success", `Posted ${plural(picks.length, "comment")} on ${pr.author}'s pull request`);
    });

  return (
    <div className="their-review">
      <div className="rv-verdict">
        <h3>{open.length ? `${open.length} to look at` : "Nothing to look at"}</h3>
        {RISK_CLS[r.record.risk] && (
          <span className={`${RISK_CLS[r.record.risk]} rv-pill`}>{r.record.risk} risk</span>
        )}
        <span className="rv-grow">
          <button
            className={`ui-button${outOfDate ? " ui-button-primary" : ""}`}
            disabled={busy}
            onClick={() => void again()}
          >
            Review again
          </button>
        </span>
      </div>
      <p className="rv-meta">
        <code>{r.head_sha.slice(0, 7)}</code>
        {r.record.finished_ms > 0 && (
          <>
            {" · "}
            <Ago since={new Date(r.record.finished_ms).toISOString()} />
          </>
        )}
        {r.record.rejected > 0 && ` · ${r.record.rejected} disproved`}
        {outOfDate && <b className="their-stale"> · new commits since</b>}
      </p>
      <ReviewSummary record={r.record} />
      {r.record.error && <ErrorMessage>{r.record.error}</ErrorMessage>}
      {open.length > 0 && (
        <div className="their-post">
          <span>
            {chosen.length} of {open.length} picked
          </span>
          <span className="their-as">Post as</span>
          <span className="ui-segmented" role="group" aria-label="Post as">
            <button
              type="button"
              className="ui-segment"
              aria-pressed={!changes}
              onClick={() => setChanges(false)}
            >
              Comment
            </button>
            <button
              type="button"
              className="ui-segment"
              aria-pressed={changes}
              onClick={() => setChanges(true)}
            >
              Request changes
            </button>
          </span>
          <button
            className="ui-button ui-button-primary"
            disabled={busy || chosen.length === 0}
            onClick={() => void post()}
          >
            <BusyLabel
              busy={busy}
              idle={chosen.length ? `Post ${plural(chosen.length, "comment")}` : "Post"}
              working="Posting…"
            />
          </button>
        </div>
      )}
      <ErrorMessage>{failure.error}</ErrorMessage>
      <div className="rv-sec">
        {r.record.findings
          .filter((f) => !f.dismissed && f.check !== "rejected")
          .sort(
            (a, b) =>
              Number(!!postedHere(r, a.id)) - Number(!!postedHere(r, b.id)) ||
              TIER_RANK[a.tier] - TIER_RANK[b.tier],
          )
          .map((f) => (
            <Row
              key={f.id}
              r={r}
              f={f}
              draftKey={draftKey(f)}
              author={pr.author}
              on={ids.includes(f.id)}
              onPick={
                postedHere(r, f.id)
                  ? null
                  : (on) => setIds(on ? [...ids, f.id] : ids.filter((id) => id !== f.id))
              }
              busy={busy}
              onDismiss={() => void dismiss(f)}
            />
          ))}
      </div>
      {dismissed.length > 0 && (
        <div className="rv-fold">
          <button
            type="button"
            className="ui-disclosure"
            aria-expanded={showDismissed}
            onClick={() => setShowDismissed((o) => !o)}
          >
            <ChevronIcon />
            <b>Dismissed</b>&nbsp;{dismissed.length}
          </button>
          {showDismissed && (
            <div className="rv-sec">
              {dismissed.map((f) => (
                <Row
                  key={f.id}
                  r={r}
                  f={f}
                  draftKey={draftKey(f)}
                  author={pr.author}
                  on={false}
                  onPick={null}
                  busy={busy}
                  onDismiss={() => void dismiss(f)}
                />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
