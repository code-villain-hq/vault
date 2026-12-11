//! `create_task` for agents (CHAT-3, MCP-7): a task with no ticket, and
//! optionally an agent started in it with a prompt. A routine's run once made
//! such a task for work it was not to do itself, and left it standing empty:
//! nothing could hand the work on to an agent of the task's own.
//!
//! `start_work` (MCP-8), the same from a ticket. Its agent was told the
//! ticket and nothing else: a Slack chat that had found a bug's cause, down
//! to the commit, could not pass it on, and the task's agent had to find it
//! again from the ticket's text.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::agents;
use crate::error::{Error, Result};
use crate::mcp::{arg, caller_chat, required, resolve_repos, str_prop, tool};

use super::panes::{start_agent, Resume};
use super::AppState;

pub fn task_tools() -> Vec<Value> {
    vec![
        tool(
            "start_work",
            "Create a task from a Jira issue: a worktree in each named repository, \
             all on one branch, optionally with an agent started in it. Give `prompt` \
             to tell that agent what you already know: it reads it after the ticket.",
            json!({
                "issue_key": str_prop("Jira issue key"),
                "repos": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Repository names from list_repos"
                },
                "agent": str_prop("Agent id to launch, e.g. claude. Omit for worktrees only."),
                "prompt": str_prop("What the agent should know beyond the ticket: what you found, what to check"),
                "branch_suffix": str_prop("Optional suffix appended to the ticket key"),
                "base": str_prop("Branch to cut from in every repo. Each repo's default when omitted.")
            }),
            vec!["issue_key", "repos"],
        ),
        tool(
            "create_task",
            "Create a task with no Jira ticket behind it: a worktree in each named \
         repository, all on one branch. Give `agent` and `prompt` to hand the work to \
         an agent started in the task, rather than doing it yourself.",
            json!({
                "name": str_prop("What the work is; the branch is derived from it"),
                "repos": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Repository names from list_repos"
                },
                "branch": str_prop("Explicit branch name, overriding the derived one"),
                "base": str_prop("Branch to cut from in every repo. Each repo's default when omitted."),
                "agent": str_prop("Agent id to start in the task, e.g. claude. Omit for worktrees only."),
                "prompt": str_prop("The agent's first message: the work, with what it needs to know"),
            }),
            vec!["name", "repos"],
        ),
    ]
}

/// An epic's chat starts its work as sub-tasks. Asked to start three of its
/// tickets, one made three tasks with `create_task` instead: no ticket, not
/// under the epic, and nothing in the epic showed them.
fn not_from_an_epic(state: &AppState, caller: Option<&str>, tool: &str) -> Result<()> {
    let epic = caller
        .and_then(|p| state.ptys.info(p).ok())
        .and_then(|p| state.config.task(&p.task_id).ok())
        .is_some_and(|t| t.epic);
    if epic {
        return Err(Error::Other(format!(
            "{tool} is not for an epic: its tasks would not be the epic's. subtask_start starts \
             a sub-task, or a ticket under the epic's by its key; new work is first a ticket \
             under the epic, after the person says so."
        )));
    }
    Ok(())
}

/// The agent to start, checked before any worktree is made, so a typo never
/// leaves a task behind with nobody in it.
fn wanted_agent(args: &Value) -> Result<Option<(String, Option<String>)>> {
    let prompt = arg(args, "prompt").map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
    match arg(args, "agent").map(str::trim).filter(|a| !a.is_empty()) {
        Some(id) if agents::find(id).is_some() => Ok(Some((id.to_string(), prompt))),
        Some(id) => {
            let known: Vec<&str> = agents::AGENTS.iter().map(|a| a.id).collect();
            Err(Error::NotFound(format!("no agent {id}; known: {}", known.join(", "))))
        }
        None if prompt.is_some() => Err(Error::Other("a prompt needs an agent to read it: give `agent`".into())),
        None => Ok(None),
    }
}

/// `start_work`: the ticket's task, its agent told the ticket and then the
/// caller's prompt. A bad agent is refused before Jira is asked or a
/// worktree made, as for `create_task`.
pub async fn start_work_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let state = app.state::<AppState>();
    not_from_an_epic(&state, caller, "start_work")?;
    let issue_key = required(&args, "issue_key")?.to_string();
    let (agent, brief) = wanted_agent(&args)?.map_or((None, None), |(id, prompt)| (Some(id), prompt));
    let ids = resolve_repos(&state, &args)?;
    let chat = caller_chat(&state.ptys, caller);
    let mut started = super::start_work_on_ticket(
        app.clone(),
        state,
        issue_key,
        ids,
        agent,
        arg(&args, "branch_suffix").map(str::to_string),
        arg(&args, "base").map(str::to_string),
        None,
        None,
        None,
        None,
        brief,
    )
    .await?;
    if let Some(room) = chat {
        let task = started.task.clone();
        started.task = super::blocking(app.clone(), move |s| super::link_chat(s, task, room)).await?;
    }
    Ok(serde_json::to_value(started)?)
}

/// The ticket's prompt, then what the agent that started the task adds
/// (MCP-8), so the task's agent starts from what is already known.
pub(super) fn with_brief(prompt: String, brief: Option<&str>) -> String {
    match brief {
        Some(brief) => format!("{prompt}\n\nThe agent that started this task adds:\n\n{brief}"),
        None => prompt,
    }
}

pub async fn task_tool_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let state = app.state::<AppState>();
    not_from_an_epic(&state, caller, "create_task")?;
    let agent = wanted_agent(&args)?;
    let req = super::NewTask {
        name: required(&args, "name")?.to_string(),
        project_ids: resolve_repos(&state, &args)?,
        branch: arg(&args, "branch").map(str::to_string),
        branch_suffix: None,
        base: arg(&args, "base").map(str::to_string),
        issue_key: None,
        issue_url: None,
        epic_key: None,
        epic: false,
        sub_task: None,
        toolset: None,
    };
    let chat = caller_chat(&state.ptys, caller);
    let handle = app.clone();
    let (task, pane) = super::blocking(app.clone(), move |s| {
        let task = super::new_task(s, req)?;
        // A routine's run hands it work: the task answers to that routine.
        let quiet = chat.as_deref().and_then(|room| handed(&handle, s, room, &task.id));
        let task = match chat {
            Some(room) => super::link_chat(s, task, room)?,
            None => task,
        };
        let Some((agent, prompt)) = agent else { return Ok((task, None)) };
        // The same ending every opening prompt gets: Spec first, if on.
        let prompt = prompt.map(|p| super::spec_work::with_spec_line(s, &task, p));
        let prompt = match quiet {
            Some(name) => Some(format!(
                "{}\n\nYou work for the routine **{name}**.{}",
                prompt.unwrap_or_default(),
                super::routines::QUIET
            )),
            None => prompt,
        };
        let pane = start_agent(&handle, s, task.id.clone(), agent, None, prompt, Resume::No, None, None, false)?;
        Ok((task, Some(pane)))
    })
    .await?;
    let mut out = serde_json::to_value(task)?;
    if let (Some(pane), Some(map)) = (pane, out.as_object_mut()) {
        map.insert("pane".into(), serde_json::to_value(pane)?);
    }
    Ok(out)
}

/// Remember `task` on the routine whose run works in `room` (ROUT-23), and
/// say whether it is quiet: its name if so.
fn handed(app: &AppHandle, state: &AppState, room: &str, task: &str) -> Option<String> {
    let id = super::routines::room_routine(state, room)?;
    crate::routines::change(app, state.config.folder(), |all| {
        let Some(r) = all.routines.iter_mut().find(|r| r.id == id) else { return (None, false) };
        r.hand(task);
        (r.quiet.then(|| r.name.clone()), true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_named_is_started_with_its_prompt() {
        let got = wanted_agent(&json!({ "agent": "claude", "prompt": " Merge the green Dependabot PRs " })).unwrap();
        assert_eq!(got, Some(("claude".to_string(), Some("Merge the green Dependabot PRs".to_string()))));
        assert_eq!(wanted_agent(&json!({ "agent": "claude" })).unwrap(), Some(("claude".to_string(), None)));
        assert_eq!(wanted_agent(&json!({})).unwrap(), None);
    }

    #[test]
    fn start_work_takes_a_prompt_for_its_agent() {
        let tools = task_tools();
        let start = tools.iter().find(|t| t["name"] == "start_work").unwrap();
        assert!(start["inputSchema"]["properties"]["prompt"].is_object(), "{start}");
    }

    #[test]
    fn the_agent_reads_the_brief_after_the_ticket() {
        let told = with_brief("You are working on Jira issue DT-1.".into(), Some("PR #129 dropped the columns."));
        let (ticket, brief) = (told.find("DT-1").unwrap(), told.find("PR #129").unwrap());
        assert!(ticket < brief, "{told}");
        assert_eq!(with_brief("The ticket.".into(), None), "The ticket.");
    }

    #[test]
    fn an_unknown_agent_or_a_prompt_for_nobody_is_refused_before_any_worktree() {
        let err = wanted_agent(&json!({ "agent": "clade" })).unwrap_err().to_string();
        assert!(err.contains("no agent clade"), "{err}");
        let err = wanted_agent(&json!({ "prompt": "do it" })).unwrap_err().to_string();
        assert!(err.contains("needs an agent"), "{err}");
    }
}
