//! `routine_needs_you` (ROUT-23): how a routine that works end to end, and
//! the agents of the tasks it hands work to, reach the user. A quiet
//! routine's finished runs tell nobody, so this is the one way left; it is
//! offered whatever the switch, to a run and to an agent in a task one made.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::mcp::{required, str_prop, tool};
use crate::messages::{self, Kind, Level, New};
use crate::routines;
use crate::target::Target;

use super::henchman_tools::cut;
use super::panes::CHAT_TASK_ID;
use super::AppState;

/// How much of why a message keeps.
const WHY: usize = 400;

pub fn needs_tools() -> Vec<Value> {
    vec![tool(
        "routine_needs_you",
        "Tell the user that this routine's work cannot go on without them, and why: a decision \
         only they can make, access you lack, something you tried and could not fix. It is \
         their only news from a routine that tells only when it needs them, so never use it \
         for news or a summary. Call it once, then stop.",
        json!({ "why": str_prop("What you need from the user, and why, in a sentence or two") }),
        vec!["why"],
    )]
}

/// The routine a caller answers to, and where its message opens.
pub(crate) struct Answer {
    routine: String,
    target: String,
    /// A run's room, so its row says why too.
    room: Option<String>,
}

/// The routine `caller` answers to: its run's, from the run's room, or one
/// whose run handed its task work (MCP-7), or a ticket's run in it.
pub(crate) fn answers_to(app: &AppHandle, caller: Option<&str>) -> Option<Answer> {
    let state = app.state::<AppState>();
    let pane = state.ptys.info(caller?).ok()?;
    if pane.task_id == CHAT_TASK_ID {
        let routine = super::routines::room_routine(&state, &pane.cwd)?;
        let target = Target::Routine(&routine).to_string();
        return Some(Answer { routine, target, room: Some(pane.cwd) });
    }
    let task = pane.task_id.as_str();
    let routine = routines::read(app, state.config.folder(), |all| {
        let handed = all.routines.iter().find(|r| r.handed.iter().any(|t| t == task)).map(|r| r.id.clone());
        handed.or_else(|| all.task_run(task).map(|r| r.routine_id.clone()))
    })?;
    let target = Target::Pane { task, pane: &pane.id }.to_string();
    Some(Answer { routine, target, room: None })
}

/// What the message says: why, trimmed and kept short.
fn said(why: &str) -> Result<String> {
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    if why.is_empty() {
        return Err(Error::Other("Say why the user is needed.".into()));
    }
    Ok(cut(&why, WHY))
}

pub fn needs_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let why = said(required(&args, "why")?)?;
    let Answer { routine, target, room } = answers_to(app, caller).ok_or_else(|| {
        Error::Other(
            "routine_needs_you is for a routine's run, or an agent in a task one made. Ask the user here.".into(),
        )
    })?;
    let state = app.state::<AppState>();
    let name = routines::change(app, state.config.folder(), |all| {
        let name = all.routines.iter().find(|r| r.id == routine).map(|r| r.name.clone()).unwrap_or_default();
        let run = room.and_then(|room| all.runs.iter_mut().find(|r| r.room == room));
        let changed = run.is_some();
        if let Some(run) = run {
            run.said = cut(&why, 160);
        }
        (name, changed)
    });
    let title = if name.is_empty() { "A routine".to_string() } else { name };
    let body = format!("needs you: {why}");
    messages::record_all(
        app,
        vec![New {
            kind: Kind::Agent,
            level: Level::Info,
            title: title.clone(),
            body: body.clone(),
            target: Some(target.clone()),
        }],
    );
    let on = state.config.with(|c| c.ui.notify_waiting_agents);
    let away = app.get_webview_window("main").is_some_and(|w| !w.is_focused().unwrap_or(false));
    if on && away {
        let _ = super::banner(app, title, body, target);
    }
    Ok(json!({ "told": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_is_told_on_one_line_and_kept_short() {
        assert_eq!(
            said("  admin-portal needs a review\n from a person ").unwrap(),
            "admin-portal needs a review from a person"
        );
        assert_eq!(said(&"x".repeat(1000)).unwrap().chars().count(), WHY + 1);
    }

    #[test]
    fn needing_the_user_without_saying_why_is_refused() {
        assert!(said(" \n ").unwrap_err().to_string().contains("Say why"));
    }
}
