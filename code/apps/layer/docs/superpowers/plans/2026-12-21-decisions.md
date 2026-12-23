# Decisions, one card at a time: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every agent says why it stopped, every task shows it in words, and what needs the user is answered one card at a time.

**Architecture:** A `hand_back` MCP tool stores what the agent says on its pane, beside `loop_said`, and in its `SavedPane`. A pass on the attention thread asks an agent that stopped without one, once. The frontend derives each task's mode and one list of cards from panes, the lair and merged tasks.

**Tech Stack:** Rust (Tauri 2), React 19, zustand, `bun test`.

**Spec:** `docs/superpowers/specs/2026-12-21-decisions-design.md`

## Global Constraints

- Paths are from `code/apps/layer`. `T/` means `src-tauri/src/`.
- Requirements go in `docs/features.md` in the same commit as the code: HAND-1 (tool), HAND-2 (what's next), HAND-3 (modes), HAND-4 (cards), HAND-5 (answers), a new section; HEN-5, HEN-9 and HEN-13 amended.
- States: `done`, `waiting`, `decision`. At most 4 options. Ask after 2 minutes, at most 3 agents at once, never twice in a row.
- Mode words: `Decide:`, `Allow:`, `Waiting:`, `Done:`, `Working`, `Stopped:`.
- No panics outside tests; blocking work through `commands::blocking`; new config fields `#[serde(default)]`; no `setInterval`; colours only from tokens.
- New Rust goes in new files: `pty.rs` (1355 of 1360 lines) and `config.rs` (674 of 675) have no room. Raise a ceiling only for the field and call sites, and say so in the PR.
- Rust with `-j 2` and `--test-threads=2`. Checks per task: `cargo clippy -j2 -p villain-layer --all-targets -- -D warnings`, that task's tests, `node_modules/.bin/vp check`, `bun scripts/guard.ts`.
- Known failures in a shell started by Layer, unrelated: the two `lower_priority` tests in `pty`.

## Review Focus

1. The agent moved on, or asked something else, before the answer was sent: nothing is sent and the card says so. (Task 5)
2. Two agents in one task each have a decision: two cards, each answering its own agent. (Task 4)
3. An empty question, five options, or a page of text: refused, telling the agent what to fix. (Task 1)
4. Typing "1" or "s" in the answer field: it is text, not a shortcut. (Task 6)
5. The list changes while a card is being answered: the card and the typed text stay put. (Task 4, 6)

---

### Task 1: The hand-back and its tool

**Files:** Create `T/hand_back.rs`, `T/pty/hand_back.rs`, `T/commands/hand_back.rs`. Modify `T/pty.rs` (field on `PaneInfo` after `loop_said`; `take_report`), `T/mcp.rs` (list and dispatch), `T/commands/mod.rs`, `T/lib.rs`, every `PaneInfo { … }` literal, `src/lib/types.ts`, `docs/features.md`, the tool table MCP-5 names.

**Interfaces, produces:**

```rust
#[serde(rename_all = "snake_case")]
pub enum HandState { Done, Waiting, Decision }
pub struct HandOption { pub label: String, pub detail: Option<String> }
pub struct HandBack {
    pub id: String,              // uuid, names this one for its answer
    pub state: HandState,
    pub text: String,            // what was done / waited for / the question
    pub background: Option<String>,
    pub options: Vec<HandOption>,
    pub suggested: Option<usize>, // index into options
    pub why: Option<String>,
    pub at: Timestamp,
}
impl HandBack { pub fn from_args(args: &Value, now: Timestamp) -> Result<HandBack> }
// PaneInfo gains: pub hand_back: Option<HandBack>
impl PtyManager { pub fn set_hand_back(&self, id: &str, h: Option<HandBack>) -> Result<()> }
```

Tool `hand_back`: `state`, `text` required; `background`, `options` (`[{label, detail}]`), `suggested` (1-based), `why`. Offered to and accepted from an agent pane in a task; refused for a chat, a routine's run, a shell or no pane. Reply: `{"told": true, "next": "End your turn now."}`.

Limits: `text` 500 characters, `background` 1200, `why` 300, label 80, detail 200. Over a limit is refused, naming the field and the limit; never cut, since a cut question can read as a different one.

- [ ] **Step 1: Write failing tests** in `T/hand_back.rs`:
  - `a_question_nobody_could_answer_is_refused`: blank `text`; `decision` with one option; five options; `suggested: 3` of 2 options; `text` of 501 characters. Each `is_err()`, and the message names the field.
  - `a_decision_may_have_no_options`: `Ok`, `options` empty (answered in words).
  - `done_and_waiting_take_no_options`: error naming `options`.
  - `suggested_counts_from_one_for_the_agent`: `suggested: 1` gives `Some(0)`.
- [ ] **Step 2: Write failing tests** in `T/pty.rs` beside `what_a_loop_said_goes_once_the_agent_works_again`:
  - `a_hand_back_outlives_the_rest_of_its_own_turn`: reported Working, set, `take_report(Working)`, `take_report(Done)`: still `Some`.
  - `a_hand_back_goes_when_the_agent_starts_again`: after `Done`, `take_report(Working)`: `None`. The same after `Idle`.
- [ ] **Step 3: Run** `cargo test -j2 -p villain-layer --lib hand_back`. Expected: does not compile.
- [ ] **Step 4: Implement.** In `take_report`, clear only when the new activity is `Working` and the one before was `Done` or `Idle`.
- [ ] **Step 5: Run again.** Expected: pass. Run the task's checks.
- [ ] **Step 6: Commit** "Agents can say why they stopped: done, waiting, or a decision for you."

### Task 2: Kept across a restart

**Files:** Modify `T/config.rs` (`SavedPane.hand_back: Option<HandBack>`), `T/commands/panes_restore.rs` (`record` keeps it like `on_loop`; `put_back` sets it on the new pane; the waiting-pane view carries it), `T/commands/hand_back.rs` (writes it), the `SavedPane { … }` literals, `src/lib/types.ts` (`WaitingPane.hand_back`).

**Produces:** `pub(crate) fn keep(state: &AppState, pane_id: &str, h: Option<HandBack>)`, setting the pane and its saved record together, writing the config only on a change.

- [ ] **Step 1: Failing tests** in `panes_restore.rs`: `a_pane_recorded_again_keeps_what_it_handed_back`; `a_hand_back_reads_from_the_config_it_was_written_to` (serde round trip, and a `SavedPane` without the field reads as `None`).
- [ ] **Step 2: Run, expect failure. Step 3: Implement.** A hand-back cleared in `take_report` is dropped from its saved record by the attention pass (Task 3), since a report runs under the pane's lock.
- [ ] **Step 4: Run, expect pass; checks. Step 5: Commit** "What an agent handed back survives a restart."

### Task 3: "What's next?"

**Files:** Create `T/commands/whats_next.rs`. Modify `T/attention.rs` (one call per pass), `T/commands/henchman_feed.rs`, `T/commands/task_context.rs`, `docs/features.md`.

**Produces:**

```rust
#[derive(Default)] pub struct WhatsNext { /* asked, primed, stopped since */ }
impl WhatsNext { pub fn pass(&mut self, app: &AppHandle, state: &AppState, panes: &[(PaneInfo, bool)], skip: &HashSet<String>) }
fn due(&mut self, panes: &[&PaneInfo], skip: &HashSet<String>, now: Timestamp) -> Vec<String> // pure, tested
pub const ASK: &str
```

`ASK`, exact copy: `[villain-layer · what's next] You stopped without saying why. If steps of your plan are left, go on. Otherwise call hand_back on villain-layer: done, waiting (for whom or what), or a decision only the user can make, with options. If you don't have that tool, say it in one line.`

`skip` holds panes on a loop, driven by an epic's chat, left alone, a quiet routine's, and in tasks where `merged_tasks::read(prs_seen) == Read::Merged`.

- [ ] **Step 1: Failing tests** on `due`:
  - `an_agent_that_stopped_without_a_word_is_asked_after_two_minutes_and_once`: not at 119 s; asked at 120 s; not again when that turn ends without a hand-back; asked again only after a turn the user started.
  - `one_you_looked_at_is_left_to_you`: activity `Idle`, never asked.
  - `agents_idle_when_layer_started_are_not_asked`: the first pass only records.
  - `at_most_three_are_asked_at_a_time`: five due gives three; the rest once those stop working.
  - `chats_shells_skipped_panes_and_ones_that_handed_back_are_not_asked`.
- [ ] **Step 2: Run, expect failure. Step 3: Implement.** Send with `hand_over`; a failed send is not counted as asked.
- [ ] **Step 4: Henchman.** Failing test in `henchman_feed.rs`: `a_decision_is_the_users_and_is_not_told_to_the_henchman`; a `done` or `waiting` one is told, with its text. An agent in a task without a hand-back is told only after it was asked. Implement, and take "say go on" for agents in tasks out of its instructions.
- [ ] **Step 5: Context.** Failing test in `task_context.rs`: `the_context_says_how_to_stop`: contains `hand_back` and `is not a decision`. Add a "When you stop" section: call `hand_back` last; what the ticket, the code or plain sense settles is not a decision; give the background, since the user has not read your conversation; suggest one option.
- [ ] **Step 6: Run, expect pass; checks. Step 7: Commit** "Layer asks an agent that stopped without a word what is next."

### Task 4: Modes and the list of cards

**Files:** Create `src/lib/modes.ts`, `src/lib/cards.ts`, `scripts/modes.test.ts`, `scripts/cards.test.ts`. Modify `src/lib/derive.ts` (`needsYou`: a pane that handed back `done` or `waiting` does not), the same rule in `T/attention.rs` `waiting`, `src/lib/lair.ts` and `sort` in `T/commands/henchman_tools.rs` (they must agree), `src/components/sidebar/TaskRow.tsx`, `src/components/AgentsView.tsx`, `src/components/henchman/Lair.tsx`, `src/App.tsx`.

**Produces:**

```ts
type ModeKind = "decide" | "allow" | "stopped" | "working" | "waiting" | "done";
interface Mode { kind: ModeKind; word: string; text: string }
function paneMode(p: PaneInfo): Mode | null;            // null: shell, exited, never prompted
function taskMode(panes: PaneInfo[]): Mode | null;      // first in the order of ModeKind
type Card = { id: string; key: string; title: string } & (
  | { kind: "decision"; pane: PaneInfo | WaitingPane; hand: HandBack }
  | { kind: "permission" | "budget"; pane: PaneInfo }
  | { kind: "need"; need: HenchmanNeed } | { kind: "plan"; run: RoutineRun }
  | { kind: "held"; row: MergedRow } | { kind: "backlog"; rows: MergedRow[] }
  | { kind: "finish"; task: TaskView } | { kind: "stopped"; waiting: Waiting });
function cards(from: CardSources): Card[];              // Needs you, in its order; length is the count
function current(cards: Card[], id: string | null, skipped: string[]): Card | null;
```

- [ ] **Step 1: Failing tests.** `modes.test.ts`: each kind gives its exact word; a hand-back while still `working` reads Working, not Decide; a task with one agent working and one deciding reads Decide. `cards.test.ts`: two decisions in one task are two cards; oldest decision first; `waiting` and `done` make none; the Needs you count equals `cards(...).length`; `current` keeps its id when the list changes around it; skipped ones come back last, and when all are skipped the first skipped is shown.
- [ ] **Step 2: Run** `bun test scripts/modes.test.ts scripts/cards.test.ts`, expect failure. **Step 3: Implement**, with `Lair.tsx` and `App.tsx` reading `cards`.
- [ ] **Step 4: Show modes.** A line under the branch in `TaskRow`, one line with the full text on hover; the state column in `AgentsView`; the row text in the lair.
- [ ] **Step 5: Run all of** `bun test scripts`, expect pass; checks. **Step 6: Commit** "Every task says what it needs: a decision, a permission, or nothing yet."

### Task 5: Sending an answer

**Files:** Modify `T/commands/hand_back.rs`, `T/lib.rs`, `src/lib/api-tickets.ts`.

**Produces:** `#[tauri::command] async fn answer_decision(app, pane_id: String, hand_id: String, answer: String) -> Result<()>`; `api.answerDecision(paneId, handId, answer)`; pure `fn message(h: &HandBack, answer: &str) -> String`.

Message, exact copy: `[villain-layer · from the user] You asked: "{text}" The answer: {answer}`

- [ ] **Step 1: Failing tests:** `an_answer_carries_the_question_it_answers`; `an_answer_to_a_question_the_agent_moved_on_from_is_refused` (another id, or no hand-back: error "It has moved on since it asked. Nothing was sent."); `an_empty_answer_is_refused`; `a_second_answer_to_the_same_question_is_refused`.
- [ ] **Step 2: Run, expect failure. Step 3: Implement.** Take the hand-back before sending, and put it back if sending fails. A conversation (ACP) that exited or was not put back is reopened first, since it queues prompts. A terminal one is refused with "Open it to answer: its terminal has closed.", because nothing says when a resumed terminal is ready for text.
- [ ] **Step 4: Run, expect pass; checks. Step 5: Commit** "An answer goes to the agent that asked, or not at all."

### Task 6: The cards

**Files:** Create `src/components/henchman/Cards.tsx`, `src/styles-cards.css`, `src/__mock__/cards.ts`. Modify `HenchmanView.tsx` (cards in place of the conversation), `Lair.tsx` (the **Answer** button), `docs/testing.md` (`?cards=1`).

**Produces:** `function CardsView({ onClose }: { onClose: () => void })`; `function shortcut(e: { key: string; typing: boolean; mod: boolean }, options: number): { pick: number } | "skip" | "open" | "close" | null` in `src/lib/cards.ts`.

- [ ] **Step 1: Failing test** in `cards.test.ts`: `shortcut` gives `{pick: 0}` for "1"; null for "3" with 2 options; null for "1", "s" and "o" while typing or with a modifier; "close" for Escape when not typing.
- [ ] **Step 2: Run, expect failure. Step 3: Implement** the card as the spec draws it: key and title, place in the list, who asks and since when, question, background, numbered options with the suggested one marked and why, answer field, Skip, Open task. Typed text is kept per card id. After an answer the next card shows at once; a refused one comes back with the reason. With none left: "Nothing needs you."
- [ ] **Step 4:** Permission cards for a conversation show the agent's own options (from `acp_view`) and answer with `acp_answer`; a terminal's shows Open. The other kinds have the buttons their lair rows have.
- [ ] **Step 5: Click through** `/mock.html?cards=1` at 900×600 and full size: pick by click and key, type, skip, open, a refused answer, an emptied list. Check `__mock.calls` and the console.
- [ ] **Step 6: Run** `bun test scripts`, `bun run build`, checks, the full Rust tests. **Step 7: Commit** "Answer what your agents need one card at a time."

### Task 7: Try it for real, then the pull request

- [ ] **Step 1:** With the dev build and its own profile, have one Claude Code and one OpenCode terminal agent hand back a decision; answer from the card; check the agent goes on. Then have one stop without a word and see it asked once.
- [ ] **Step 2:** Rebase on `origin/main`, or on the merged-tasks branch while it is open. Full checks again.
- [ ] **Step 3:** Push to the fork and open the pull request, saying what was not checked and that it contains the merged-tasks commit until that lands.
