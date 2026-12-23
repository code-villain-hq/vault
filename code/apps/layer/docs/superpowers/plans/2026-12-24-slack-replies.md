# Slack replies Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans.

**Goal:** a reply in the Slack thread an agent waits for reaches that agent.

**Architecture:** `hand_back` takes the thread and keeps it on the pane
(`HandBack.slack`). `slack_replies.rs` holds the rules over what was read;
`slack_replies_watch.rs` reads each such thread once a minute as the bot and
delivers through `tell_from`. How far each thread was sent is kept in
`config.json` (`slack_replies`).

**Spec:** `docs/superpowers/specs/2026-12-24-slack-replies-design.md`

## Global constraints

Requirement in the same commit. No panics outside tests. No tokens in config or
errors. File ceilings in `scripts/guard.ts`. Nothing posts to Slack.

## Review focus

- A colleague answers before the agent has handed back: still sent.
- The user says "thanks" after a colleague's reply: the reply is still sent.
- A thread longer than one read: the newest replies are the ones read.
- A person of another workspace in a shared channel: not taken for a colleague.
- The agent moves on while Slack is read: nothing is sent, nothing is lost.

## Tasks

1. **The thread on a hand-back.** `SlackWait { channel, thread, link, problem }`
   in `hand_back.rs`; `slack_thread` on the tool, a permalink or
   `<channel> <ts>`; refused for a direct message, for `done` and `decision`.
2. **Who wrote it.** `BotApi::person(user) -> Person { name, bot, guest, team }`
   and `BotApi::home() -> Home`; `member` is over `person`.
3. **The rules.** `mark`, `news`, `message`, `question`, each tested.
4. **The watch.** Read, decide, deliver, remember, say a problem.
5. **Switch and line.** `ui.send_slack_replies`, `SlackSettings.tsx`,
   `modes.ts`; clicked through in the mock.
6. **Docs, all checks, review, pull request.**
