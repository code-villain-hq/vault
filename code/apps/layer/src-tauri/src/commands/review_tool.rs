//! `request_review` for agents (REVW-13): the builder asks for Layer's
//! review when it thinks the work is done. It returns at once; the result
//! is the user's, on the task's Review tab, and an agent hears of it only
//! when the user sends it the fixes.

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::Result;
use crate::mcp::{required, str_prop, tool};

use super::review::Trigger;
use super::review_run::Start;

pub fn review_tools() -> Vec<Value> {
    vec![tool(
        "request_review",
        "Ask Layer to review a task's committed work before it is pushed: a reviewer reads each \
         repository's commits against the ticket, and a verifier checks each finding. Commit \
         first: uncommitted changes are not reviewed. It returns at once; the findings go to the \
         user on the task's Review tab, who sends you the ones to fix. After five reviews in a \
         row that nobody asked for, the next waits for the user.",
        json!({ "task_id": str_prop("Task id from list_tasks") }),
        vec!["task_id"],
    )]
}

pub async fn review_call(app: &AppHandle, args: Value) -> Result<Value> {
    let task_id = required(&args, "task_id")?.to_string();
    let handle = app.clone();
    let started =
        super::blocking(app.clone(), move |_| super::review_run::start(&handle, &task_id, Trigger::Agent)).await?;
    let said = match started {
        Start::Started => "Review started. The user sees the result on the task's Review tab.",
        Start::Running => "A review of this task is running already; its result goes to the Review tab.",
        Start::Nothing => {
            "Nothing to review: no repository of this task has commits since its branch point. Commit first."
        }
        Start::Held => {
            "Not started: five reviews in a row ran without the user asking. The next waits for them to press Review."
        }
    };
    Ok(json!({ "status": started, "message": said }))
}
