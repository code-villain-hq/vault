//! What a Claude Code session did, read from its transcript, after
//! TokenEconomizer's `trace/claude.py`: the prompts the person gave it, the
//! tools it called, and its shell commands with what they printed. The same files as its cost (`agents/usage.rs`), in
//! the same window, so a resumed conversation's earlier runs are not read
//! again.
//!
//! The transcript is Claude Code's own format, not a promise. A line this
//! cannot read is passed over; a session read as having no prompt teaches
//! nothing (`tools::ToolEvidence::after_session`).

pub(crate) mod cli;

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

use code_villain_time::Timestamp;
use serde::Deserialize;

use super::observe::ShellCall;
use super::tools::Session;

/// What is kept of a command's output: its start and its end, where the
/// errors that teach are.
const OUTPUT_KEPT: usize = 4_000;

/// The session these conversations, and their subagents, held between
/// `from` and `to`. A subagent's tool calls are the session's; its opening
/// message is its parent's, not a prompt.
pub(crate) fn read(dir: &Path, conversations: &[String], from: Timestamp, to: Timestamp) -> Session {
    let mut session = Session::default();
    for id in conversations {
        read_file(&dir.join(format!("{id}.jsonl")), from, to, true, &mut session);
        let Ok(subagents) = std::fs::read_dir(dir.join(id).join("subagents")) else { continue };
        for entry in subagents.flatten() {
            if entry.path().extension().is_some_and(|e| e == "jsonl") {
                read_file(&entry.path(), from, to, false, &mut session);
            }
        }
    }
    session
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "isMeta")]
    is_meta: Option<bool>,
    /// What Claude Code wrote when it compacted the conversation, sent as
    /// a user line: counted, it made every compaction a prompt.
    #[serde(rename = "isCompactSummary")]
    is_summary: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Content>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    /// Typed by someone: a prompt, whatever it says. Only its being text
    /// counts, so it is never read.
    Text(#[allow(dead_code)] String),
    Blocks(Vec<Block>),
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    id: Option<String>,
    input: Option<Input>,
    tool_use_id: Option<String>,
    content: Option<Output>,
    is_error: Option<bool>,
}

#[derive(Deserialize)]
struct Input {
    command: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Output {
    Text(String),
    Blocks(Vec<OutputBlock>),
}

#[derive(Deserialize)]
struct OutputBlock {
    text: Option<String>,
}

impl Output {
    fn text(self) -> String {
        cut(match self {
            Output::Text(t) => t,
            Output::Blocks(blocks) => blocks.into_iter().filter_map(|b| b.text).collect::<Vec<_>>().join("\n"),
        })
    }
}

/// An output, as much of it as is kept.
fn cut(text: String) -> String {
    let chars = text.chars().count();
    if chars <= 2 * OUTPUT_KEPT {
        return text;
    }
    let head: String = text.chars().take(OUTPUT_KEPT).collect();
    let tail: String = text.chars().skip(chars - OUTPUT_KEPT).collect();
    format!("{head}\n…\n{tail}")
}

fn read_file(path: &Path, from: Timestamp, to: Timestamp, prompts: bool, session: &mut Session) {
    let Ok(file) = std::fs::File::open(path) else { return };
    // Shell commands waiting for their output, by tool call.
    let mut running: HashMap<String, String> = HashMap::new();
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        // Prompts, tool calls and tool output only.
        let user = line.contains("\"type\":\"user\"");
        if !user && !line.contains("\"tool_use\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Line>(&line) else { continue };
        let at = entry.timestamp.as_deref().and_then(|t| t.parse::<Timestamp>().ok());
        if !at.is_some_and(|at| from <= at && at <= to) {
            continue;
        }
        let typed = prompts && entry.is_meta != Some(true) && entry.is_summary != Some(true);
        let Some(content) = entry.message.and_then(|m| m.content) else { continue };
        match (entry.kind.as_deref(), content) {
            (Some("user"), Content::Text(_)) if typed => {
                session.prompts += 1;
            }
            // A tool's result comes back as a user line too: not a prompt.
            (Some("user"), Content::Blocks(blocks)) => {
                if typed && blocks.iter().all(|b| b.kind.as_deref() == Some("text")) && !blocks.is_empty() {
                    session.prompts += 1;
                }
                for block in blocks.into_iter().filter(|b| b.kind.as_deref() == Some("tool_result")) {
                    let Some(command) = block.tool_use_id.and_then(|id| running.remove(&id)) else { continue };
                    let output = block.content.map(Output::text).unwrap_or_default();
                    session.calls.push(ShellCall { command, output, ok: block.is_error != Some(true) });
                }
            }
            (Some("assistant"), Content::Blocks(blocks)) => {
                for block in blocks {
                    if let (Some("tool_use"), Some(name)) = (block.kind.as_deref(), block.name) {
                        if let (true, Some(id), Some(command)) =
                            (name == "Bash", block.id, block.input.and_then(|i| i.command))
                        {
                            running.insert(id, command);
                        }
                        session.used.insert(name);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("layer-trace-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn at(secs: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + secs).unwrap()
    }

    fn prompt(t: Timestamp, text: &str) -> String {
        serde_json::json!({"type": "user", "timestamp": t.to_string(), "message": {"role": "user", "content": text}})
            .to_string()
    }

    fn call(t: Timestamp, tool: &str) -> String {
        serde_json::json!({"type": "assistant", "timestamp": t.to_string(), "message": {
            "content": [{"type": "text", "text": "Let me look."}, {"type": "tool_use", "id": "x", "name": tool, "input": {}}]
        }})
        .to_string()
    }

    fn result(t: Timestamp) -> String {
        serde_json::json!({"type": "user", "timestamp": t.to_string(), "message": {
            "content": [{"type": "tool_result", "tool_use_id": "x", "content": "ok"}]
        }})
        .to_string()
    }

    #[test]
    fn prompts_and_tool_calls_are_read_but_tool_results_reminders_and_summaries_are_not_prompts() {
        let dir = temp_dir();
        let meta = serde_json::json!({"type": "user", "isMeta": true, "timestamp": at(2).to_string(),
            "message": {"content": "<system-reminder>"}})
        .to_string();
        let blocks = serde_json::json!({"type": "user", "timestamp": at(6).to_string(),
            "message": {"content": [{"type": "text", "text": "and the tests"}]}})
        .to_string();
        let summary = serde_json::json!({"type": "user", "isCompactSummary": true, "timestamp": at(7).to_string(),
            "message": {"content": "This session is being continued"}})
        .to_string();
        let lines = [
            prompt(at(1), "Fix the login"),
            meta,
            call(at(3), "Bash"),
            result(at(4)),
            call(at(5), "Edit"),
            blocks,
            summary,
        ];
        std::fs::write(dir.join("c1.jsonl"), lines.join("\n")).unwrap();
        let s = read(&dir, &["c1".into()], at(0), at(10));
        assert_eq!(s.prompts, 2);
        assert_eq!(s.used, ["Bash", "Edit"].iter().map(|t| t.to_string()).collect());
    }

    #[test]
    fn a_shell_command_is_kept_with_what_it_printed_and_whether_it_failed() {
        let dir = temp_dir();
        let bash = |t: Timestamp, id: &str, command: &str| {
            serde_json::json!({"type": "assistant", "timestamp": t.to_string(), "message": {"content": [
                {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]}})
            .to_string()
        };
        let output = |t: Timestamp, id: &str, content: serde_json::Value, error: bool| {
            serde_json::json!({"type": "user", "timestamp": t.to_string(), "message": {"content": [
                {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": error}]}})
            .to_string()
        };
        let lines = [
            bash(at(1), "a", "pytest -q"),
            output(at(2), "a", "Exit code 127\nzsh: command not found: pytest".into(), true),
            bash(at(3), "b", "uv run pytest -q"),
            output(at(4), "b", serde_json::json!([{"type": "text", "text": "3 passed"}]), false),
        ];
        std::fs::write(dir.join("c1.jsonl"), lines.join("\n")).unwrap();
        let s = read(&dir, &["c1".into()], at(0), at(10));
        assert_eq!(s.prompts, 0);
        assert_eq!(
            s.calls,
            vec![
                ShellCall {
                    command: "pytest -q".into(),
                    output: "Exit code 127\nzsh: command not found: pytest".into(),
                    ok: false
                },
                ShellCall { command: "uv run pytest -q".into(), output: "3 passed".into(), ok: true },
            ]
        );
    }

    #[test]
    fn only_the_run_window_counts_and_a_subagents_calls_are_the_sessions() {
        let dir = temp_dir();
        let lines = [prompt(at(1), "earlier run"), call(at(2), "Skill"), prompt(at(20), "this run")];
        std::fs::write(dir.join("c1.jsonl"), lines.join("\n")).unwrap();
        std::fs::create_dir_all(dir.join("c1/subagents")).unwrap();
        let sub = [prompt(at(21), "the parent's task"), call(at(22), "Grep")];
        std::fs::write(dir.join("c1/subagents/a.jsonl"), sub.join("\n")).unwrap();
        let s = read(&dir, &["c1".into()], at(10), at(30));
        assert_eq!(s.prompts, 1);
        assert_eq!(s.used, ["Grep".to_string()].into_iter().collect());
    }
}
