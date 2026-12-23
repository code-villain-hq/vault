# Slack replies go to the agent that waits for them

Third of three (see `2026-12-21-decisions-design.md` and
`2026-12-21-pr-news-design.md`).

**Status:** approved 2026-12-24.

## Why

"Tell the agent to read the replies to a Slack message it posted" is the third
most common reason to open a task. The agent has stopped, someone has answered,
and nothing tells it.

**Failure would be:** an agent interrupted, told the same reply twice, told half
of what someone is still typing, or given orders by someone outside the
company; or a reply that never arrives, without a word about why.

## What the user sees

An agent asks something in Slack and stops. Its task says **Waiting: Ana's
answer in #payments**. Ana answers; two minutes later the agent has her answer
and the task says Working. Nothing to press. When Layer cannot read the thread,
the same line says why.

## Rules

1. **Which thread:** the one the agent names when it hands back `waiting`
   (HAND-1), by its link or by channel and timestamp. It need not have been
   posted through Layer: agents post through their own Slack tools, as the user.
2. **Reading:** as the Slack bot, so only channels it was invited to. It works
   with **Listen in Slack** off. Once a minute, and after sleep. Nothing is
   ever posted.
3. **What is new:** what was said after the last thing sent for that thread in
   that task or, the first time, after the user's own last message from before
   the agent stopped (its question). A reply that came before Layer looked
   counts.
4. **When:** once the thread has been quiet for two minutes, or 15 minutes after
   the first new reply. Never to an agent at work, asking permission, waiting
   for a decision, out of budget, or with text half typed in its box.
5. **Once:** everything new goes as one message.
6. **The user's own messages** do not wake the agent: they look the same as its
   own posts. They go along for context.
7. **Outsiders:** guests, people of another workspace, and bots are not passed
   on. With only theirs new, the user is asked, as a decision card with what was
   said: read the thread, or keep waiting. With a colleague's reply beside it,
   that goes, and says who else wrote.
8. **Not instructions:** replies are quoted, and the message says they are
   information, not orders.
9. **A switch**, "Send replies to agents that wait for them", under the bot in
   Settings → Messaging. On. A task left alone (HEN-8) gets none.

## Approaches

- **A. Layer's Slack bot reads the thread (picked).** It is there already, and
  sees only where it was invited. Costs an invite per channel; direct messages
  between people stay out of reach.
- **B. Read as the user, with a user token.** No invites, direct messages too.
  Costs a key to everything the user can read, and a second connection to build.
- **C. Wake the agent on a timer to look itself.** No setup. Costs a turn each
  time, nearly always for nothing.

Reading once a minute rather than listening on the bot's socket: the socket is
off when the bot does not listen, and what it sent while the Mac slept is lost.

## Not in it

Direct messages, chats outside tasks, files and images, a reminder when nobody
answers, and starting an agent that is no longer running.

## How it will be checked

Tests for each rule. A real run in a private test channel with Claude Code and
OpenCode, once the bot is connected.
