//! A chat's message to the agents at work in a task (CHAT-9). The Slack
//! bot's chat heard a clue in its thread for the agent on a ticket and had
//! no way to pass it on: it left a comment on the ticket, which the agent
//! may never read. Told as the Henchman tells one (HEN-4), through the same
//! `tell_from`, so the same panes are refused.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::config::Task;
use crate::error::{Error, Result};
use crate::mcp::{required, str_prop, tool};
use crate::pty::{PaneKind, PtyManager};

use super::henchman::is_henchman;
use super::henchman_tools::pane_name;
use super::pane_tell::tell_from;
use super::panes::CHAT_TASK_ID;
use super::AppState;

/// Where a message too long to type is left for a terminal agent.
const MESSAGE_FILE: &str = "CHAT_MESSAGE.md";

/// Whether `caller` is a chat's agent other than the Henchman, which has
/// `pane_tell`.
pub(crate) fn chat_tell_offered(ptys: &PtyManager, caller: Option<&str>) -> bool {
    caller.and_then(|id| ptys.info(id).ok()).is_some_and(|p| p.task_id == CHAT_TASK_ID && !is_henchman(&p))
}

/// The tool, for a chat; none for any other caller.
pub fn chat_tell_tools(app: &AppHandle, caller: Option<&str>) -> Vec<Value> {
    if chat_tell_offered(&app.state::<AppState>().ptys, caller) {
        chat_tell_listed()
    } else {
        Vec::new()
    }
}

/// The tool, whoever asks: `mcp.rs`'s tests read it.
pub fn chat_tell_listed() -> Vec<Value> {
    vec![tool(
        "task_tell",
        "Send one message to the agents running in a task: typed into a terminal and \
         submitted, or sent as a prompt to a conversation, marked as from a chat. For \
         something the agent should know that it was not told: a clue from the user or \
         from a Slack thread, a detail of the ticket. Name the task by its ticket key, \
         task id or name. Says which agents were told and which were left out, with why: \
         one at a permission question is the user's to answer. With no agent running, \
         nothing is sent: tell the user.",
        json!({
            "task": str_prop("The task: its ticket key (ACME-12), task id or name"),
            "text": str_prop("The message"),
        }),
        vec!["task", "text"],
    )]
}

pub fn chat_tell_owns(name: &str) -> bool {
    name == "task_tell"
}

pub async fn chat_tell_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let state = app.state::<AppState>();
    if !chat_tell_offered(&state.ptys, caller) {
        return Err(Error::Other("task_tell is a chat's: an agent in a task works on its own task".into()));
    }
    let which = required(&args, "task")?;
    let text = required(&args, "text")?;
    let task = state
        .config
        .with(|c| task_called(&c.tasks, which).cloned())
        .ok_or_else(|| Error::Other(format!("no task is {which}: list_tasks lists them")))?;
    let agents: Vec<_> =
        state.ptys.list(Some(&task.id)).into_iter().filter(|p| p.kind == PaneKind::Agent && p.running).collect();
    if agents.is_empty() {
        return Err(Error::Other(format!(
            "no agent is running in {}: nothing was sent; tell the user",
            task.issue_key.as_deref().unwrap_or(&task.name)
        )));
    }
    let (mut told, mut left_out) = (Vec::new(), Vec::new());
    for pane in &agents {
        match tell_from(&state, &pane.id, text, "a chat", MESSAGE_FILE) {
            Ok(_) => told.push(pane_name(pane)),
            Err(e) => left_out.push(json!({ "agent": pane_name(pane), "why": e.to_string() })),
        }
    }
    Ok(json!({ "task": task.name, "told": told, "left_out": left_out }))
}

/// A task by its id, ticket key or name; the key and name in any case.
fn task_called<'a>(tasks: &'a [Task], which: &str) -> Option<&'a Task> {
    let which = which.trim();
    tasks.iter().find(|t| t.id == which).or_else(|| {
        tasks.iter().find(|t| {
            t.issue_key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(which)) || t.name.eq_ignore_ascii_case(which)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, key: Option<&str>, name: &str) -> Task {
        serde_json::from_value(json!({
            "id": id, "name": name, "root": "/tmp", "branch": id,
            "issue_key": key, "created_at": "2026-12-08T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn a_task_is_found_by_its_id_its_ticket_key_or_its_name_in_any_case() {
        let tasks = vec![task("t1", Some("DT-23140"), "Fix the homepage header"), task("t2", None, "Tidy the logs")];
        assert_eq!(task_called(&tasks, "t1").map(|t| &t.id), Some(&"t1".to_string()));
        assert_eq!(task_called(&tasks, " dt-23140 ").map(|t| &t.id), Some(&"t1".to_string()));
        assert_eq!(task_called(&tasks, "tidy the logs").map(|t| &t.id), Some(&"t2".to_string()));
        assert!(task_called(&tasks, "DT-1").is_none());
    }
}
