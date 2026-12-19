//! What a Codex or Copilot CLI session did, from its own log, as Claude
//! Code's is read from its transcript (`trace.rs`): its prompts, what it
//! used, and its shell commands with what they printed. Each call is read
//! as the loop guard reads it (`guard::logs`), so both learn the same.
//!
//! What it used is what can be left out of the next launch (ECON-2):
//! Codex's packages, after TokenEconomizer's `toolprune/codex.py`, and
//! Copilot's MCP servers, whose tools it names `<server>-<tool>`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};

use code_villain_time::Timestamp;
use serde_json::Value;

use super::super::guard::logs::{Log, Seen};
use super::super::observe::ShellCall;
use super::super::tools::Session;
use super::cut;

/// The session these conversations held between `from` and `to`.
pub(crate) fn read(log: Log, cwd: &str, conversations: &[String], from: Timestamp, to: Timestamp) -> Session {
    let mut session = Session::default();
    for path in conversations.iter().filter_map(|id| log.path(cwd, id)) {
        read_file(log, &path, from, to, &mut session);
    }
    session
}

fn read_file(log: Log, path: &std::path::Path, from: Timestamp, to: Timestamp, session: &mut Session) {
    let Ok(file) = std::fs::File::open(path) else { return };
    let mut running: HashMap<String, String> = HashMap::new();
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(|t| t.parse::<Timestamp>().ok());
        if !at.is_some_and(|at| from <= at && at <= to) {
            continue;
        }
        read_line(log, &v, &mut running, session);
    }
}

fn read_line(log: Log, v: &Value, running: &mut HashMap<String, String>, session: &mut Session) {
    match log {
        Log::Codex => {
            if v["type"] == "event_msg" && v["payload"]["type"] == "task_started" {
                session.prompts += 1;
            }
            session.used.extend(codex_packages(&v["payload"]).into_iter().map(String::from));
        }
        Log::Copilot => {
            if v["type"] == "user.message" {
                session.prompts += 1;
            }
            if v["type"] == "tool.execution_start" {
                session.used.extend(prefixes(v["data"]["toolName"].as_str().unwrap_or("")));
            }
        }
        Log::Claude => {}
    }
    for seen in log.seen(v) {
        match seen {
            Seen::Whole(call) => {
                session.used.insert(call.tool.clone());
                if let (true, Some(command)) = (call.tool == "Bash", call.command) {
                    session.calls.push(ShellCall { command, output: cut(call.output), ok: call.failed != Some(true) });
                }
            }
            Seen::Asked { id, call } => {
                session.used.insert(call.tool.clone());
                if let (true, Some(command)) = (call.tool == "Bash", call.command) {
                    running.insert(id, command);
                }
            }
            Seen::Answered { id, output, failed } => {
                if let Some(command) = running.remove(&id) {
                    session.calls.push(ShellCall { command, output: cut(output), ok: !failed });
                }
            }
        }
    }
}

/// `github-mcp-server-get_file_contents` was a call to the server named
/// any of its dash-separated beginnings: which one is in Copilot's config.
fn prefixes(tool: &str) -> Vec<String> {
    tool.match_indices('-').map(|(at, _)| tool[..at].to_string()).chain([tool.to_string()]).collect()
}

/// Codex's tools by the package a launch can leave out.
const PACKAGES: &[(&str, &[&str])] = &[
    (
        "collaboration",
        &[
            "spawn_agent",
            "send_input",
            "send_message",
            "followup_task",
            "resume_agent",
            "wait_agent",
            "close_agent",
            "interrupt_agent",
            "list_agents",
        ],
    ),
    ("goals", &["create_goal", "get_goal", "update_goal"]),
    ("image_media", &["view_image", "image", "audio", "generated_image", "image_generation"]),
];

/// Codex keeps some tools in namespaces, called `<namespace>__<tool>` in
/// code mode. Only its own namespaces count: an MCP server's tool of the
/// same name is not the package.
const NAMESPACES: &[(&str, &str)] =
    &[("goals", "goals"), ("multi_agent_v1", "collaboration"), ("collaboration", "collaboration")];

fn package_of(name: &str) -> Option<&'static str> {
    let (space, tool) = match name.split_once("__") {
        Some((space, tool)) => (NAMESPACES.iter().find(|(n, _)| *n == space).map(|(_, p)| *p)?, tool),
        None => ("", name),
    };
    PACKAGES
        .iter()
        .find(|(package, tools)| (space.is_empty() || space == *package) && tools.contains(&tool))
        .map(|(package, _)| *package)
}

/// The tools code mode's `exec` calls: each `tools.<name>(`.
fn called(code: &str) -> impl Iterator<Item = &str> {
    code.match_indices("tools.").filter_map(|(at, _)| {
        let before = code[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            return None;
        }
        let rest = &code[at + "tools.".len()..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let name = &rest[..end];
        (!name.is_empty() && rest[end..].trim_start().starts_with('(')).then_some(name)
    })
}

/// The packages one rollout payload used: a call by name, a collaboration
/// item, an image looked at, or a tool called from code mode's `exec`.
/// Never a shell command's words, which may name a tool without calling it.
fn codex_packages(payload: &Value) -> Vec<&'static str> {
    let mut found = Vec::new();
    match payload["type"].as_str().unwrap_or("") {
        "function_call" | "custom_tool_call" => {
            found.extend(package_of(payload["name"].as_str().unwrap_or("")));
            if payload["name"] == "exec" {
                found.extend(called(payload["input"].as_str().unwrap_or("")).filter_map(package_of));
            }
        }
        "item_completed" => match payload["item"]["type"].as_str().unwrap_or("") {
            "CollabAgentToolCall" => found.push("collaboration"),
            "ImageView" => found.push("image_media"),
            _ => {}
        },
        _ => {}
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_lines(log: Log, lines: &[&str]) -> Session {
        let mut session = Session::default();
        let mut running = HashMap::new();
        for line in lines {
            read_line(log, &serde_json::from_str(line).unwrap(), &mut running, &mut session);
        }
        session
    }

    /// What Layer would learn from a real log.
    #[test]
    #[ignore = "reads a log: LAYER_TRACE_AGENT=codex|copilot LAYER_TRACE_LOG=<file.jsonl> cargo test --lib what_a_real_log_teaches -- --ignored --nocapture"]
    fn what_a_real_log_teaches() {
        let (Ok(agent), Ok(path)) = (std::env::var("LAYER_TRACE_AGENT"), std::env::var("LAYER_TRACE_LOG")) else {
            return;
        };
        let mut s = Session::default();
        read_file(
            Log::of(&agent).unwrap(),
            path.as_ref(),
            Timestamp::from_second(0).unwrap(),
            Timestamp::now(),
            &mut s,
        );
        let failed = s.calls.iter().filter(|c| !c.ok).count();
        println!("{} prompts, {} shell calls ({failed} failed), used {:?}", s.prompts, s.calls.len(), s.used);
        let observed = super::super::super::observe::observe(&s.calls);
        println!("{} observations", observed.len());
    }

    #[test]
    fn a_codex_session_counts_its_turns_and_keeps_its_commands_and_packages() {
        let s = read_lines(
            Log::Codex,
            &[
                r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
                r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","command":["/bin/zsh","-lc","pytest -q"],"aggregated_output":"1 failed","exit_code":1,"status":"completed"}}}"#,
                r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"await tools.goals__get_goal({})"}}"#,
                r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"ImageView","path":"/a.png"}}}"#,
                r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
            ],
        );
        assert_eq!(s.prompts, 2);
        assert_eq!(s.calls, vec![ShellCall { command: "pytest -q".into(), output: "1 failed".into(), ok: false }]);
        assert!(s.used.contains("goals") && s.used.contains("image_media"));
        assert!(!s.used.contains("collaboration"));
    }

    #[test]
    fn a_tool_named_in_a_command_or_by_an_mcp_server_is_no_package() {
        assert_eq!(package_of("spawn_agent"), Some("collaboration"));
        assert_eq!(package_of("multi_agent_v1__spawn_agent"), Some("collaboration"));
        assert_eq!(package_of("mcp__tasks__spawn_agent"), None);
        assert_eq!(package_of("wait"), None);
        let code = "await tools.view_image({}); mytools.spawn_agent(); tools.goals__get_goal ({})";
        assert_eq!(called(code).collect::<Vec<_>>(), ["view_image", "goals__get_goal"]);
        let s = read_lines(
            Log::Codex,
            &[
                r#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","command":["/bin/zsh","-lc","grep view_image src"],"aggregated_output":"","exit_code":0,"status":"completed"}}}"#,
            ],
        );
        assert!(!s.used.contains("image_media"));
    }

    #[test]
    fn a_copilot_session_counts_its_prompts_and_the_servers_its_tools_belong_to() {
        let s = read_lines(
            Log::Copilot,
            &[
                r#"{"type":"user.message","data":{"content":"Fix it"}}"#,
                r#"{"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"bash","arguments":{"command":"npm test"}}}"#,
                r#"{"type":"tool.execution_complete","data":{"toolCallId":"t1","success":true,"result":{"content":"1 failing"},"shellExecution":{"exitCode":1}}}"#,
                r#"{"type":"tool.execution_start","data":{"toolCallId":"t2","toolName":"github-mcp-server-get_file_contents","arguments":{}}}"#,
            ],
        );
        assert_eq!(s.prompts, 1);
        assert_eq!(s.calls, vec![ShellCall { command: "npm test".into(), output: "1 failing".into(), ok: false }]);
        assert!(s.used.contains("github-mcp-server") && s.used.contains("github"));
        assert!(!s.used.contains("github-mcp-server-get"));
    }
}
