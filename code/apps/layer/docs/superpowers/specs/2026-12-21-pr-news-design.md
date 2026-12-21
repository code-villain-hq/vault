# Pull request news goes to the task's agent

Second of three (see `2026-12-21-decisions-design.md`). Builds on it: a pending
decision is only known from `hand_back`. Slack replies are the third.

**Status:** approved 2026-12-21.

## Why

"Tell the agent to check the PR since someone has reviewed it, or there are
conflicts or failing checks" is the second most common reason to open a task.
Layer already shows all of it, but sends it only when **Feedback → agent** is
pressed.

**Failure would be:** an agent interrupted, told the same thing twice, told of
something already fixed, or given orders by a stranger on a public repository.

## What the user sees

Someone reviews a pull request. Its agent, idle, gets the same message **Feedback
→ agent** sends, and the task goes to Working. Nothing to press. The pull
request's card says "Sent to Claude Code 2 min ago: 3 review threads and 1
failing check". The button stays, for picking by hand.

## Rules

1. **What is news:** an unresolved thread, a review with a body or asking for
   changes, a comment, a failed check, a conflict with the base. As the picker
   preselects (PR-6): not resolved, outdated, your own or sent before. Conflicts
   are new to that message.
2. **Bots:** a review thread by a bot the user approved in Settings is sent,
   since those have to be answered too. None is approved by default, and a
   thread with a word from any other bot waits in the picker: being a bot
   account does not mean anyone vouches for it. A bot's comment on the pull
   request as a whole is not sent. A failed check from an app that is neither
   GitHub Actions nor approved goes as its name and link only.
3. **Strangers:** only what is written by an owner, member or collaborator of
   the repository, or by a review app, is sent. Anyone can comment on a public
   repository, and an agent acts on what it is told. The rest waits in the picker,
   marked "not a collaborator". A thread with a stranger's comment in it waits
   whole.
4. **When:** to an idle agent at the next look. To one that works, once its
   turn ends. Never to one asking permission, waiting for a decision, out of
   budget, on a loop, or with text half typed in its box.
5. **Just before sending:** read the pull request again. Send only what is still
   open and unsent on its current head. A check or conflict counts for the head
   it was seen on; if that moved, wait for the new checks. While checks still
   run, wait for them, so a review and its failing checks go as one message.
   Comments do not wait more than 10 minutes for that.
6. **Once:** everything found in a task, over all its pull requests, goes as one
   message. A thread is new again when someone answers in it, a check when it
   fails on a new commit, a conflict on a new commit.
7. **Which agent:** the one that worked in the pull request's checkout or, with
   none, in the task, last. With no agent running nothing starts: the task
   says so in Needs you, as now.
8. **Not going in circles:** the same check failing on three commits in a row
   after being sent is not sent a fourth time. It goes to Needs you.
9. **Not at all:** tasks left alone, epics, review tasks, merged or closed pull
   requests, and pull requests by someone else.
10. **At first:** what is there when this starts is not sent, or every old
    comment would go out at once. It waits in the picker.
11. **The Henchman** is not told of news Layer sends itself; it would send its
    own version. It still hears of the rest: can merge, merged, no agent
    running, stuck in circles.
12. **A switch**, "Send pull request feedback to agents", in Settings. On.

## Approaches

- **A. The backend sends it, over the button's own code (picked).** One text and
  one list of what was sent. Works with the window hidden and without a Henchman.
  Costs moving the picker's choosing, and its "sent before" list, from the window
  to the backend.
- **B. Leave it to the Henchman.** It hears of pull requests already. But it costs a
  turn for each, writes its own version, and does nothing when not running.
- **C. The window presses its own button.** Least code, but it stops while the
  window is hidden, which is when it matters.

## Left to the builder

The choosing is one Rust function giving each item a key and why it is not
preselected; the picker shows that. The existing sweep (every 5 minutes) also
runs without a Henchman when the switch is on. `authorAssociation` is added to
the GraphQL reads. The list of what was sent is kept with the task and takes over
the window's old list once.

## How it will be checked

Tests for each rule. A real run on a private scratch repository with Claude
Code and OpenCode: a review while idle, one while working, a failing check, a
conflict, and a comment resolved before it is sent.
