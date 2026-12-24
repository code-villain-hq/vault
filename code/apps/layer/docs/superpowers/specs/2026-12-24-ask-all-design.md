# Closed and silent agents say what they need

## Why

The user still goes round their tasks asking "what's the status?". Three gaps,
seen on a real set of 126 tasks:

1. A launch puts back at most 12 panes (PANE-7). 45 agents were closed, and a
   later launch never opens them. News for them (NEWS, SLK) reaches nobody.
2. An agent that had stopped before Layer started is never asked why (HAND-2).
   11 open agents showed nothing.
3. Agents hand back `waiting` when it is the user they wait for, so the task is
   not under Needs you.

## Approaches

- **A. Put every agent back at launch.** Simple, and what PANE-7 was written
  to stop: dozens of agents at once froze the Mac.
- **B. Read the closed agents' transcripts and guess.** No turn is spent, but
  each CLI keeps its own format and a guess is not an answer.
- **C. Open a few at a time, ask or tell, and close again what Layer opened.**
  Chosen: the user agreed to a button that says how many first, and to
  reopening for news with care for the Mac's memory.

## Design

**The label.** `hand_back`'s text, the context file and the "what's next?"
question say that anything the user is next for is a decision.

**Ask all.** The Work overview gets "Ask what's next (56)" when agents in tasks
have stopped without saying why. Clicking it says how many are open and how
many closed, that each costs a turn, and asks. While it runs it says how many
are left, and Stop ends it: those already asked still answer.
Not counted: what HAND-2 leaves alone (left alone, an epic's chat, a routine's,
merged), an agent at work, asking or out of budget, and a closed one whose
conversation an open agent continues.

**Reopening.** One place opens closed agents for Layer, for Ask all, for pull
request news and for Slack replies:
- at most 3 that Layer opened are open at a time, one started per pass;
- none while macOS says memory is short, or at the pane limit: it waits, and
  Ask all says why;
- one that fails to open is not tried again for an hour.

**Closing again.** One Layer opened is closed again two minutes after it hands
back `done` or `waiting`, and waits as before, with what it said on its task's
line. It is not closed once the user has looked at it: from then on it is
theirs. Nor with a decision in a terminal, which cannot be answered closed.
Those left open for the user count too: with six, no more are opened. One with
no conversation left to pick up is not opened, since it would start over.

**News for a closed agent.** Pull request news and Slack replies open it, then
send as they do to an open one, under the same rules. A Slack thread is read
while its agent is closed.

## Not in it

- Changing how many come back at launch.
- Chats outside tasks, and shells.
- Keeping a background command alive that a closed agent had started: closing
  ends it. News reaches the agent anyway.
