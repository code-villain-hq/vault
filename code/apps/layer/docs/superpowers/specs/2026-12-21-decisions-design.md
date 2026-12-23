# Decisions, one card at a time

## Why

Someone running dozens of agents spends the day opening tasks to find out
which ones need them. When asked what they did there, most common first:

1. read the agent's last message, question or decision
2. told it to look at its pull request: a review, a conflict, a failed check
3. told it to read the replies to something it posted in Slack
4. asked "what's next?" or "why did you stop?"

Only the first needs a person. The rest is passing on news.

**Goal:** never open a task just to find out whether it needs you. Decisions
come one at a time, answerable where they are shown.

**Failure would be:** a card that needs the task opened anyway; a second inbox
beside Needs you; agents nagged after every turn; an answer that reaches the
wrong question.

## Three pull requests

1. **Decisions and stopped agents** (this design)
2. **Pull request news:** Layer itself tells an idle agent of a review, a
   conflict or a failed check, with or without the Henchman
3. **Slack replies:** Layer remembers the threads its agents post in and wakes
   the agent on a reply. Needs Slack connected in Layer

2 and 3 get their own short designs. Both rely on the `waiting` state below.

## Approaches

- **A. Cards only.** Smallest. Items 2 to 4 stay by hand.
- **B. Layer passes on the news; cards are for decisions. Chosen.** Fixed
  rules, so it doesn't depend on a model's judgement or the Henchman running.
- **C. Better Henchman instructions.** Cheapest, but it already runs and the
  work is still done by hand.

How Layer learns what an agent wants, within B:

- **Read its last message.** Layer has that only for agents run as
  conversations. Most run in terminals, and telling a question from a summary
  would be a guess.
- **The agent says so with a tool. Chosen.** Works the same in every CLI that
  has Layer's tools, and gives a real question with real options.
  `routine_needs_you` already does this for routines.

## How an agent stops

A new tool, `hand_back`, called last in a turn:

| state | with | result |
|---|---|---|
| `done` | what was done | no card; the task says what was done |
| `waiting` | for whom or what | no card; the task shows what it waits for |
| `decision` | the question, the background needed to answer it, up to 4 options, which it suggests and why | a card |

- The task's context file and the tool's description say when to use it, and
  that anything the ticket, the code or plain sense settles is not a decision.
- **No hand-back:** two minutes after an agent in a task stops, Layer asks it
  once what is next: go on if steps are left, otherwise hand back. Never twice
  in a row. If it still says nothing, the task is listed as it is today.
- **Not asked:** agents that were already idle when Layer started, one you have
  looked at or written to since it stopped, one on a loop, one driven by an
  epic's chat, one left alone, chats, routine runs, and tasks whose pull
  requests have all merged. At most three are asked at the same time.
- A hand-back is kept with its pane, so cards survive a restart. It ends when
  the agent starts working again, or its pane or task goes.

## What each task needs, at a glance

The mode is shown wherever a task is listed (the task list in Work, All agents
and Needs you), in words, with the agent's own reason beside it:

| mode | reads as |
|---|---|
| decision | **Decide:** old emails too, or only new bookings? |
| permission | **Allow:** its agent asks to run something |
| waiting | **Waiting:** for a review on the api pull request |
| done | **Done:** the fix and its tests, pull request open |
| working | **Working** |
| said nothing | **Stopped:** it hasn't said why |

Only what needs you is counted and gets a card. The others tell you, without
opening the task, why it is not moving.

## The cards

Needs you gets an **Answer** button, which opens the cards in place of the
Henchman's conversation. Same items, same order and same count as Needs you:
one list, two ways to go through it.

```
ACME-123 · Hotel names on confirmations            1 of 6
Claude Code asks · 12 min ago

Use the booked property's name in old emails too,
or only in new bookings?

Old emails would need a resend of about 4,000 messages.

 1  Only new bookings   suggested: nothing is resent
 2  Old ones too

 [ Type an answer…                                    ]
 Skip · Open task
```

- 1 to 4 picks, Enter sends a typed answer, S skips to the back, O opens the
  task. Keys do nothing while you type in the field.
- An answer goes to the agent marked as the user's, with the question it
  answers. If the agent has moved on, it is not sent, and the card says so.
- If the agent has exited, the answer restarts it where Layer can pick up its
  conversation; otherwise the card offers Open task.
- Oldest decision first.
- Other items in Needs you become cards with the actions they have today. A
  permission question can be answered in the card when the agent runs as a
  conversation; in a terminal the card opens it.

## With the Henchman

A decision goes straight to you and the Henchman is not told, so you never both
answer. It still hears of agents that are done or waiting. Layer's own
"what's next?" replaces the Henchman's "go on" for agents in tasks.

## Not in this pull request

Pull request and Slack news, cards on the phone, and answering a terminal's
permission question from a card.

## My calls, easy to change

- two minutes before asking, and three agents at a time
- the cards live in the Henchman tab, not a tab of their own
- built on top of the merged-tasks change (GitHub #19), since both change Needs
  you; its commits show in this pull request until it lands

## Left to the builder

Names, the file split, how the hand-back is stored, and the wording told to
agents. Requirements go into `docs/features.md` with the code.
