//! Where each agent CLI writes its session down, and how a tool call reads
//! in it. Each log is its CLI's own format, not a promise: a line this
//! cannot read is passed over, so a change to it shows as a guard that sees
//! nothing, never as one that misjudges.
//!
//! Calls are given Claude Code's tool names (`Bash`, `Edit`, `Read`), which
//! the guard's rules are written in.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::spiral::{name, Call};

/// Which CLI wrote a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Log {
    /// `~/.claude/projects/<folder>/<session>.jsonl`: a `tool_use` block,
    /// later its `tool_result`.
    Claude,
    /// `CODEX_HOME/sessions/YYYY/MM/DD/rollout-<time>-<session>.jsonl`, as
    /// 0.179 writes it: each call once done, an `item_completed` event.
    Codex,
    /// `~/.copilot/session-state/<session>/events.jsonl`, as 1.0.100 writes
    /// it: `tool.execution_start`, later `tool.execution_complete`.
    Copilot,
}

/// What one log line says of the calls.
#[derive(Debug, PartialEq)]
pub(crate) enum Seen {
    /// A call began; its output is still to come.
    Asked { id: String, call: Call },
    /// The call with this id finished.
    Answered { id: String, output: String, failed: bool },
    /// A call, begun and finished.
    Whole(Call),
}

impl Log {
    pub(crate) fn of(agent: &str) -> Option<Log> {
        match agent {
            "claude" => Some(Log::Claude),
            "codex" => Some(Log::Codex),
            "copilot" => Some(Log::Copilot),
            _ => None,
        }
    }

    /// The log of `session`, a UUID as `agents::hook_session` reads it: no
    /// path a hook's poster wrote is ever opened.
    pub(crate) fn path(self, cwd: &str, session: &str) -> Option<PathBuf> {
        #[allow(deprecated)]
        let home = std::env::home_dir()?;
        match self {
            Log::Claude => Some(crate::agents::session_dir("claude", cwd)?.join(format!("{session}.jsonl"))),
            // The app's own Codex folder (PANE-26), which every profile shares.
            Log::Codex => rollout(&crate::profiles::current().base.join("codex").join("sessions"), session),
            Log::Copilot => Some(copilot_home(&home).join("session-state").join(session).join("events.jsonl")),
        }
    }

    pub(crate) fn seen(self, line: &Value) -> Vec<Seen> {
        match self {
            Log::Claude => claude(line),
            Log::Codex => codex(line).into_iter().collect(),
            Log::Copilot => copilot(line).into_iter().collect(),
        }
    }
}

/// Copilot CLI's folder: `COPILOT_HOME`, as the person's shell sets it.
pub(crate) fn copilot_home(home: &Path) -> PathBuf {
    crate::shellenv::user_env().get("COPILOT_HOME").map_or_else(|| home.join(".copilot"), PathBuf::from)
}

/// Codex files a rollout under the day it began, by local time: the newest
/// few days' folders hold any session still going.
fn rollout(sessions: &Path, session: &str) -> Option<PathBuf> {
    let newest = |dir: &Path| -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all
    };
    let ending = format!("-{session}.jsonl");
    let days = newest(sessions)
        .iter()
        .flat_map(|year| newest(year))
        .flat_map(|month| newest(&month))
        .take(3)
        .collect::<Vec<_>>();
    days.iter().find_map(|day| {
        std::fs::read_dir(day)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(&ending)))
    })
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A call from its tool and input, its output still to come.
pub(crate) fn call(tool: &str, input: &Value) -> Call {
    let str_of = |k: &str| str_at(input, k).map(str::to_string);
    let files = ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| str_of(k))
        .map(|p| vec![name(&p)])
        .filter(|f| !f[0].is_empty())
        .unwrap_or_default();
    Call { command: str_of("command"), pattern: str_of("pattern"), files, tool: tool.to_string(), ..Call::default() }
}

/// The text of a tool result: a string, or text blocks.
pub(crate) fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| str_at(b, "text")).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn claude(line: &Value) -> Vec<Seen> {
    let Some(blocks) = line.pointer("/message/content").and_then(Value::as_array) else { return Vec::new() };
    blocks
        .iter()
        .filter_map(|block| match str_at(block, "type")? {
            "tool_use" => Some(Seen::Asked {
                id: str_at(block, "id")?.to_string(),
                call: call(str_at(block, "name")?, block.get("input").unwrap_or(&Value::Null)),
            }),
            "tool_result" => Some(Seen::Answered {
                id: str_at(block, "tool_use_id")?.to_string(),
                output: block.get("content").map(text_of).unwrap_or_default(),
                failed: block.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            }),
            _ => None,
        })
        .collect()
}

/// The files an `apply_patch` names, as both CLIs write one.
fn patched(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| {
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|p| l.strip_prefix(p))
        })
        .map(|p| name(p.trim()))
        .filter(|f| !f.is_empty())
        .collect()
}

fn codex(line: &Value) -> Option<Seen> {
    let payload = line.get("payload")?;
    if str_at(payload, "type")? != "item_completed" {
        return None;
    }
    let item = payload.get("item")?;
    let status_failed = str_at(item, "status").is_some_and(|s| s != "completed");
    let mut done = match str_at(item, "type")? {
        "CommandExecution" => {
            // `["/bin/zsh", "-lc", "<command>"]`: the command is the last.
            let command = match item.get("command")? {
                Value::Array(parts) => parts.last().and_then(Value::as_str)?.to_string(),
                Value::String(s) => s.clone(),
                _ => return None,
            };
            let exit = item.get("exit_code").and_then(Value::as_i64);
            Call {
                tool: "Bash".into(),
                command: Some(command),
                output: str_at(item, "aggregated_output").unwrap_or("").to_string(),
                failed: Some(status_failed || exit.is_some_and(|c| c != 0)),
                ..Call::default()
            }
        }
        "FileChange" => Call {
            tool: "Edit".into(),
            files: item
                .get("changes")
                .and_then(Value::as_object)
                .map(|c| c.keys().map(|p| name(p)).filter(|f| !f.is_empty()).collect())
                .unwrap_or_default(),
            output: format!("{}{}", str_at(item, "stdout").unwrap_or(""), str_at(item, "stderr").unwrap_or("")),
            failed: Some(status_failed),
            ..Call::default()
        },
        "McpToolCall" => Call {
            tool: format!("mcp__{}__{}", str_at(item, "server")?, str_at(item, "tool")?),
            output: item.pointer("/result/content").map(text_of).unwrap_or_default(),
            failed: Some(status_failed || item.pointer("/result/isError").and_then(Value::as_bool) == Some(true)),
            ..Call::default()
        },
        "ImageView" => Call {
            tool: "Read".into(),
            files: vec![name(str_at(item, "path")?)],
            failed: Some(false),
            ..Call::default()
        },
        _ => return None,
    };
    done.files.dedup();
    Some(Seen::Whole(done))
}

/// Copilot's tools, by Claude Code's names.
fn copilot_tool(tool: &str) -> &str {
    match tool {
        "bash" => "Bash",
        "view" => "Read",
        "rg" | "grep" => "Grep",
        "glob" => "Glob",
        "edit" | "apply_patch" => "Edit",
        "create" => "Write",
        other => other,
    }
}

fn copilot(line: &Value) -> Option<Seen> {
    let data = line.get("data")?;
    let id = str_at(data, "toolCallId")?.to_string();
    match str_at(line, "type")? {
        "tool.execution_start" => {
            let tool = str_at(data, "toolName")?;
            let input = data.get("arguments").unwrap_or(&Value::Null);
            let mut call = call(copilot_tool(tool), input);
            if let Value::String(patch) = input {
                call.files = patched(patch);
            }
            Some(Seen::Asked { id, call })
        }
        "tool.execution_complete" => {
            let exit = data.pointer("/shellExecution/exitCode").and_then(Value::as_i64);
            let ok = data.get("success").and_then(Value::as_bool).unwrap_or(true);
            Some(Seen::Answered {
                id,
                output: data.pointer("/result/content").map(text_of).unwrap_or_default(),
                failed: !ok || exit.is_some_and(|c| c != 0),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// From a real 0.179 rollout, its output cut short.
    #[test]
    fn a_codex_command_is_a_bash_call_failed_by_its_exit_code() {
        let seen = Log::Codex.seen(&line(
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","command":["/bin/zsh","-lc","python3 -m unittest -q"],"status":"failed","aggregated_output":"FAILED (failures=1)\n","exit_code":1}}}"#,
        ));
        let [Seen::Whole(call)] = &seen[..] else { panic!("{seen:?}") };
        assert_eq!(
            (call.tool.as_str(), call.command.as_deref(), call.failed),
            ("Bash", Some("python3 -m unittest -q"), Some(true))
        );
        assert!(call.output.contains("FAILED"));
    }

    #[test]
    fn a_codex_file_change_is_an_edit_of_its_files() {
        let seen = Log::Codex.seen(&line(
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","changes":{"/r/pnpm-workspace.yaml":{"type":"update"}},"status":"completed","stdout":"Success.","stderr":""}}}"#,
        ));
        let [Seen::Whole(call)] = &seen[..] else { panic!("{seen:?}") };
        assert_eq!(
            (call.tool.as_str(), call.files.clone(), call.failed),
            ("Edit", vec!["pnpm-workspace.yaml".into()], Some(false))
        );
    }

    #[test]
    fn what_codex_only_thought_or_said_is_no_call() {
        for text in [
            r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning"}}}"#,
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec"}}"#,
        ] {
            assert!(Log::Codex.seen(&line(text)).is_empty());
        }
    }

    /// From a real 1.0.100 log.
    #[test]
    fn a_copilot_shell_call_fails_by_its_exit_code_though_the_tool_succeeded() {
        let asked = Log::Copilot.seen(&line(
            r#"{"type":"tool.execution_start","data":{"toolCallId":"c1","toolName":"bash","arguments":{"command":"python3 -m unittest -q","mode":"sync"}}}"#,
        ));
        assert_eq!(
            asked,
            vec![Seen::Asked { id: "c1".into(), call: call("Bash", &line(r#"{"command":"python3 -m unittest -q"}"#)) }]
        );
        let answered = Log::Copilot.seen(&line(
            r#"{"type":"tool.execution_complete","data":{"toolCallId":"c1","success":true,"shellExecution":{"exitCode":1},"result":{"content":"FAILED"}}}"#,
        ));
        assert_eq!(answered, vec![Seen::Answered { id: "c1".into(), output: "FAILED".into(), failed: true }]);
    }

    #[test]
    fn a_copilot_patch_edits_the_files_it_names() {
        let seen = Log::Copilot.seen(&line(
            r#"{"type":"tool.execution_start","data":{"toolCallId":"c2","toolName":"apply_patch","arguments":"*** Begin Patch\n*** Update File: /r/a/mocks.tsx\n@@\n*** Add File: /r/b.ts\n*** End Patch"}}"#,
        ));
        let [Seen::Asked { call, .. }] = &seen[..] else { panic!("{seen:?}") };
        assert_eq!(
            (call.tool.as_str(), call.files.clone()),
            ("Edit", vec!["mocks.tsx".to_string(), "b.ts".to_string()])
        );
    }

    #[test]
    fn a_codex_rollout_is_found_by_its_session_in_the_newest_days() {
        let sessions = std::env::temp_dir().join(format!("layer-rollouts-{}", uuid::Uuid::new_v4()));
        let id = "01a28e05-3d8e-73f0-ac20-3815de697ef7";
        let day = sessions.join("2026").join("12").join("19");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(sessions.join("2026").join("11").join("30")).unwrap();
        let file = day.join(format!("rollout-2026-12-19T12-17-20-{id}.jsonl"));
        std::fs::write(&file, "").unwrap();
        assert_eq!(rollout(&sessions, id), Some(file));
        assert_eq!(rollout(&sessions, "01a28e05-0000-73f0-ac20-3815de697ef7"), None);
        std::fs::remove_dir_all(&sessions).unwrap();
    }
}
