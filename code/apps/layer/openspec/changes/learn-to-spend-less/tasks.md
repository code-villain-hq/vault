# Tasks

Each phase is one or more commits that work on their own. The order
follows the ablation: measure, then the biggest lever first.

## 0. Measure (before anything saves)

- [x] ECON requirements for cost per run in `docs/features.md`; RUN-*
      updated.
- [x] `economy/trace.rs`: Claude Code transcript reader, with fixtures.
- [x] `economy/pricing.rs`: prices with cache read and write.
- [x] The run log records tokens and cost (Usage and each run show it).
      Cost per prompt per repository waits for the holdout's numbers.
- [x] Check: does `permissions.deny` in `--settings`, or
      `--disallowedTools`, take a tool's schema out of the request? Both
      do, equally (25,191 → 22,030 on Haiku; 24,368 → 17,762 on Sonnet
      for 27 built-ins). Interactive sessions defer most MCP tools behind
      tool search, so those are not pruned.
- [ ] Run for a week to get a baseline.

## 1. Fold and tool pruning (Claude Code)

- [ ] The `Evidence` synced record (migration, domain, rules, guest view,
      `gen:types`). It is kept by remote key, like notes.
- [ ] Folding on exit, SessionEnd and `/clear`, off the main thread. Missed
      ends are folded at the next launch. (On exit: done.)
- [ ] History import of the last 30 days, with no model call.
- [x] Tool streaks, the protected set, and the deny list on the launch
      (`--disallowedTools=`, one argument; the shared hooks file is every
      pane's). Built-ins only for now.
- [ ] Resume keeps its tool set within 60 minutes.
- [ ] "Tools left out" in the pane menu, with Give back.
- [x] The holdout draw on each launch, and the two groups compared in
      Usage (the Cost tile's note).

## 2. Learned facts

- [x] MEM-1 changed: learned facts are not notes (kept in `economy.json`,
      given per launch; design §5). MEM-4 unchanged.
- [x] `observe.rs` (segments, intent, form, error classes) with the GENERIC
      vocabulary.
- [ ] The five free fact families, the lifecycle, the firing gate, the
      lint and the cap. Done: form repair, absent tool, boundary, and the
      rest. Left: empty probe, arg repair, env value.
- [x] Learned facts given at launch and in the Notes list, with their
      evidence and Forget.
- [ ] The proposer every 3 sessions (Haiku one-shot), with detectors that
      the host checks.

## 3. Loop guard

- [x] The PostToolUse hook prints the app's answer (2 s, fails open).
      ECON-6 (STATE-1 needed no change).
- [x] Transcript tailing per pane, `SpiralState` and edits made through the
      shell.
- [x] The envelope from turns that ended green, the gate, the backstop.
- [x] The judge as a detached Haiku one-shot. The redirect goes on the next
      call.
- [x] "Still stuck" becomes "needs you", with the reason and a banner.
- [x] Run against real Claude Code loops (Haiku, Dec 19). The answer
      reaches the model as a hook message. Replaying a 50-call loop first
      counted no failures, because `unittest | tail` exits 0. Once the
      output decided, the judge said stuck at call 16 (0.78) and the turn
      stopped at 29. Given live, the redirect made the agent stop guessing,
      look for the lost code, then give up and restore the file by itself.

## 4. More agents

- [ ] Codex: rollout reader, capability packages with `-c`, hook answers.
  - [x] Loop guard: calls read from the rollout's `item_completed`
        events (0.179), found by session id under the app's Codex folder;
        the answer as Claude Code's. Tried live: a PostToolUse answer
        reached the model as a developer message. Replayed a real
        546-call rollout: calls, commands and failures read.
- [ ] Copilot CLI: MCP servers left out, hook answers.
  - [x] Loop guard: calls read from `events.jsonl` (1.0.100), failed by
        exit code; the answer at the top level. Tried live: the model
        repeated a canary from a PostToolUse answer. Replayed a real
        347-call log.
  - [x] Facts and pruning: both learn from their logs as they end;
        Codex gets packages off by `-c` and facts as
        `developer_instructions`, Copilot `--disable-mcp-server` and its
        facts with the first prompt. Tried live: Codex 0.179 took the
        settings (collaboration's tools gone) and repeated a canary from
        the facts; Copilot 1.0.129 repeated one from the prompt hook.
- [x] Cost from Codex's `token_usage_record` (OpenAI's list prices) and
      Copilot's `session.usage_record` (its own AI credits), so the
      holdout measures them; the holdout compares each agent with itself.
- [ ] Checks the guard misses: `pnpm --filter … exec vitest`,
      `pnpm run check:ci` are not read as tests or a build (any agent).

## Done means

- [ ] Each phase: `bun run check`, the mock harness for UI, and what was
      not verified listed in the commit.
- [ ] After phase 3: the holdout shows the cost per prompt per repository
      with and without, on our own work. That number, not the paper's,
      says whether this stays on.
