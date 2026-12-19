# Learn to spend less

## Why

Every agent session in a repository pays again for what earlier sessions
already found out: the same command spelt wrong and then right, the same
tools sent with every request and never used, the same failing loop run
twenty times. Layer sees all of these sessions, for every repository and,
through the workspace, for the whole team. It throws that experience away.

TokenEconomizer (Microsoft Research and UC Berkeley, MIT,
github.com/microsoft/TokenEconomizer, arXiv 2610.22732) learns from a
repository's past sessions with three mechanisms. On 277 SWE-Bench tasks it
cut the mean cost by 18–31% over five agent and model pairs. Pass@1 stayed
within about 1.5 points of the default. Its ablation, for Claude Code with
Sonnet 5 and Opus 4.8 (cost change, each mechanism alone):

| Mechanism | Sonnet 5 | Opus 4.8 |
|---|---|---|
| Tool pruning | −13.2% | −17.7% |
| Micro-skills | −11.8% | −14.3% |
| Loop guard | −7.1% | −5.4% |
| All three | −23.6% | −30.9% |

(Read from a summary of the paper's HTML, not checked against the PDF.)

Layer does the same three things, with the same rules and thresholds. It
does not install the plugin. Layer already launches every agent, receives
its hooks and keeps per-repository notes. That gives it things the plugin
does not have:

- It decides each launch's tools. It never writes deny rules into the
  user's repository.
- What it learns is shared through the workspace, so a team learns faster
  than one person.
- A stuck turn becomes "needs you" on the pane, with a banner and a Stop
  button. It is not a line that the model is asked to repeat.

## What changes

1. **Cost per run.** Layer reads each session's token use from the agent's
   own transcript and prices it with cache pricing. The run log shows the
   result per run and per repository. Until this exists, nothing below can
   show what it saves.
2. **Session folding.** When a session ends, Layer reads its transcript
   into one shape: prompts, tool calls, commands and their outcomes, edited
   files and usage. This is TokenEconomizer's `trace` and `fold`.
3. **Tool pruning.** For each repository, Layer counts which tools sessions
   load and never use. A tool that goes unused over 10 prompts across at
   least 2 sessions, or over 5 sessions, is left out of later launches. The
   person's own tools are never left out. One click gives a tool back.
4. **Learned facts (micro-skills).** From folded sessions, Layer forms
   facts with no model call: a form that failed and then worked, a host
   that always refuses, a probe that always comes back empty, a test label
   that loads only when rewritten, an environment variable that a later run
   sets. A fact goes into the task context once 3 sessions confirm it, and
   is retired when sessions contradict it. A model proposer runs every 3
   sessions, on Haiku through Claude Code on this Mac. Facts are repo notes
   of a new kind, "learned".
5. **Loop guard.** Layer follows each turn one tool call at a time. It
   learns how long a good turn in this repository runs (the envelope). It
   asks a judge only when a turn shows signs of trouble. A stuck turn gets
   one redirect in its context. If it is still stuck, the pane shows "needs
   you".
6. **An honest comparison.** A set share of launches (1 in 5 by default)
   runs with all of this off. The run log compares the two groups per
   repository, so the savings are measured on our own work and not taken
   from the paper.

Claude Code first, because it is most of the work done in Layer, then
Codex, then Copilot CLI. Each mechanism has its own switch in Settings →
Agents.

## Requirements this changes

- **MEM-1**: a learned fact is saved without asking. Instead it needs
  evidence from 3 sessions and passes a lint, and it shows in the Notes
  list where it can be forgotten. A forgotten fact is never formed again.
  This is the main safety question; see `design.md`.
- **MEM-4**: active learned facts go into the task context, under their
  own cap.
- **STATE-1** and the hook rule ("a hook can never fail or block the
  turn"): the PostToolUse hook prints the app's answer, which can carry a
  redirect. It still fails open. If the app does not answer in 2 seconds,
  the hook prints nothing and exits 0.
- **RUN-***: a run records its tokens, cost and whether it was held out.
- A new section in `docs/features.md`, "Spending less", with ECON-*
  requirements.

## Not in this change

- Prompt compression, response caching, or choosing the model for the
  agent itself. TokenEconomizer measured fixed strategies like these (RTK,
  RepoMap) at about 1% savings.
- OpenCode, Gemini, Pi, omp and agents over ACP. They come after the
  holdout shows real savings on Claude Code.
