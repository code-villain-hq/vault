//! What a CLI's own transcripts say a run used (RUN-4), for an agent in a
//! terminal, which tells the app nothing of its tokens while it runs.
//! Claude Code's: each reply it writes carries its `usage`, and the model
//! it went to, which prices it (ECON-1). Codex's and Copilot CLI's are in
//! `usage/cli.rs`.
//!
//! Its transcript is its own format, not a promise. A line this cannot read
//! is passed over, so a change to it shows as fewer tokens or none, never as
//! a run that could not be recorded.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

use code_villain_time::Timestamp;
use serde::Deserialize;

mod cli;

use super::{find, sessions::session_dir, Integration};
use crate::economy::pricing::{cost, price_of, Billed};
use crate::runs::Tokens;

/// What a run's replies used, and what that cost at list price: `None`
/// when a reply went to a model the price table does not know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Used {
    pub tokens: Tokens,
    pub cost: Option<f64>,
}

/// What the replies Claude Code wrote between `from` and `to` in
/// these conversations, and their subagents'. None when there is nothing of
/// then to read.
///
/// A conversation is an id as `hook_session` reads it, a UUID, so it cannot
/// lead out of the transcripts' folder. The window is the run's: a resumed
/// conversation's transcript holds earlier runs' replies too.
pub(crate) fn transcript_tokens(
    agent_id: &str,
    cwd: &str,
    conversations: &[String],
    from: Timestamp,
    to: Timestamp,
) -> Option<Used> {
    if conversations.is_empty() {
        return None;
    }
    if find(agent_id)?.integration == Integration::Claude {
        return tokens_in(&session_dir(agent_id, cwd)?, conversations, from, to);
    }
    cli::tokens(crate::economy::guard::logs::Log::of(agent_id)?, cwd, conversations, from, to)
}

/// The same, in a folder of Claude Code's transcripts.
fn tokens_in(dir: &Path, conversations: &[String], from: Timestamp, to: Timestamp) -> Option<Used> {
    let mut replies = Replies::default();
    for id in conversations {
        replies.read(&dir.join(format!("{id}.jsonl")), from, to);
        // A subagent (the Task tool) keeps a transcript of its own.
        let Ok(subagents) = std::fs::read_dir(dir.join(id).join("subagents")) else { continue };
        for entry in subagents.flatten() {
            if entry.path().extension().is_some_and(|e| e == "jsonl") {
                replies.read(&entry.path(), from, to);
            }
        }
    }
    replies.sum()
}

/// The little of a transcript line this reads. Typed, so the rest is
/// skipped rather than built: parsed into a `Value`, every reply's tool
/// input and text was allocated just to read four numbers, and a long
/// session's transcript held up the pane's exit while it was read.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    /// How the cache writes split by lifetime, which their price depends on.
    cache_creation: Option<CacheCreation>,
    /// `fast` for fast mode, billed at twice the price.
    speed: Option<String>,
}

#[derive(Deserialize)]
struct CacheCreation {
    ephemeral_1h_input_tokens: Option<u64>,
}

/// One reply, as it is billed.
struct Reply {
    billed: Billed,
    model: Option<String>,
    fast: bool,
    /// What the agent itself says it cost, which comes before the table.
    dollars: Option<f64>,
}

/// Each reply's usage, once. Claude Code writes a reply as a line per
/// content block, every one carrying the reply's usage: summed line by line,
/// a reply with a thought, some text and two tool calls counted four times.
#[derive(Default)]
struct Replies(HashMap<String, Reply>);

impl Replies {
    fn read(&mut self, path: &Path, from: Timestamp, to: Timestamp) {
        let Ok(file) = std::fs::File::open(path) else { return };
        for (i, line) in BufReader::new(file).lines().enumerate() {
            let Ok(line) = line else { break };
            // Most lines are prompts and tool output; only replies have this.
            if !line.contains("\"usage\"") {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Line>(&line) else { continue };
            if entry.kind.as_deref() != Some("assistant") {
                continue;
            }
            let at = entry.timestamp.as_deref().and_then(|t| t.parse::<Timestamp>().ok());
            if !at.is_some_and(|at| from <= at && at <= to) {
                continue;
            }
            let Some(message) = entry.message else { continue };
            let Some(usage) = message.usage else { continue };
            let id = message.id.unwrap_or_else(|| format!("{}:{i}", path.display()));
            // The last line of a reply is written last, with its usage complete.
            let cache_write = usage.cache_creation_input_tokens.unwrap_or(0);
            let billed = Billed {
                input: usage.input_tokens.unwrap_or(0),
                output: usage.output_tokens.unwrap_or(0),
                cache_read: usage.cache_read_input_tokens.unwrap_or(0),
                cache_write,
                cache_write_1h: usage
                    .cache_creation
                    .and_then(|c| c.ephemeral_1h_input_tokens)
                    .unwrap_or(0)
                    .min(cache_write),
            };
            let fast = usage.speed.as_deref() == Some("fast");
            self.0.insert(id, Reply { billed, model: message.model, fast, dollars: None });
        }
    }

    fn sum(self) -> Option<Used> {
        if self.0.is_empty() {
            return None;
        }
        let mut tokens = Tokens::default();
        let mut dollars = Some(0.0);
        for reply in self.0.into_values() {
            let b = reply.billed;
            tokens.add(Tokens {
                input: b.input,
                output: b.output,
                cached_read: b.cache_read,
                cached_write: b.cache_write,
            });
            // Claude Code writes its own notices as replies from the model
            // `<synthetic>`, with nothing used: nothing to price.
            if b == Billed::default() {
                continue;
            }
            let price = reply.model.as_deref().and_then(price_of);
            let this = reply.dollars.or_else(|| price.map(|price| cost(price, &b, reply.fast)));
            dollars = dollars.zip(this).map(|(sum, this)| sum + this);
        }
        Some(Used { tokens, cost: dollars })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vl-usage-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn reply(id: &str, at: Timestamp, output: u64) -> String {
        json!({
            "type": "assistant",
            "timestamp": at.to_string(),
            "message": { "id": id, "role": "assistant", "model": "claude-opus-5-5", "usage": {
                "input_tokens": 10, "output_tokens": output,
                "cache_read_input_tokens": 300, "cache_creation_input_tokens": 4,
            }},
        })
        .to_string()
    }

    fn read(path: &Path, from: Timestamp, to: Timestamp) -> Option<Tokens> {
        let mut replies = Replies::default();
        replies.read(path, from, to);
        replies.sum().map(|u| u.tokens)
    }

    #[test]
    fn a_reply_written_as_several_lines_is_counted_once_with_its_last_usage() {
        let dir = temp_dir();
        let now = Timestamp::now();
        let path = dir.join("s.jsonl");
        let lines = [
            json!({ "type": "user", "timestamp": now.to_string(), "message": { "content": "the \"usage\" of a word" } }).to_string(),
            reply("msg_1", now, 5),
            reply("msg_1", now, 20),
            reply("msg_2", now, 7),
            "{ not json, \"usage\"".to_string(),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let hour = code_villain_time::SignedDuration::from_hours(1);
        assert_eq!(
            read(&path, now - hour, now + hour),
            Some(Tokens { input: 20, output: 27, cached_read: 600, cached_write: 8 })
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A restarted pane resumes its conversation, whose transcript already
    /// holds the replies its earlier runs were credited with.
    #[test]
    fn only_the_replies_written_during_the_run_count() {
        let dir = temp_dir();
        let now = Timestamp::now();
        let path = dir.join("s.jsonl");
        let before = reply("old", now - code_villain_time::SignedDuration::from_hours(2), 99);
        std::fs::write(&path, [before, reply("new", now, 1)].join("\n")).unwrap();
        let from = now - code_villain_time::SignedDuration::from_mins(5);
        assert_eq!(read(&path, from, now).map(|t| t.output), Some(1));
        assert_eq!(
            read(
                &path,
                now + code_villain_time::SignedDuration::from_mins(1),
                now + code_villain_time::SignedDuration::from_mins(2)
            ),
            None
        );
        assert_eq!(read(&dir.join("missing.jsonl"), from, now), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `/clear` starts a new conversation in the same run, and a subagent
    /// writes a transcript of its own.
    #[test]
    fn every_conversation_of_the_run_counts_with_its_subagents() {
        let dir = temp_dir();
        let now = Timestamp::now();
        let (first, second) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        std::fs::write(dir.join(format!("{first}.jsonl")), reply("a", now, 1)).unwrap();
        std::fs::write(dir.join(format!("{second}.jsonl")), reply("b", now, 2)).unwrap();
        std::fs::create_dir_all(dir.join(&second).join("subagents")).unwrap();
        std::fs::write(dir.join(&second).join("subagents/agent-1.jsonl"), reply("c", now, 4)).unwrap();
        std::fs::write(dir.join(&second).join("subagents/notes.txt"), reply("d", now, 8)).unwrap();
        let hour = code_villain_time::SignedDuration::from_hours(1);
        let used = tokens_in(&dir, &[first, second], now - hour, now + hour);
        assert_eq!(used.map(|u| u.tokens.output), Some(7));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Against the newest of Claude Code's own transcripts on this Mac, over
    /// its whole life: run by hand when its format may have changed.
    #[test]
    #[ignore = "reads this Mac's own Claude Code transcripts"]
    fn a_real_claude_code_transcript_reads() {
        #[allow(deprecated)]
        let projects = std::env::home_dir().unwrap().join(".claude/projects");
        let newest = std::fs::read_dir(&projects)
            .unwrap()
            .flatten()
            .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
            .max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok())
            .expect("a transcript");
        let (dir, id) = (
            newest.path().parent().unwrap().to_path_buf(),
            newest.path().file_stem().unwrap().to_string_lossy().to_string(),
        );
        let used = tokens_in(&dir, &[id], Timestamp::from(code_villain_time::jiff::Timestamp::MIN), Timestamp::now())
            .expect("replies with usage");
        eprintln!("{}: {used:?}", newest.path().display());
        let t = used.tokens;
        assert!(t.output > 0 && t.input + t.cached_read + t.cached_write > 0);
        assert!(used.cost.is_some_and(|c| c > 0.0), "every model it used is in the price table");
    }

    #[test]
    fn each_reply_is_priced_by_its_model_with_its_cache_writes_split_by_lifetime() {
        let dir = temp_dir();
        let now = Timestamp::now();
        let path = dir.join("s.jsonl");
        let line = |id: &str, model: &str, speed: &str| {
            json!({
                "type": "assistant",
                "timestamp": now.to_string(),
                "message": { "id": id, "model": model, "usage": {
                    "input_tokens": 1_000_000, "output_tokens": 0,
                    "cache_read_input_tokens": 0, "cache_creation_input_tokens": 1_000_000,
                    "cache_creation": { "ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 1_000_000 },
                    "speed": speed,
                }},
            })
            .to_string()
        };
        let synthetic = json!({
            "type": "assistant", "timestamp": now.to_string(),
            "message": { "id": "n", "model": "<synthetic>", "usage": { "input_tokens": 0, "output_tokens": 0 } },
        })
        .to_string();
        // Opus 5.5: $4 of input and $8 of 1-hour cache writes; Sonnet 5.5 in
        // fast mode, twice $2 and $4.
        let lines = [line("a", "claude-opus-5-5", "standard"), line("b", "claude-sonnet-5-5", "fast"), synthetic];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let hour = code_villain_time::SignedDuration::from_hours(1);
        let mut replies = Replies::default();
        replies.read(&path, now - hour, now + hour);
        let used = replies.sum().unwrap();
        assert!((used.cost.unwrap() - 24.0).abs() < 1e-9, "{used:?}");

        std::fs::write(&path, [line("a", "claude-opus-5-5", ""), line("c", "claude-opus-9", "")].join("\n")).unwrap();
        let mut replies = Replies::default();
        replies.read(&path, now - hour, now + hour);
        let used = replies.sum().unwrap();
        assert_eq!(used.cost, None, "a run with a reply the table cannot price has no cost, not part of one");
        assert_eq!(used.tokens.input, 2_000_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_claude_codes_transcripts_are_read() {
        let now = Timestamp::now();
        let ids = vec![uuid::Uuid::new_v4().to_string()];
        assert_eq!(transcript_tokens("copilot", "/tmp", &ids, now, now), None);
        assert_eq!(transcript_tokens("nobody", "/tmp", &ids, now, now), None);
        assert_eq!(transcript_tokens("claude", "/tmp", &[], now, now), None);
    }
}
