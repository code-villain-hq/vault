# Tasks

Each phase is one or more commits that work on their own. The order
follows the ablation: measure, then the biggest lever first.

## 0. Measure (before anything saves)

- [x] ECON requirements for cost per run in `docs/features.md`; RUN-*
      updated.
- [ ] `economy/trace.rs`: Claude Code transcript reader, with fixtures.
- [x] `economy/pricing.rs`: prices with cache read and write.
- [ ] The run log records tokens and cost. The Runs view shows cost per
      prompt per repository.
- [ ] Check: does `permissions.deny` in `--settings`, or
      `--disallowedTools`, take a tool's schema out of the request? How
      much of Layer's MCP server is deferred?
- [ ] Run for a week to get a baseline.

## 1. Fold and tool pruning (Claude Code)

- [ ] The `Evidence` synced record (migration, domain, rules, guest view,
      `gen:types`). It is kept by remote key, like notes.
- [ ] Folding on exit, SessionEnd and `/clear`, off the main thread. Missed
      ends are folded at the next launch.
- [ ] History import of the last 30 days, with no model call.
- [ ] Tool streaks, the protected set, and the deny list in the launch's
      settings file. Layer's own MCP tools are offered per repository.
- [ ] Resume keeps its tool set within 60 minutes.
- [ ] "Tools left out" in the pane menu, with Give back.
- [ ] The holdout draw on each launch, and the two groups compared in
      Runs.

## 2. Learned facts

- [ ] MEM-1 and MEM-4 changed; `kind: learned` on notes.
- [ ] `observe.rs` (segments, intent, form, error classes) with the GENERIC
      vocabulary.
- [ ] The five free fact families, the lifecycle, the firing gate, the
      lint and the cap.
- [ ] Learned facts in the task context and the Notes list, with their
      evidence and Forget.
- [ ] The proposer every 3 sessions (Haiku one-shot), with detectors that
      the host checks.

## 3. Loop guard

- [ ] The PostToolUse hook prints the app's answer (2 s, fails open).
      STATE-1 changed.
- [ ] Transcript tailing per pane, `SpiralState` and edits made through the
      shell.
- [ ] The envelope from turns that ended green, the gate, the backstop.
- [ ] The judge as a detached Haiku one-shot. The redirect goes on the next
      call.
- [ ] "Still stuck" becomes "needs you", with the reason and a banner.

## 4. More agents

- [ ] Codex: rollout reader, capability packages with `-c`, hook answers.
- [ ] Copilot CLI: MCP servers left out, hook answers.

## Done means

- [ ] Each phase: `bun run check`, the mock harness for UI, and what was
      not verified listed in the commit.
- [ ] After phase 3: the holdout shows the cost per prompt per repository
      with and without, on our own work. That number, not the paper's,
      says whether this stays on.
