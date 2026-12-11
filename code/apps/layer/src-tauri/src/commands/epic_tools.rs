//! The epic chat's tools (EPIC-12): what its sub-tasks are and how far each
//! is, filing them, starting one, and passing a message to one's agents. The chat
//! orchestrates; the work is the sub-tasks' own agents'.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::config::Task;
use crate::error::{Error, Result};
use crate::mcp::{arg, required, str_prop, tool};
use crate::pty::{Activity, PaneKind};

use super::epics::{filed_of, start_sub_task_inner, tickets_not_here, view, waiting_for};
use super::AppState;

pub fn epic_tools() -> Vec<Value> {
    let epic = || str_prop("The epic's task id; by default the task you are running in");
    let sub = || str_prop("The sub-task: its title, ticket key or task id");
    vec![
        tool(
            "epic_subtasks",
            "An epic's sub-tasks, in the order they can start: each one's title, ticket, \
             task id, repositories, steps ticked of the total, the sub-tasks it waits for \
             that have not merged, its pull requests, its agents (running, and which need \
             the person), and its state: merged, changes, approved, in review, asking, \
             working, waits, ready or not filed. Then the tickets under the epic's ticket \
             that are no sub-task here yet (not_here_yet): the epic's tasks plan their \
             steps under headings that start with their keys, and File gives each a task.",
            json!({ "epic_id": epic() }),
            vec![],
        ),
        tool(
            "subtasks_file",
            "File the epic's sub-tasks not filed yet, as the epic's File does: for each, a \
             ticket under the epic's (or its existing ticket, moved under it), a task with its \
             repositories and branch, and its share of the spec. sub_tasks names which, by \
             title or ticket key; by default all. A sub-task whose ticket is already done is \
             left out (done). No agent starts and no ticket moves; subtask_start then starts \
             them. Filing again makes only what is missing. Returns what each sub-task is now, \
             the ones that failed, with why, and the ones left out as done. Layer asks the \
             person first.",
            json!({
                "epic_id": epic(),
                "sub_tasks": { "type": "array", "items": { "type": "string" }, "description": "Only these sub-tasks, by title or ticket key; by default all not filed yet" },
                "issue_type": str_prop("The tickets' type; by default the project's default"),
                "fields": { "type": "object", "description": "Fields the project requires when filing, by field id" },
                "confirm": crate::mcp::asked_prop(),
            }),
            vec![],
        ),
        tool(
            "subtask_start",
            "Start a sub-task: its default agent on its spec, as Start in the epic does, \
             and move its ticket (and the epic's, the first time) to in progress. Refused \
             while a sub-task it waits for has not merged. A ticket under the epic's that is \
             no sub-task yet (epic_subtasks' not_here_yet) starts the same way, by its key, as \
             its Start work does: a task on the ticket, in the epic's repositories or `repos`, \
             that becomes the epic's sub-task. Layer asks the person first.",
            json!({
                "epic_id": epic(),
                "sub_task": sub(),
                "agent_id": str_prop("The agent CLI to start, e.g. claude; by default yours"),
                "repos": { "type": "array", "items": { "type": "string" }, "description": "Only for a ticket not here yet: its repositories, by name from list_repos; by default the epic's" },
                "confirm": crate::mcp::asked_prop(),
            }),
            vec!["sub_task"],
        ),
        tool(
            "subtask_tell",
            "Send one message to a sub-task's running agents: typed into a terminal and \
             submitted, or sent as a prompt to a conversation. Says how many were told.",
            json!({ "epic_id": epic(), "sub_task": sub(), "text": str_prop("The message") }),
            vec!["sub_task", "text"],
        ),
    ]
}

pub fn epic_owns(name: &str) -> bool {
    matches!(name, "epic_subtasks" | "subtasks_file" | "subtask_start" | "subtask_tell")
}

/// The person's yes is `mcp.rs`'s, asked before this runs (MCP-10).
pub async fn epic_call(app: &AppHandle, name: &str, args: Value, caller: Option<&str>) -> Result<Value> {
    let state = app.state::<AppState>();
    let pane = caller.and_then(|p| state.ptys.info(p).ok());
    let epic_id = match arg(&args, "epic_id") {
        Some(id) => id.to_string(),
        None => {
            pane.as_ref().map(|p| p.task_id.clone()).ok_or_else(|| Error::Other("name the epic: epic_id".into()))?
        }
    };
    let epic = state.config.task(&epic_id)?;
    if !epic.epic {
        return Err(Error::Other(format!("{} is not an epic; give epic_id", epic.name)));
    }
    match name {
        "epic_subtasks" => subtasks(app, &epic).await,
        "subtasks_file" => {
            let issue_type = arg(&args, "issue_type").map(str::to_string);
            let fields = args.get("fields").filter(|f| f.is_object()).cloned();
            let only: Vec<String> = args
                .get("sub_tasks")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let filed = super::epic_filing::file_some(app.clone(), epic.id.clone(), issue_type, fields, &only).await?;
            let sub_tasks: Vec<_> = filed
                .epic
                .sub_tasks
                .iter()
                .map(|s| json!({ "title": s.title, "ticket": s.key, "filed": s.task_id.is_some() }))
                .collect();
            Ok(json!({ "epic": epic.name, "sub_tasks": sub_tasks, "failed": filed.failed, "done": filed.done }))
        }
        "subtask_start" => {
            let which = required(&args, "sub_task")?;
            let agent = arg(&args, "agent_id")
                .map(str::to_string)
                .or_else(|| pane.and_then(|p| p.agent_id))
                .unwrap_or_else(|| "claude".into());
            let task = match sub_task(&state, &epic, which) {
                Ok(task) => task,
                // A ticket already under the epic's in Jira. With no way to
                // start one, a chat asked to start three made three tasks
                // with no ticket, outside the epic.
                Err(not_filed) => {
                    return match start_ticket_under(app, &epic, which, &args, agent).await? {
                        Some(started) => Ok(started),
                        None => Err(not_filed),
                    }
                }
            };
            let started = start_sub_task_inner(app, task.id.clone(), agent, false).await?;
            Ok(json!({ "started": task.name, "pane_id": started.pane.id, "ticket_moved_to": started.moved }))
        }
        "subtask_tell" => {
            let task = sub_task(&state, &epic, required(&args, "sub_task")?)?;
            let told = super::tasks::tell_agents(&state, &task.id, required(&args, "text")?);
            Ok(json!({ "told": told, "task": task.name }))
        }
        other => Err(Error::Other(format!("unknown tool {other}"))),
    }
}

/// Start work on `key`, a ticket under the epic's that is no sub-task yet,
/// as its row's Start work does, and make its task the epic's sub-task. None
/// when no such ticket is under the epic.
async fn start_ticket_under(
    app: &AppHandle,
    epic: &Task,
    key: &str,
    args: &Value,
    agent: String,
) -> Result<Option<Value>> {
    let key = key.trim();
    let page = tickets_not_here(app, epic).await?;
    let Some(ticket) = page.issues.into_iter().find(|t| t.key.eq_ignore_ascii_case(key)) else { return Ok(None) };
    let state = app.state::<AppState>();
    let ids = if args.get("repos").is_some_and(|r| r.as_array().is_some_and(|a| !a.is_empty())) {
        crate::mcp::resolve_repos(&state, args)?
    } else {
        super::task_repos::repositories(&state, epic).into_iter().map(|r| r.project.id).collect()
    };
    if ids.is_empty() {
        return Err(Error::Other(format!("{} names no repositories: give `repos`", epic.name)));
    }
    let started = super::start_work_on_ticket(
        app.clone(),
        app.state(),
        ticket.key.clone(),
        ids,
        Some(agent),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .await?;
    super::adopt_sub_tasks(app.clone(), epic.id.clone(), vec![started.task.id.clone()]).await?;
    if let (Some(epic_key), Ok(tracker)) = (epic.issue_key.as_deref(), super::tickets::linked_tracker(&state, epic)) {
        if tracker.ticket(epic_key).await.is_ok_and(|i| i.status_category == "new") {
            super::ticket_flow::started(&state, epic_key).await;
        }
    }
    Ok(Some(json!({ "started": started.task.name, "task_id": started.task.id, "ticket_moved_to": started.moved })))
}

/// A filed sub-task of `epic`, by title, ticket key or task id.
fn sub_task(state: &AppState, epic: &Task, which: &str) -> Result<Task> {
    let which = which.trim();
    filed_of(state, &epic.id)
        .into_iter()
        .find(|t| {
            t.id == which
                || t.issue_key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(which))
                || t.sub_task.as_ref().is_some_and(|s| s.title.eq_ignore_ascii_case(which))
        })
        .ok_or_else(|| Error::Other(format!("{} has no filed sub-task {which}; epic_subtasks lists them", epic.name)))
}

async fn subtasks(app: &AppHandle, epic: &Task) -> Result<Value> {
    let state = app.state::<AppState>();
    let e = epic.clone();
    let tab = super::blocking(app.clone(), move |state| Ok(view(state, &e))).await?;
    let github = state.config.with(|c| c.github_any_connected());
    let mut out = Vec::new();
    for sub in tab.sub_tasks {
        let Some(task) = sub.task_id.as_deref().and_then(|id| state.config.task(id).ok()) else {
            out.push(json!({ "title": sub.title, "ticket": sub.key, "steps": sub.steps, "waits_for": sub.waits_for, "state": "not filed" }));
            continue;
        };
        let panes: Vec<_> = state.ptys.list(Some(&task.id)).into_iter().filter(|p| p.kind == PaneKind::Agent).collect();
        let running = panes.iter().filter(|p| p.running).count();
        let asking = panes.iter().filter(|p| p.running && p.activity == Activity::Asking).count();
        let prs = if github { super::github::task_prs(&state, &task.id).await.unwrap_or_default() } else { Vec::new() };
        let live: Vec<_> =
            prs.iter().filter(|r| r.pr.as_ref().is_some_and(|p| p.merged || p.state == "open")).collect();
        let waits = waiting_for(app, &task).await.unwrap_or_default();
        // Verdicts only from the open ones, as the task list reads them: a
        // merged pull request's reviews are not fetched.
        let open: Vec<_> = live.iter().filter(|r| r.pr.as_ref().is_some_and(|p| !p.merged)).collect();
        let state_word = if !live.is_empty() && open.is_empty() && prs.iter().all(|r| r.error.is_none()) {
            "merged"
        } else if open.iter().any(|r| r.verdict == "changes_requested") {
            "changes"
        } else if open.iter().all(|r| r.verdict == "approved") && !open.is_empty() {
            "approved"
        } else if !live.is_empty() {
            "in review"
        } else if asking > 0 {
            "asking"
        } else if running > 0 {
            "working"
        } else if !waits.is_empty() {
            "waits"
        } else {
            "ready"
        };
        out.push(json!({
            "title": sub.title,
            "ticket": sub.key,
            "task_id": task.id,
            "repos": sub.repos,
            "steps": sub.steps,
            "done": sub.done,
            "waits_for": waits,
            "pull_requests": live.iter().filter_map(|r| r.pr.as_ref().map(|p| json!({ "repo": r.repo, "url": p.url, "merged": p.merged, "verdict": r.verdict }))).collect::<Vec<_>>(),
            "agents": { "running": running, "need_you": asking },
            "state": state_word,
        }));
    }
    // The person sees them in the tracker under the epic; a chat that could
    // not, said the epic had none (EPIC-14).
    let not_here = match tickets_not_here(app, epic).await {
        Ok(page) => json!(page
            .issues
            .iter()
            .map(|t| json!({ "ticket": t.key, "summary": t.summary, "status": t.status }))
            .collect::<Vec<_>>()),
        Err(e) => json!({ "error": e.to_string() }),
    };
    Ok(json!({ "epic": epic.name, "planned": tab.planned, "sub_tasks": out, "not_here_yet": not_here }))
}
