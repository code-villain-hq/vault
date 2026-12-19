# Design: learn to spend less

TokenEconomizer's source was read at commit 7cdeb26 (2026-12-18). The
names in brackets are its modules, so each part here can be compared with
the code it comes from. It is MIT, so the port names it in its module docs.

## Port, don't install

Running TokenEconomizer itself next to Layer was considered and rejected:

- It writes deny rules into the repository (`.claude/settings.local.json`,
  `.codex/config.toml`). Layer never writes into a worktree or the user's
  own agent settings (AGENTS.md, "Worktrees belong to the app's copy").
- It is Python, with state in `~/.tokeneconomizer`. Layer would need a
  Python runtime, and the learning would stay on one Mac.
- Its hooks and Layer's would both run on every tool call.

So the mechanisms are ported to Rust, in `src-tauri/src/economy/`. Only the
parts listed below are ported, with TokenEconomizer's thresholds and
without re-tuning them. Its tests are the source for ours: the shapes in
`tests/test_observe_*`, `test_envfacts*`, `test_loopguard_*` and
`test_microskills_forget` become Rust tests that read like sentences.

## 1. Reading a session (`trace/claude.py`, `trace/codex.py`)

The SessionStart payload, which Layer already keeps (PANE-14), names the
session and its `transcript_path`. Codex writes rollouts under
`~/.codex/sessions`. `economy/trace.rs` reads one transcript into a
`Session`:

- prompts, in order;
- tool calls: name, a shell command split into segments, the exit status
  and a normalized first error line, and the files edited (including
  through the shell: `sed -i`, redirects, `tee`, `patch`, inline Python,
  as in `shell_edits.py`);
- usage per request: input, output, cache read, cache write (5 min and 1 h);
- the tools loaded: the catalog in the first request's tool list, so
  pruning knows what was sent and not only what was used.

Transcripts are internal to each CLI and change between versions. The
reader is pinned by fixtures taken from the versions it was tried on. An
unreadable transcript is recorded as unreadable, and nothing is learned
from it. It never stops a fold.

## 2. Cost (`ledger.py`, `pricing.py`)

`economy/pricing.rs`: a price table per model, with cache read and write
priced on their own, because most tokens in a session are cached re-reads.
The plan's limits (LIMIT-*) are percentages and cannot be used as cost.
Cost is in dollars at list price, so two runs can be compared even when
someone is on a subscription. The run log (`runs.rs`) gets `tokens`,
`cost` and `held_out` on each run. Layer's own model calls (the judge and
the proposer) are charged to the run they served, as TokenEconomizer does,
so the savings it reports are net.

The holdout: each launch draws held-out with a probability from Settings
(default 1 in 5). A held-out launch gets no pruning, no learned facts and
no loop guard, but is still folded, so it keeps teaching. The Runs view
shows cost per prompt for each repository in both groups, and the
difference once each has 20 runs.

## 3. Folding (`plugin/fold.py`)

When a pane's agent exits, or a SessionEnd or `/clear` arrives, the session
is folded off the main thread (`commands::off_runtime`): read, then handed
to each mechanism's `after_session`. A session that was never seen to end
is folded at the next launch in its repository. One repository folds one
session at a time.

Evidence is kept per repository by its remote key, as notes are (MEM-7),
in a new synced record `Evidence`: tool streaks, fact candidates and their
confirmations, and the envelope's samples. The whole team's sessions then
feed one store. A repository with no `origin` keeps its evidence on this
Mac.

History import (`plugin/history.py`): the first time a repository has no
evidence, its last 30 days of Claude Code sessions in
`~/.claude/projects/` are folded with no model call, oldest first. This
gives a repository a head start instead of three weeks of waiting.

## 4. Tool pruning (`toolprune/stage.py`, `tools.py`, `codex.py`)

Per repository and agent, each loaded tool has an unused streak (prompts
and sessions) that a single use resets. A tool is left out once it has gone
unused over 10 prompts across at least 2 sessions, or over 5 sessions
(NotebookEdit: three times as long). Never left out, whatever the evidence:
AskUserQuestion, plan mode, Task and sub-agents, the web tools
(`PROTECTED_TOOLS`), and any tool ever seen in use here.

How it is applied, per CLI. This is where Layer is simpler than the plugin:

- **Claude Code**: the launch's `--settings` file, which Layer already
  writes, gets `permissions.deny` entries. Nothing in the repository
  changes.
- **Codex**: capability packages switched off with `-c`, at most two
  demoted per session, and a single use protects one for good.
- **Copilot CLI**: whole MCP servers left out of the launch's MCP config.
- **Layer's own MCP server**: its tools are listed per launch, so a tool
  that is unused here (Jira tools in a repository with no Jira project,
  the browser tools) is simply not offered.

The prompt cache: a conversation resumed with a different tool set writes
its whole history to the cache again. A resume (`--continue`,
`--resume`, PANE-14) keeps the tool set it started with if it was active in
the last 60 minutes (`toolprune_quiet_minutes`). A new conversation gets
the current list.

The pane shows "7 tools left out" in its header menu, with each tool and
a "Give back" button. A tool that is given back is never left out again.

To check in phase 0: Claude Code defers MCP tool schemas behind tool search
once there are many. If it does that for Layer's server, leaving out those
tools saves less than the numbers above. The first request's
`cache_creation_input_tokens` before and after shows how much it saves.

## 5. Learned facts (`microskills/observe.py`, `envfacts.py`, `lifecycle.py`, `distiller.py`)

**Observe.** Each shell command is split into segments and classified by
intent (test, interpreter, build or check, package tool, fetch, VCS probe)
and by form (how it was spelt). Its outcome is read from the output as an
environment error class, or as a sign that tests ran. The vocabulary is
TokenEconomizer's `GENERIC`, which covers every ecosystem at once.

**Propose, free.** The five families: form repair, boundary, empty probe,
arg repair and env value.

**Propose, paid.** Every 3 sessions, after the 2nd, 5th, 8th and so on, a
Haiku one-shot (`oneshot.rs`, Claude Code on this Mac) reads a
language-neutral digest of the recent sessions and proposes facts. Each
fact comes with a detector, and the host checks the detector against the
sessions. A fact that its own detector does not find in the evidence is
dropped.

**Keep or retire.** A candidate becomes active after confirmations on 3
sessions. For a fact about the code, these must be sessions that edited
different files. It retires on contradiction: for a command-spelling fact,
2 contradicting sessions in a row. It is injected only while the failure it
prevents keeps occurring, or keeps being prevented, in at least 40% of the
sessions that exercise it (over at least 4).

**Inject.** Active facts are kept apart from notes, in this Mac's
`economy.json` beside the tool evidence, and given per launch as one
`--append-system-prompt=` argument, under a cap of their own (20 facts,
1,500 characters per repository). Decided while building it, instead of
notes with `kind: learned` in the task's `CLAUDE.md`/`AGENTS.md`: the task
context is written once per task for every pane, so a held-out launch
could not go without, and a synced note would let one Mac's evidence steer
a teammate's agents before the `Evidence` record exists. MEM-1 says
learned facts are not notes; MEM-4 is unchanged.

**Measured, Dec 19.** Folding this studio's 370 vault sessions (37,263
shell commands, 766 failed) found three faults in a literal port, now
fixed: a missing command printed by a script was blamed on the script's
own form; a build was "repaired" by any command sharing a word (`cargo
clippy` by `cargo fmt`); and forms starting with `cd …` depend on where
the shell happens to be. After that one true fact remained (`biome` only
as `bunx biome`), seen once in 118 build sessions, so the firing gate
rightly keeps it out. The free families will save little on repositories
whose agents rarely hit the same environment failure; the proposer is
where more would come from. A lint refuses any fact that
reads as completion or verification advice ("always run the tests before
you finish") or as an instruction beyond the repository's commands, paths
and environment.

**Safety, the MEM-1 change.** Today a note needs the user's yes because it
steers every later agent, and a ticket's text could plant one. A learned
fact needs evidence instead:

- the free families only learn the spelling of commands, hosts, variables
  and paths, from command output in sessions in this repository;
- 3 separate sessions must confirm it. One poisoned ticket is one session;
- the proposer's facts must be found by their own detector in that
  evidence;
- the lint and the cap limit what a fact can say;
- every learned fact is in the Notes list with the sessions that confirmed
  it. Forget retires it for good (`forget_learned_fact`, the `forgotten`
  set).

The remaining risk: a repository whose own scripts print misleading output
can teach a wrong spelling. The firing gate retires such a fact once
sessions contradict it.

## 6. Loop guard (`loopguard/turn.py`, `state.py`, `rules.py`, `envelope.py`, `judge.py`)

**Seeing each call.** Today `post_hook` throws away the PostToolUse
payload, because it can be megabytes. That does not change. On
PostToolUse, the app reads the lines that the transcript gained since the
last call (it knows the path from SessionStart), and folds the new calls
into the turn's `SpiralState`: edits per file, error outputs, verification
runs, repeats of an earlier failure.

**Answering.** For Claude Code, Codex and Copilot, the PostToolUse hook
changes from `-o /dev/null` to printing the response body. The app answers
`{}`, or once a redirect is due, `hookSpecificOutput.additionalContext`.
The curl timeout stays at 2 s and the hook still exits 0. A late, failed
or missing answer means no redirect, never a held-up turn. A judge's
verdict is never awaited in the hook. The judge runs on its own, and a
later call picks up the redirect it wrote.

**Deciding**, with TokenEconomizer's rules:

1. Nothing acts before the repository has an envelope: 5 turns that ended
   green, meaning the agent stopped on its own, was not stopped, and no
   check after its last edit failed. The envelope is a percentile of their
   length.
2. A free gate wakes the judge only on a sign of trouble (a repeated
   failure, or dense errors) after `min_turns` calls.
3. The judge (a Haiku one-shot) reads a digest of the turn and the prompt,
   and says stuck, productive or ambiguous, with a confidence. At ≥ 0.7
   stuck, the turn gets one redirect, and a new segment starts so that the
   agent has a fair window to recover.
4. The backstop: stuck and past 2.5× the envelope, on the strict stall
   rule, redirects without the judge. An unspent redirect always comes
   first.
5. Still stuck after the redirect: the pane goes to "needs you" with the
   reason ("still stuck after a redirect, 46 tool calls"), through
   `attention.rs`, with a banner if the window is away. Layer never stops
   the turn itself.

TokenEconomizer's known gap is carried over and stated: a turn that ran no
recognised check counts as green. A failed turn can then loosen the
envelope.

## Settings (Settings → Agents → Spending less)

| Setting | Default |
|---|---|
| Leave out unused tools | on |
| Learn facts about repositories | on (free facts); the proposer on |
| Step in on stuck turns | on |
| Compare against launches with all of this off | 1 in 5 |

Each setting also has a per-repository override in the Repos view, for a
repository where one of these gets in the way.

## What stays unverified until phase 0 runs

- Whether `permissions.deny` in a `--settings` file takes the tool's
  schema out of the request, or only refuses the call. If it only refuses,
  `--disallowedTools` is used instead. Either is checked by comparing the
  first request's cache write.
- How much of Layer's MCP server is already deferred by tool search.
- Which Claude Code and Codex versions' transcripts the reader handles.
- Whether the redirect changes a looping model's course. TokenEconomizer
  saw this only on provoked loops.
