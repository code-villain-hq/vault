//! Leaving out the tools a repository's agents never use (ECON-2), after
//! TokenEconomizer's `toolprune/stage.py` and `tools.py`, with its
//! thresholds. Every tool an agent is offered is sent on every request: a
//! tool nobody here calls is paid for on each one.
//!
//! What can go is Claude Code's own tools in `CANDIDATES`, Codex's packages
//! in `CODEX_PACKAGES`, and Copilot CLI's MCP servers but Layer's. For
//! Claude Code, the work surface, asking the user, plan mode, subagents
//! and the web are never left out, whatever the evidence (`PROTECTED`). MCP
//! tools are not either: Claude Code sends them deferred, as a name, so
//! leaving one out saves little, and someone who asks for their Slack
//! after five quiet sessions would find it gone. Copilot CLI sends every
//! MCP tool whole (`session.tool_baseline`), so there a server nobody
//! calls costs on every request.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// What one session did, as tool pruning needs it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Session {
    /// Prompts the person gave it.
    pub prompts: u32,
    /// Every tool it called.
    pub used: BTreeSet<String>,
    /// Its shell commands, in order, with what they printed (ECON-4).
    pub calls: Vec<super::observe::ShellCall>,
}

/// Claude Code's tools that may be left out once a repository's sessions
/// have gone without them for long enough.
pub(crate) const CANDIDATES: &[&str] = &[
    "CronCreate",
    "CronDelete",
    "CronList",
    "EnterWorktree",
    "ExitWorktree",
    "ListMcpResourcesTool",
    "LSP",
    "Monitor",
    "NotebookEdit",
    "PushNotification",
    "ReadMcpResourceTool",
    "RemoteTrigger",
    "ScheduleWakeup",
    "SendMessage",
    "Skill",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
];

/// Codex's packages, each left out by its `-c` settings: TokenEconomizer's
/// `CODEX_TOGGLES`, the ones it uses live. The web and asking the user are
/// a person's tools and are never left out.
pub(crate) const CODEX_PACKAGES: &[(&str, &[&str])] = &[
    (
        "collaboration",
        &["include_collaboration_mode_instructions=false", "agents.enabled=false", "features.multi_agent=false"],
    ),
    ("goals", &["features.goals=false"]),
    ("image_media", &["features.view_image=false"]),
];

/// What can be left out of a launch of `agent`.
pub(crate) fn candidates(agent: &str) -> Vec<String> {
    match agent {
        "claude" => CANDIDATES.iter().map(|t| (*t).to_string()).collect(),
        "codex" => CODEX_PACKAGES.iter().map(|(p, _)| (*p).to_string()).collect(),
        "copilot" => copilot_servers(),
        _ => Vec::new(),
    }
}

/// Copilot CLI's MCP servers: its own GitHub one and those in its config,
/// never Layer's, which is how its agents reach the app.
fn copilot_servers() -> Vec<String> {
    #[allow(deprecated)]
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let config = super::guard::logs::copilot_home(&home).join("mcp-config.json");
    let configured = std::fs::read(config)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("mcpServers")?.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()))
        .unwrap_or_default();
    std::iter::once("github-mcp-server".to_string())
        .chain(configured)
        .filter(|s| s != crate::mcp::SERVER_NAME)
        .collect()
}

/// Never left out. Not in `CANDIDATES` either; kept as a list so a
/// candidate added by mistake is caught by a test.
#[cfg(test)]
const PROTECTED: &[&str] = &[
    "Agent",
    "AskUserQuestion",
    "Bash",
    "Edit",
    "EnterPlanMode",
    "ExitPlanMode",
    "Glob",
    "Grep",
    "MultiEdit",
    "Read",
    "Task",
    "ToolSearch",
    "WebFetch",
    "WebSearch",
    "Write",
];

/// Unused over this many prompts, across at least `MIN_SESSIONS`
/// sessions; or over `SESSIONS` sessions however few their prompts.
const PROMPTS: u32 = 10;
const MIN_SESSIONS: u32 = 2;
const SESSIONS: u32 = 5;
/// A notebook is rare but real: three times the evidence before its tool
/// goes.
const SLOW: &[&str] = &["NotebookEdit"];

/// How long a tool has gone unused here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Streak {
    pub prompts: u32,
    pub sessions: u32,
}

/// One agent's evidence about tools, in one repository.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ToolEvidence {
    /// Sessions learned from.
    #[serde(default)]
    pub sessions: u32,
    /// Every tool ever seen in use here: never left out again.
    #[serde(default)]
    pub used: BTreeSet<String>,
    #[serde(default)]
    pub streaks: BTreeMap<String, Streak>,
    /// Tools the person gave back: never left out again.
    #[serde(default)]
    pub given_back: BTreeSet<String>,
}

impl ToolEvidence {
    /// Learn from a session that ended. One without a prompt says nothing
    /// of what the work needs.
    pub fn after_session(&mut self, session: &Session, candidates: &[String]) {
        if session.prompts == 0 {
            return;
        }
        self.sessions += 1;
        self.used.extend(session.used.iter().cloned());
        for tool in candidates {
            let streak = self.streaks.entry(tool.clone()).or_default();
            if session.used.contains(tool) {
                *streak = Streak::default();
            } else {
                streak.prompts = streak.prompts.saturating_add(session.prompts);
                streak.sessions = streak.sessions.saturating_add(1);
            }
        }
    }

    /// The tools to leave out of the next launch here, sorted.
    pub fn left_out(&self, candidates: &[String]) -> BTreeSet<String> {
        candidates
            .iter()
            .filter(|t| !self.used.contains(*t) && !self.given_back.contains(*t))
            .filter(|t| {
                let Some(streak) = self.streaks.get(*t) else { return false };
                let times = if SLOW.contains(&t.as_str()) { 3 } else { 1 };
                (streak.prompts >= PROMPTS * times && streak.sessions >= MIN_SESSIONS * times)
                    || streak.sessions >= SESSIONS * times
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(prompts: u32, used: &[&str]) -> Session {
        Session { prompts, used: used.iter().map(|t| (*t).to_string()).collect(), ..Session::default() }
    }

    fn after(sessions: &[Session]) -> ToolEvidence {
        let mut e = ToolEvidence::default();
        sessions.iter().for_each(|s| e.after_session(s, &candidates("claude")));
        e
    }

    impl ToolEvidence {
        fn out(&self) -> BTreeSet<String> {
            self.left_out(&candidates("claude"))
        }
    }

    #[test]
    fn a_tool_goes_after_ten_unused_prompts_over_two_sessions() {
        let e = after(&[session(6, &[]), session(3, &[])]);
        assert!(!e.out().contains("Skill"), "nine prompts is not yet ten");
        let e = after(&[session(6, &[]), session(4, &[])]);
        assert!(e.out().contains("Skill"));
        let e = after(&[session(40, &[])]);
        assert!(!e.out().contains("Skill"), "one long session is still one session");
    }

    #[test]
    fn a_tool_goes_after_five_unused_sessions_however_short() {
        let e = after(&[session(1, &[]), session(1, &[]), session(1, &[]), session(1, &[])]);
        assert!(e.out().is_empty());
        let e = after(&[session(1, &[]), session(1, &[]), session(1, &[]), session(1, &[]), session(1, &[])]);
        assert!(e.out().contains("TodoWrite"));
    }

    #[test]
    fn a_tool_ever_used_here_or_given_back_is_never_left_out() {
        let mut quiet: Vec<Session> = (0..9).map(|_| session(5, &[])).collect();
        quiet.insert(0, session(2, &["Skill"]));
        let mut e = after(&quiet);
        assert!(!e.out().contains("Skill"));
        assert!(e.out().contains("TodoWrite"));
        e.given_back.insert("TodoWrite".into());
        assert!(!e.out().contains("TodoWrite"));
    }

    #[test]
    fn a_notebook_tool_needs_three_times_the_evidence() {
        let five: Vec<Session> = (0..5).map(|_| session(1, &[])).collect();
        assert!(!after(&five).out().contains("NotebookEdit"));
        let fifteen: Vec<Session> = (0..15).map(|_| session(1, &[])).collect();
        assert!(after(&fifteen).out().contains("NotebookEdit"));
    }

    #[test]
    fn a_session_without_a_prompt_teaches_nothing() {
        let e = after(&(0..9).map(|_| session(0, &[])).collect::<Vec<_>>());
        assert_eq!(e, ToolEvidence::default());
    }

    #[test]
    fn a_codex_package_goes_as_a_tool_does_and_layers_server_never() {
        let codex = candidates("codex");
        let mut e = ToolEvidence::default();
        for _ in 0..5 {
            e.after_session(&session(1, &["goals"]), &codex);
        }
        assert_eq!(e.left_out(&codex), ["collaboration", "image_media"].map(String::from).into());
        assert!(!candidates("copilot").contains(&crate::mcp::SERVER_NAME.to_string()));
        assert!(candidates("copilot").contains(&"github-mcp-server".to_string()));
    }

    #[test]
    fn no_protected_tool_is_ever_a_candidate() {
        for tool in PROTECTED {
            assert!(!CANDIDATES.contains(tool), "{tool}");
        }
    }
}
