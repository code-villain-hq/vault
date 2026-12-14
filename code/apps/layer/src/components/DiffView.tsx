import { useEffect, useMemo, useRef, useState } from "react";
import { api, errMessage } from "../lib/api";
import { paneName } from "../lib/derive";
import { lineOf, parseDiff, toTree, type DiffLine, type Node } from "../lib/diff";
import { dragGrip, gripMove } from "../lib/drag";
import { useRunningAgentsOf } from "../lib/panes";
import { read, write } from "../lib/persist";
import { pressKeys } from "../lib/press";
import { reportRepoResults } from "../lib/report";
import type {
  ChangedFile,
  CommitInfo,
  DiffScope,
  RepoBranchFacts,
  RepoCommits,
  ReviewComment,
  TaskView,
} from "../lib/types";
import { useStore, type ReviewNote } from "../store";
import { DiffCode, useDiffColours } from "./DiffCode";
import { NoteCard, NoteEditor } from "./DiffNote";
import { ChevronIcon } from "./icons";
import { BusyLabel, ErrorMessage, Field, Modal, useFailure } from "./ui";

/** Same shape `send_review` builds — used when starting an agent with the notes. */
function reviewPrompt(comments: ReviewComment[]): string {
  let prompt = "Review feedback on your changes. Please address each point:\n\n";
  for (const c of comments) {
    const path = c.repo ? `${c.repo}/${c.path}` : c.path;
    const at = c.start_line ? `${c.start_line}-${c.line}` : `${c.line}`;
    prompt += `- ${path}:${at}${c.side === "LEFT" ? " (removed)" : ""} — ${c.body.trim()}\n`;
    if (c.code?.trim()) {
      prompt += c.code.includes("\n")
        ? `    (lines read:\n${c.code
            .split("\n")
            .map((l) => `      ${l}`)
            .join("\n")})\n`
        : `    (line reads: \`${c.code.trim()}\`)\n`;
    }
  }
  return prompt;
}

/** No notes, one array: a fresh `[]` per render would redraw every row. */
const NO_NOTES: ReviewNote[] = [];

const fileKey = (f: ChangedFile) => `${f.checkout_id}:${f.path}`;

/** Lines drawn before the rest is held back behind a click. */
const LINE_BUDGET = 3000;

/** The file list's bounds: never dragged away, never the whole pane; the diff is the point. */
const FILES_MIN = 150;
const FILES_MAX = 640;

export function DiffView({ task }: { task: TaskView }) {
  // Loading follows the sidebar's poll, so it fails in the top bar; what the
  // user sends or commits fails where they did it (NOTE-6).
  const fail = useStore((s) => s.fail);
  const tray = useFailure();
  const dialog = useFailure();
  const refreshTasks = useStore((s) => s.refreshTasks);
  const refreshPanes = useStore((s) => s.refreshPanes);
  const setTab = useStore((s) => s.setTab);
  const agents = useStore((s) => s.agents);
  const agentPanes = useRunningAgentsOf(task.id);
  const installed = useMemo(() => agents.filter((a) => a.installed && a.terminal), [agents]);

  const [files, setFiles] = useState<ChangedFile[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  /**
   * The patch on screen and the file it belongs to. Kept apart from the
   * selection so a patch is never drawn under another file's name: a slower
   * answer for the last file used to land after the next one's, and a failed
   * fetch left the previous patch up — where a note then took the new
   * file's path with the old file's line.
   */
  const [patch, setPatch] = useState<{ key: string; text: string } | null>(null);
  /** Why there is no patch to draw, when there is a reason. */
  const [patchNote, setPatchNote] = useState<string | null>(null);
  const notes = useStore((s) => s.notes[task.id] ?? NO_NOTES);
  const addNote = useStore((s) => s.addNote);
  const dropNotes = useStore((s) => s.dropNotes);
  const editNote = useStore((s) => s.editNote);
  // What Send sends: every note on the tab.
  const queued = notes;
  /** The line, or range of lines, a note is being written on. */
  const [composing, setComposing] = useState<{
    side: "LEFT" | "RIGHT";
    line: number;
    startLine?: number;
    code: string;
  } | null>(null);
  const [committing, setCommitting] = useState(false);
  const [commitBusy, setCommitBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [target, setTarget] = useState<string>("");
  /** No running agent: pick a CLI (and Start in) so Send can start one. */
  const [starting, setStarting] = useState(false);
  const [startAgentId, setStartAgentId] = useState("");
  const [startScope, setStartScope] = useState<string | null>(null);
  const [startingBusy, setStartingBusy] = useState(false);
  const [width, setWidth] = useState(() => read("diffWidth", 260));
  const filesRef = useRef<HTMLDivElement>(null);
  const [shut, setShut] = useState<Record<string, boolean>>({});
  // What "changed" means here. Uncommitted by default: it is what you are
  // holding and what git status agrees with. The whole branch is a different
  // and equally real question, and only worth asking when the branch was cut
  // for this work — which is not true of every worktree.
  const [scope, setScope] = useState<DiffScope>(() => read("diffScope", "uncommitted"));
  // A single commit on the branch, when set. Cleared on Uncommitted — that
  // view is about the working tree, not history.
  const [pin, setPin] = useState<{ checkoutId: string; sha: string } | null>(null);
  const [repoCommits, setRepoCommits] = useState<RepoCommits[]>([]);

  const multi = task.checkouts.length > 1;
  const current = files.find((f) => fileKey(f) === selected) ?? null;
  /** Null until measured: "0 commits, never pushed" is a claim, not a placeholder. */
  const [facts, setFacts] = useState<RepoBranchFacts[] | null>(null);

  // Flat list for the picker, newest first within each repo. Multi-repo rows
  // are prefixed so two identical subjects stay distinguishable.
  const commitOptions = useMemo(() => {
    const rows: { checkoutId: string; repo: string; commit: CommitInfo }[] = [];
    for (const r of repoCommits) {
      for (const c of r.commits) {
        rows.push({ checkoutId: r.checkout_id, repo: r.repo, commit: c });
      }
    }
    return rows;
  }, [repoCommits]);

  const pinIndex = pin
    ? commitOptions.findIndex((r) => r.checkoutId === pin.checkoutId && r.commit.sha === pin.sha)
    : -1;
  const pinned = pinIndex >= 0 ? commitOptions[pinIndex] : null;

  // Only the latest list lands. Uncommitted → Whole branch → Uncommitted
  // sent three, and the slow branch one arriving last filled the Uncommitted
  // tab with the whole branch.
  const loadSeq = useRef(0);
  async function load() {
    const asked = ++loadSeq.current;
    try {
      const list = await api.diffFiles(task.id, scope, pin);
      if (asked !== loadSeq.current) return;
      setFiles(list);
      setSelected((cur) =>
        cur && list.some((f) => fileKey(f) === cur) ? cur : list[0] ? fileKey(list[0]) : null,
      );
    } catch (e) {
      if (asked === loadSeq.current) fail(e);
    }
  }

  // Reloaded when the task's own count of changed files moves, which the
  // sidebar polls every few seconds: an agent that just saved a file should
  // show up here without a hand on the Refresh button. A pinned commit is
  // history, so a working-tree save does not change it — but Refresh still
  // does, and so does switching pin/scope.
  const changedCount = task.checkouts.reduce((n, c) => n + c.changed, 0);
  useEffect(() => {
    void load(); /* eslint-disable-next-line */
  }, [task.id, scope, pin, changedCount]);

  // Commit list for the picker. Refreshed with the file list so a new commit
  // from Commit… shows up without leaving the tab.
  useEffect(() => {
    if (scope !== "branch") {
      setRepoCommits([]);
      return;
    }
    api
      .taskCommits(task.id)
      .then(setRepoCommits)
      .catch(() => setRepoCommits([]));
  }, [task.id, scope, changedCount, files.length]);

  // What the numbers are measured against. Asked of git rather than worked out
  // from the file list, and reloaded with it so the two always agree. Only
  // where they are shown: it is several git calls per repo, and it ran on
  // every refresh of the Uncommitted list, which never reads it.
  useEffect(() => {
    setFacts(null);
  }, [task.id]);
  useEffect(() => {
    if (scope !== "branch") return;
    let current = true;
    api
      .taskBranchFacts(task.id)
      .then((f) => {
        if (current) setFacts(f);
      })
      .catch(() => {
        if (current) setFacts([]);
      });
    return () => {
      current = false;
    };
  }, [task.id, scope, files]);

  // Keyed on the list as well as the selection: a reload that keeps the same
  // file selected still has to fetch its patch again, or Refresh updates the
  // numbers in the list beside a diff that has not moved.
  const currentKey = current ? fileKey(current) : null;
  useEffect(() => {
    setPatchNote(null);
    if (!current || !currentKey) {
      setPatch(null);
      return;
    }
    // Not asked for: an untracked file listed as binary is either not text or
    // too big to read on every refresh, and reading it whole was how opening
    // this tab on a large log froze the window.
    if (current.binary && current.origin === "untracked") {
      setPatch(null);
      setPatchNote("Binary, or too large to show as a diff.");
      return;
    }
    let live = true;
    api
      .diffFile(current.checkout_id, current.path, scope, pin?.sha ?? null)
      .then((text) => {
        if (live) setPatch({ key: currentKey, text });
      })
      .catch((e) => {
        if (!live) return;
        setPatch(null);
        setPatchNote(errMessage(e));
      });
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentKey, scope, pin?.sha, files]);

  function pickScope(next: DiffScope) {
    setScope(next);
    write("diffScope", next);
    if (next === "uncommitted") setPin(null);
  }

  function pickCommit(value: string) {
    if (!value) {
      setPin(null);
      return;
    }
    const colon = value.indexOf(":");
    if (colon <= 0) return;
    const checkoutId = value.slice(0, colon);
    const sha = value.slice(colon + 1);
    if (!checkoutId || !sha) return;
    setPin({ checkoutId, sha });
    if (scope !== "branch") {
      setScope("branch");
      write("diffScope", "branch");
    }
  }

  function stepCommit(delta: number) {
    // Newest first: +1 walks older, −1 walks newer (and off the end clears the pin).
    if (commitOptions.length === 0) return;
    const at = pinIndex < 0 ? (delta > 0 ? -1 : 0) : pinIndex;
    const next = at + delta;
    if (next < 0) {
      setPin(null);
      return;
    }
    if (next >= commitOptions.length) return;
    const row = commitOptions[next];
    setPin({ checkoutId: row.checkoutId, sha: row.commit.sha });
  }

  useEffect(() => {
    if (!target || !agentPanes.some((p) => p.id === target)) {
      setTarget(agentPanes[0]?.id ?? "");
    }
  }, [agentPanes, target]);
  const targetPane = agentPanes.find((p) => p.id === target);
  const targetName = targetPane ? paneName(targetPane) : "the selected agent";

  useEffect(() => {
    if (!startAgentId || !installed.some((a) => a.id === startAgentId)) {
      setStartAgentId(installed[0]?.id ?? "");
    }
  }, [installed, startAgentId]);

  const shownPatch = patch && patch.key === currentKey ? patch.text : "";
  const parsed = useMemo(() => parseDiff(shownPatch), [shownPatch]);
  // Every line is a div, and a div per line of a generated file is what makes
  // opening this tab stutter. Showing the first few thousand keeps it instant;
  // anything past that is not being read line by line anyway.
  const [wholeFile, setWholeFile] = useState(false);
  // A note half written belongs to the line it was opened on. Keyed by line
  // number alone, it followed to the next file and was saved against that
  // file, with the first file's code quoted under it.
  useEffect(() => {
    setWholeFile(false);
    setComposing(null);
  }, [selected]);
  const lines = useMemo(
    () => (wholeFile ? parsed : parsed.slice(0, LINE_BUDGET)),
    [parsed, wholeFile],
  );
  const hidden = parsed.length - lines.length;
  const { runs, marks } = useDiffColours(
    lines,
    selected && selected.slice(selected.indexOf(":") + 1),
  );
  const fileNotes = useMemo(
    () => notes.filter((d) => selected && `${d.checkoutId}:${d.path}` === selected),
    [notes, selected],
  );
  // A note on a line this patch does not draw: outside its hunks once the
  // code under it moved, or past the lines held back. Listed above the diff
  // rather than lost.
  const offLine = useMemo(() => {
    const drawn = new Set(
      lines.map((l) => {
        const at = lineOf(l);
        return at && `${at.side}:${at.line}`;
      }),
    );
    return fileNotes.filter((n) => !drawn.has(`${n.side ?? "RIGHT"}:${n.line}`));
  }, [lines, fileNotes]);
  const notesPerFile = useMemo(() => {
    const count = new Map<string, number>();
    for (const n of notes)
      count.set(`${n.checkoutId}:${n.path}`, (count.get(`${n.checkoutId}:${n.path}`) ?? 0) + 1);
    return count;
  }, [notes]);

  // Files grouped by repo, in the order the task's repos are listed.
  const groups = useMemo(() => {
    const byRepo = new Map<string, ChangedFile[]>();
    for (const f of files) {
      const list = byRepo.get(f.checkout_id) ?? [];
      list.push(f);
      byRepo.set(f.checkout_id, list);
    }
    // The tree is built here, once per file list: built in the render, every
    // keystroke in the commit message and every step of dragging the list's
    // edge rebuilt it for every changed file.
    return task.checkouts
      .map((c) => ({ checkout: c, files: byRepo.get(c.id) ?? [] }))
      .filter((g) => g.files.length > 0)
      .map((g) => ({ ...g, tree: toTree(g.files) }));
  }, [files, task.checkouts]);

  /// A tree row per node: folders fold away, files select. Folds are kept
  /// per repo: keyed by path alone, folding `src` in one repo folded it in
  /// every repo of the task.
  function renderNodes(nodes: Node[], depth: number, repo: string) {
    return nodes.map((node) => {
      // Depth indent only — the chevron column is reserved on every row so a
      // file under a folder lines up with the folder's name, not its triangle.
      const pad = { paddingLeft: 4 + depth * 14 };
      if (!node.file) {
        const key = `${repo}:${node.path}`;
        const closed = shut[key] ?? false;
        return (
          <div key={`d:${node.path}`}>
            <div
              role="button"
              tabIndex={0}
              aria-expanded={!closed}
              className="diff-dir"
              style={pad}
              onClick={() => setShut((c) => ({ ...c, [key]: !closed }))}
              onKeyDown={pressKeys(() => setShut((c) => ({ ...c, [key]: !closed })))}
            >
              <span className={`chev${closed ? "" : " open"}`}>
                <ChevronIcon />
              </span>
              <span className="p">{node.name}</span>
            </div>
            {!closed && renderNodes(node.children, depth + 1, repo)}
          </div>
        );
      }
      const f = node.file;
      return (
        <div
          key={fileKey(f)}
          role="button"
          tabIndex={0}
          className={`diff-file${fileKey(f) === selected ? " active" : ""}`}
          style={pad}
          onClick={() => setSelected(fileKey(f))}
          onKeyDown={pressKeys(() => setSelected(fileKey(f)))}
          title={`${f.repo}/${f.path}`}
        >
          <span className="chev-spacer" aria-hidden />
          <span className="p">{node.name}</span>
          {notesPerFile.has(fileKey(f)) && (
            <span className="badge" title="Notes on this file: open it to keep or drop them">
              ●&nbsp;{notesPerFile.get(fileKey(f))}
            </span>
          )}
          <span className="n" style={{ color: "var(--status-ok-ink)" }}>
            +{f.additions}
          </span>
          <span className="n" style={{ color: "var(--status-danger-ink)" }}>
            -{f.deletions}
          </span>
        </div>
      );
    });
  }

  function addDraft(text: string) {
    if (!composing || !current || !text.trim()) {
      setComposing(null);
      return;
    }
    addNote(task.id, {
      checkoutId: current.checkout_id,
      repo: current.repo,
      path: current.path,
      line: composing.line,
      side: composing.side,
      startLine: composing.startLine,
      body: text.trim(),
      code: composing.code,
    });
    setComposing(null);
  }

  /**
   * Start a note on a line, or, with shift held, stretch the one being
   * written to cover every line from where it started to this one, on the
   * same side, as GitHub does.
   */
  function pickLine(l: DiffLine, extend: boolean) {
    const at = lineOf(l);
    if (!at) return;
    if (extend && composing && composing.side === at.side && composing.line !== at.line) {
      const lo = Math.min(composing.startLine ?? composing.line, at.line);
      const hi = Math.max(composing.line, at.line);
      const code = lines
        .filter((x) => {
          const y = lineOf(x);
          return y && y.side === at.side && y.line >= lo && y.line <= hi;
        })
        .map((x) => x.text.slice(1))
        .join("\n");
      setComposing({ side: at.side, line: hi, startLine: lo, code });
      return;
    }
    setComposing({ side: at.side, line: at.line, code: l.text.slice(1) });
  }
  const pickLineRef = useRef(pickLine);
  pickLineRef.current = pickLine;
  // Read through a ref so the rows below can be memoised without holding an
  // old `current` or `composing`.
  const addDraftRef = useRef(addDraft);
  addDraftRef.current = addDraft;

  function commentsFor(checkoutId: string | null): ReviewComment[] {
    return queued.map((d) => ({
      // Only qualify the path when the agent is not already inside that repo.
      repo: checkoutId === d.checkoutId ? null : d.repo,
      path: d.path,
      line: d.line,
      side: d.side ?? null,
      start_line: d.startLine ?? null,
      body: d.body,
      code: d.code,
    }));
  }

  async function send() {
    if (queued.length === 0) return;
    const pane = agentPanes.find((p) => p.id === target);
    tray.clear();
    if (pane) {
      try {
        const sent = queued.map((d) => d.id);
        await api.sendReview(pane.id, commentsFor(pane.checkout_id));
        // They leave the tray; that is the news (NOTE-7).
        dropNotes(task.id, sent);
      } catch (e) {
        tray.fail(e);
      }
      return;
    }
    // Notes stay queued: open a picker instead of failing after the work.
    if (installed.length === 0) {
      tray.fail("No agent CLI is installed. Install one, then send these notes.");
      return;
    }
    setStartScope(null);
    dialog.clear();
    setStarting(true);
  }

  async function startAndSend() {
    if (!startAgentId || queued.length === 0) return;
    setStartingBusy(true);
    dialog.clear();
    try {
      const sent = queued.map((d) => d.id);
      await api.spawnAgent(
        task.id,
        startAgentId,
        startScope,
        reviewPrompt(commentsFor(startScope)),
      );
      dropNotes(task.id, sent);
      setStarting(false);
      await refreshPanes();
      setTab("terminals");
    } catch (e) {
      dialog.fail(e);
    } finally {
      setStartingBusy(false);
    }
  }

  /// A commit runs the repo's own pre-commit hooks, which can be a whole lint
  /// pass, and in a multi-repo task it runs them once per repo. Without a busy
  /// state the dialog just sat there with the button still live, inviting a
  /// second press while the first was still in the hooks.
  async function commit() {
    setCommitBusy(true);
    dialog.clear();
    try {
      const results = await api.commitTask(task.id, message.trim());
      reportRepoResults(dialog.fail, results);
      // A hook that fails comes back as a result, not an error. Closing the
      // dialog then threw the message away with the repo still uncommitted.
      if (results.length > 0 && results.every((r) => r.ok)) {
        setCommitting(false);
        setMessage("");
      }
      await Promise.all([load(), refreshTasks()]);
    } catch (e) {
      dialog.fail(e);
    } finally {
      setCommitBusy(false);
    }
  }

  // The scope switch lives in the tray under the diff, and the tray is drawn
  // in both states: an empty "uncommitted" view is exactly when someone wants
  // to flip to the whole branch and see what was committed.
  /**
   * What this view is comparing, said out loud.
   *
   * The counts above a diff mean nothing without their baseline: "2 files" is
   * two files *against what*. Worse, a worktree with no recorded branch point
   * falls back to the merge base, which credits this branch with every commit
   * that arrived from anywhere else — which is how a two-line edit comes to
   * list a hundred and twenty-nine files. That distinction is now on screen
   * rather than buried in the difference between two similar numbers.
   */
  const summary = (() => {
    const adds = files.reduce((n, f) => n + f.additions, 0);
    const dels = files.reduce((n, f) => n + f.deletions, 0);

    if (scope === "uncommitted") {
      return {
        what: "against the last commit — written, but not committed yet",
        detail: "This is what `git status` shows: the working tree, including untracked files.",
        label: "Uncommitted",
        adds,
        dels,
      };
    }

    if (pinned) {
      const where = multi ? `${pinned.repo} · ` : "";
      return {
        what: `${where}${pinned.commit.short} — ${pinned.commit.subject}`,
        detail:
          "Files changed in this one commit. Use the arrows or the menu to move through the branch.",
        label: "Commit",
        adds,
        dels,
      };
    }

    if (facts === null) {
      return {
        what: "measuring the branch…",
        detail: "Asking git where this branch started and what it holds.",
        label: "Whole branch",
        adds,
        dels,
      };
    }
    const commits = facts.reduce((n, f) => n + f.commits, 0);
    const unpushed = facts.reduce((n, f) => n + f.unpushed, 0);
    const guessed = facts.filter((f) => !f.baseline_recorded);
    const one = facts.length === 1 ? facts[0] : null;

    const from = one
      ? one.baseline_recorded
        ? `since ${one.baseline}, its branch point`
        : `since ${one.baseline}, the merge base with ${one.base}`
      : `across ${facts.length} repositories`;

    const pushed = facts.every((f) => !f.has_remote)
      ? "never pushed"
      : unpushed > 0
        ? `${unpushed} not pushed`
        : "all pushed";

    return {
      what: `${commits} commit${commits === 1 ? "" : "s"} ${from} · ${pushed}`,
      detail: guessed.length
        ? `No branch point was recorded for ${
            one ? "this worktree" : `${guessed.length} of these repositories`
          }, so the comparison falls back to the merge base — commits merged in from elsewhere are counted here too.`
        : `Measured from the recorded branch point: where this worktree left ${
            one ? one.base : "its base"
          }, moved up when the base is merged in or a pull request of it merges. A moving base branch cannot inflate it.`,
      label: "Whole branch",
      adds,
      dels,
    };
  })();

  const summaryBar = (
    <div className="diff-summary" title={summary.detail}>
      <b>{summary.label}</b>
      <span style={{ color: "var(--muted)" }}>{summary.what}</span>
      <div className="spacer" />
      <span style={{ color: "var(--muted)" }}>
        {files.length} file{files.length === 1 ? "" : "s"}
      </span>
      <span style={{ color: "var(--status-ok-ink)" }}>+{summary.adds}</span>
      <span style={{ color: "var(--status-danger-ink)" }}>−{summary.dels}</span>
    </div>
  );

  const scopeTabs = (
    <div className="ui-tabs subtabs" role="tablist">
      {(["uncommitted", "branch"] as DiffScope[]).map((v) => (
        <button
          key={v}
          className="ui-tab"
          role="tab"
          aria-selected={scope === v}
          title={
            v === "uncommitted"
              ? "Everything not yet committed — what git status shows"
              : "Everything since this worktree was created, committed or not"
          }
          onClick={() => pickScope(v)}
        >
          {v === "uncommitted" ? "Uncommitted" : "Whole branch"}
        </button>
      ))}
    </div>
  );

  const commitPicker =
    scope === "branch" && commitOptions.length > 0 ? (
      <div className="diff-commit-picker" title="Show the files changed in one commit">
        <button
          className="ui-button"
          disabled={pinIndex >= commitOptions.length - 1}
          onClick={() => stepCommit(1)}
          title="Older commit"
        >
          ‹
        </button>
        <select
          className="ui-field"
          value={pin ? `${pin.checkoutId}:${pin.sha}` : ""}
          onChange={(e) => pickCommit(e.target.value)}
        >
          <option value="">All since branch point</option>
          {commitOptions.map((r) => (
            <option
              key={`${r.checkoutId}:${r.commit.sha}`}
              value={`${r.checkoutId}:${r.commit.sha}`}
            >
              {multi ? `${r.repo} · ` : ""}
              {r.commit.short} — {r.commit.subject}
            </option>
          ))}
        </select>
        <button
          className="ui-button"
          disabled={pinIndex < 0}
          onClick={() => stepCommit(-1)}
          title="Newer commit"
        >
          ›
        </button>
      </div>
    ) : null;

  // The rows, memoised: typing in a note or the commit message, a poll, or
  // anything else that redraws this view no longer rebuilds thousands of them.
  const linesView = useMemo(
    () =>
      lines.map((l, i) => {
        const at = lineOf(l);
        const anchored = at
          ? fileNotes.filter((d) => (d.side ?? "RIGHT") === at.side && d.line === at.line)
          : [];
        const isComposing = !!at && composing?.side === at.side && composing.line === at.line;
        const inRange =
          !!at &&
          composing?.side === at.side &&
          at.line >= (composing.startLine ?? composing.line) &&
          at.line <= composing.line;
        return (
          // oxlint-disable-next-line react/no-array-index-key -- a hunk's lines, in order
          <div key={i}>
            <div
              className={
                "diff-line " +
                (l.kind === "add"
                  ? "add"
                  : l.kind === "del"
                    ? "del"
                    : l.kind === "hunk"
                      ? "hunk"
                      : l.kind === "meta"
                        ? "meta"
                        : "") +
                (anchored.length ? " commented" : "") +
                (inRange ? " picked" : "")
              }
            >
              {/* The old version's number, then the new one's, as the editor numbers a diff.
                  A line that can take a comment is a button: Enter as a click, ⇧Enter as a shift-click. */}
              {at ? (
                <span
                  role="button"
                  tabIndex={0}
                  className="ln"
                  title="Click to comment; shift-click another line to comment on the range"
                  onClick={(e) => pickLineRef.current(l, e.shiftKey)}
                  onKeyDown={pressKeys((e) => pickLineRef.current(l, e.shiftKey))}
                >
                  <span>{l.oldLine ?? ""}</span>
                  <span>{l.newLine ?? ""}</span>
                </span>
              ) : (
                <span className="ln">
                  <span>{l.oldLine ?? ""}</span>
                  <span>{l.newLine ?? ""}</span>
                </span>
              )}
              {l.kind === "add" || l.kind === "del" || l.kind === "ctx" ? (
                <>
                  <span className="sg">{l.kind === "add" ? "+" : l.kind === "del" ? "−" : ""}</span>
                  <span className="tx">
                    <DiffCode text={l.text.slice(1) || " "} runs={runs?.[i]} mark={marks.get(i)} />
                  </span>
                </>
              ) : (
                <span className="tx">{l.text || " "}</span>
              )}
            </div>

            {anchored.map((d) => (
              <NoteCard
                key={d.id}
                note={d}
                onEdit={(body) => editNote(task.id, d.id, body)}
                onDrop={() => dropNotes(task.id, [d.id])}
              />
            ))}

            {isComposing && (
              <NoteEditor
                placeholder="What should the agent change here?"
                code={composing?.side === "LEFT" ? "" : (composing?.code ?? "")}
                onAdd={(text) => addDraftRef.current(text)}
                onCancel={() => setComposing(null)}
              />
            )}
          </div>
        );
      }),
    [lines, runs, marks, fileNotes, composing, task.id, dropNotes, editNote],
  );

  // A worktree git cannot read has no changes to list, which looked exactly
  // like a clean one: "No changes yet" over seven task folders whose files
  // were all still there.
  const unlinked = task.checkouts.filter((c) => c.broken);
  const unlinkedBanner = unlinked.length > 0 && (
    <div className="limit-banner unlinked-banner">
      <span>
        <b>Git cannot read {unlinked.map((c) => c.project_name).join(", ")}</b>, so{" "}
        {unlinked.length === 1 ? "its" : "their"} changes are not listed here. The files are still
        in the task folder. {unlinked[0].broken}
      </span>
    </div>
  );

  if (files.length === 0) {
    const where = multi ? "any of the task's repos" : "this worktree";
    return (
      <>
        {summaryBar}
        {unlinkedBanner}
        <div className="empty">
          <h2>
            {unlinked.length === task.checkouts.length
              ? "Nothing git can read"
              : pin
                ? "Nothing in this commit"
                : scope === "uncommitted"
                  ? "Nothing uncommitted"
                  : "No changes yet"}
          </h2>
          <p>
            {unlinked.length === task.checkouts.length
              ? "This is not a clean worktree: git has lost track of it, usually because its repository was deleted or cloned again. The files are still in the task folder. Once the folder is linked to its repository again, its changes show up here."
              : pin
                ? "That commit did not touch any files (or they are no longer in this worktree)."
                : scope === "uncommitted"
                  ? `The working tree is clean in ${where}. Switch to Whole branch to see what has been committed.`
                  : `Nothing differs from where this branch started in ${where}. Once an agent edits files they show up here.`}
          </p>
          <button className="ui-button" onClick={() => void load()}>
            Refresh
          </button>
        </div>
        <div className="review-tray">
          <div className="review-tray-group" title="What the list is measuring">
            {scopeTabs}
          </div>
          {commitPicker}
          <div className="spacer" />
        </div>
      </>
    );
  }

  return (
    <>
      {summaryBar}
      {unlinkedBanner}
      <div className="diff">
        <div className="diff-files" ref={filesRef} style={{ width }}>
          {groups.map((g) => {
            // A repo's own fold is keyed apart from its folders' (`repo:path`).
            const closed = multi && (shut[g.checkout.id] ?? false);
            return (
              <div key={g.checkout.id}>
                {multi && (
                  <div
                    role="button"
                    tabIndex={0}
                    aria-expanded={!closed}
                    className="diff-group"
                    onClick={() => setShut((c) => ({ ...c, [g.checkout.id]: !closed }))}
                    onKeyDown={pressKeys(() =>
                      setShut((c) => ({ ...c, [g.checkout.id]: !closed })),
                    )}
                  >
                    <span className={`chev${closed ? "" : " open"}`}>
                      <ChevronIcon />
                    </span>
                    {g.checkout.project_name}
                    <span style={{ color: "var(--faint)" }}>· {g.files.length}</span>
                  </div>
                )}
                {!closed && renderNodes(g.tree, 0, g.checkout.id)}
              </div>
            );
          })}
        </div>

        <div
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize the file list"
          aria-valuenow={width}
          aria-valuemin={FILES_MIN}
          aria-valuemax={FILES_MAX}
          tabIndex={0}
          className="diff-grip"
          title="Drag to resize"
          onKeyDown={(e) => {
            const by = gripMove(e);
            if (by === null) return;
            const next = Math.min(FILES_MAX, Math.max(FILES_MIN, width + by));
            setWidth(next);
            write("diffWidth", next);
          }}
          onMouseDown={(e) => {
            const startX = e.clientX;
            const startWidth = width;
            let next = width;
            // Only the list's style changes while dragging, as the sidebar's
            // grip does; the width is kept, and remembered, on the drop.
            dragGrip(
              e,
              (m) => {
                next = Math.min(FILES_MAX, Math.max(FILES_MIN, startWidth + m.clientX - startX));
                if (filesRef.current) filesRef.current.style.width = `${next}px`;
              },
              () => {
                setWidth(next);
                write("diffWidth", next);
              },
            );
          }}
        />

        <div className="diff-main">
          {/*
            The banners sit outside the scrolling region. Inside it they would
            slide away sideways when a long line is scrolled, which is the one
            direction a header has no business moving in.
          */}
          {hidden > 0 && (
            <div className="diff-more">
              Showing the first {LINE_BUDGET.toLocaleString()} lines.
              <button className="ui-button" onClick={() => setWholeFile(true)}>
                Show all {parsed.length.toLocaleString()}
              </button>
            </div>
          )}
          {multi && current && (
            <div className="diff-repo-banner">
              {current.repo} / {current.path}
            </div>
          )}
          {patchNote && <div className="diff-more">{patchNote}</div>}
          {offLine.length > 0 && (
            <div className="diff-offline">
              {offLine.map((d) => (
                <NoteCard
                  key={d.id}
                  note={d}
                  where={`L${d.line}`}
                  onEdit={(body) => editNote(task.id, d.id, body)}
                  onDrop={() => dropNotes(task.id, [d.id])}
                />
              ))}
            </div>
          )}
          <div className="diff-body">
            <div className="diff-lines">{linesView}</div>
          </div>
        </div>
      </div>

      <div className="review-tray">
        <div className="review-tray-group" title="What the list is measuring">
          {scopeTabs}
        </div>
        {commitPicker}
        <span className="review-tray-hint">
          {queued.length === 0
            ? "Click a line number to comment; shift-click another to cover the lines between"
            : agentPanes.length === 0
              ? `${queued.length} note${queued.length === 1 ? "" : "s"} queued · no agent running — Send will start one`
              : `${queued.length} note${queued.length === 1 ? "" : "s"} queued`}
        </span>
        <div className="spacer" />
        <div className="review-tray-actions">
          {agentPanes.length > 1 && (
            <label className="review-target">
              <span>Send notes to</span>
              <select
                className="ui-field"
                value={target}
                onChange={(e) => setTarget(e.target.value)}
              >
                {agentPanes.map((p) => (
                  <option key={p.id} value={p.id}>
                    {paneName(p)}
                  </option>
                ))}
              </select>
            </label>
          )}
          <button className="ui-button" onClick={() => void load()}>
            Refresh
          </button>
          <button
            className="ui-button"
            onClick={() => {
              dialog.clear();
              setCommitting(true);
            }}
          >
            Commit…
          </button>
          <button
            className="ui-button ui-button-primary"
            disabled={queued.length === 0}
            onClick={() => void send()}
            title={
              queued.length === 0
                ? "Add notes on line numbers first"
                : agentPanes.length === 0
                  ? installed.length === 0
                    ? "Install an agent CLI first"
                    : "No agent running — pick one to start with these notes"
                  : agentPanes.length > 1
                    ? `Send queued notes to ${targetName}`
                    : "Send queued notes to the agent"
            }
          >
            {agentPanes.length === 0 && queued.length > 0 ? "Start agent & send" : "Send to agent"}
            {queued.length > 0 && <span className="badge">{queued.length}</span>}
          </button>
        </div>
        <ErrorMessage>{tray.error}</ErrorMessage>
      </div>

      {starting && (
        <Modal
          title="Start an agent for these notes"
          onClose={() => !startingBusy && setStarting(false)}
          footer={
            <>
              <button
                className="ui-button"
                disabled={startingBusy}
                onClick={() => setStarting(false)}
              >
                Cancel
              </button>
              <button
                className="ui-button ui-button-primary"
                disabled={startingBusy || !startAgentId}
                onClick={() => void startAndSend()}
              >
                {startingBusy ? "Starting…" : "Start & send"}
              </button>
            </>
          }
        >
          <p
            style={{
              marginTop: 0,
              color: "var(--muted)",
              fontSize: "var(--type-ui-small-size)",
              lineHeight: 1.5,
            }}
          >
            Nothing is running in this task. Pick an agent to start — your {queued.length} queued
            note{queued.length === 1 ? "" : "s"} become its opening prompt.
          </p>
          <Field label="Agent">
            <select
              className="ui-field"
              value={startAgentId}
              onChange={(e) => setStartAgentId(e.target.value)}
              disabled={startingBusy}
            >
              {installed.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </select>
          </Field>
          <Field
            label="Start in"
            hint="The task folder sees every repo as a sibling folder. Pinning to one hides the others from the agent."
          >
            <select
              className="ui-field"
              value={startScope ?? ""}
              onChange={(e) => setStartScope(e.target.value || null)}
              disabled={startingBusy}
            >
              <option value="">
                The task folder
                {task.checkouts.length > 1 ? ` — all ${task.checkouts.length} repos` : ""}
              </option>
              {task.checkouts.map((c) => (
                <option key={c.id} value={c.id}>
                  Only {c.project_name}
                </option>
              ))}
            </select>
          </Field>
          <ErrorMessage>{dialog.error}</ErrorMessage>
        </Modal>
      )}

      {committing && (
        <Modal
          title={multi ? "Commit every repo with changes" : "Commit all changes"}
          onClose={() => {
            if (!commitBusy) setCommitting(false);
          }}
          footer={
            <>
              <button
                className="ui-button"
                disabled={commitBusy}
                onClick={() => setCommitting(false)}
              >
                Cancel
              </button>
              <button
                className="ui-button ui-button-primary"
                disabled={commitBusy || !message.trim()}
                onClick={() => void commit()}
              >
                <BusyLabel busy={commitBusy} idle="Commit" working="Committing…" />
              </button>
            </>
          }
        >
          <Field
            label="Message"
            hint={
              multi
                ? `Stages and commits in each of the ${groups.length} repos that changed, under this one message.`
                : "Stages every change in the worktree, then commits."
            }
          >
            <textarea
              className="ui-field"
              rows={4}
              autoFocus
              value={message}
              onChange={(e) => setMessage(e.target.value)}
              placeholder={
                task.issue_key ? `${task.issue_key}: ${task.name.replace(/^\S+\s/, "")}` : task.name
              }
            />
          </Field>
          {multi && (
            <div className="muted">{groups.map((g) => g.checkout.project_name).join(", ")}</div>
          )}
          <ErrorMessage>{dialog.error}</ErrorMessage>
        </Modal>
      )}
    </>
  );
}
