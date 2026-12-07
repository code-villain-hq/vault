//! Routines' tools for chats (ROUT-11): a chat's agent lists, makes,
//! changes, runs and deletes routines as the Routines view does, through
//! the same functions, so the view shows each change as it happens. Only a
//! chat is offered them: an agent at work on a task has no reason to set
//! up what runs on this Mac every morning.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::mcp::{bool_prop, confirm_prop, required, str_prop, tool};
use crate::routines::{self, Routine, RoutineView, Run};

use super::panes::CHAT_TASK_ID;
use super::routines::{create, delete, start, update, RoutinePatch};
use super::AppState;

/// How many of a routine's runs `list_routines` tells of, newest first.
const RUNS: usize = 5;

fn is_chat(state: &AppState, caller: Option<&str>) -> bool {
    caller.and_then(|id| state.ptys.info(id).ok()).is_some_and(|p| p.task_id == CHAT_TASK_ID)
}

/// The routines' tools, for a chat; none for any other caller.
pub fn routine_tools(app: &AppHandle, caller: Option<&str>) -> Vec<Value> {
    let mut tools = if is_chat(&app.state::<AppState>(), caller) { routine_listed() } else { Vec::new() };
    if super::routine_needs::answers_to(app, caller).is_some() {
        tools.extend(super::routine_needs::needs_tools());
    }
    tools
}

/// Every one of them, whoever asks: `mcp.rs`'s tests check the gate on it.
pub fn routine_listed() -> Vec<Value> {
    let fields = || {
        json!({
            "name": str_prop("What it is called in the Routines view"),
            "prompt": str_prop("What it asks: the first message of each run's chat"),
            "every": { "type": "string", "enum": ["hourly", "daily", "weekdays", "weekly"],
                       "description": "How often: hourly at a minute, daily, Monday to Friday, or weekly on a day" },
            "at": str_prop("The time on this Mac's clock, HH:MM, e.g. 08:00; an hourly routine reads only the minutes"),
            "weekday": { "type": "integer", "minimum": 0, "maximum": 6,
                         "description": "For weekly: 0 is Monday, 6 Sunday" },
            "agent_id": str_prop("An agent that runs as a conversation, e.g. claude; by default the Henchman's"),
            "model": str_prop("Its model; empty lets the agent decide"),
            "effort": str_prop("low, medium or high; empty lets the agent decide"),
            "on": bool_prop("Whether it runs: on its schedule, or on each new ticket with its label. \
                             One on a ticket is made off; turning it on needs confirm"),
            "starts": { "type": "string", "enum": ["schedule", "ticket"],
                        "description": "What starts it: its schedule (the default), or a ticket that gets its label" },
            "project": str_prop("On a ticket: the tracker's project, a Jira project key or a workspace repository as owner/name"),
            "label": str_prop("On a ticket: the label that starts a ticket"),
            "does": { "type": "string", "enum": ["plan", "pr"],
                      "description": "On a ticket: plan, then wait for the user's Go on (the default), or straight to draft pull requests" },
            "limits": { "type": "object", "description": "What a run may do without the user, each 0 to 20; raising one needs confirm",
                        "properties": {
                            "at_once": { "type": "integer" }, "per_day": { "type": "integer" },
                            "prs": { "type": "integer" }, "tickets": { "type": "integer" },
                            "comments": { "type": "integer" },
                            "slack": { "type": "integer", "description": "slack_post calls, each run, to the channel set in the app; the only limit a routine on a schedule uses" } } },
            "quiet": bool_prop("Only when it needs me: finished runs, and the agents of tasks its runs \
                                 made, tell nobody; they call routine_needs_you when they need the user"),
            "confirm": confirm_prop()
        })
    };
    let mut change = fields();
    change["id"] = str_prop("The routine's id, from list_routines");
    vec![
        tool(
            "list_routines",
            "The routines on this Mac: prompts Layer runs on a schedule, each run a new chat, \
             or on each ticket that gets a label, each run a task. What each asks, what starts it, \
             with which agent and limits, whether it is on, when it runs next, \
             and its newest runs with what they said.",
            json!({}),
            vec![],
        ),
        tool(
            "create_routine",
            "Make a routine: a prompt Layer asks on a schedule, each time as a new chat. \
             It waits for its first time; run_routine runs it now. Returns it.",
            fields(),
            vec!["name", "prompt"],
        ),
        tool(
            "update_routine",
            "Change a routine. A field left out stays. Another time, or turning it on, \
             waits for the next time. Returns it.",
            change,
            vec!["id"],
        ),
        tool(
            "run_routine",
            "Run a routine now, whatever its schedule, as a new chat. Refused while its \
             last run still works or asks, or while it asks nothing.",
            json!({ "id": str_prop("The routine's id, from list_routines") }),
            vec!["id"],
        ),
        tool(
            "delete_routine",
            "Delete a routine and all its runs, stopping one still at work.",
            json!({ "id": str_prop("The routine's id, from list_routines"), "confirm": confirm_prop() }),
            vec!["id"],
        ),
    ]
}

pub fn routine_owns(name: &str) -> bool {
    matches!(
        name,
        "list_routines" | "create_routine" | "update_routine" | "run_routine" | "delete_routine" | "routine_needs_you"
    )
}

/// The confirm gate is `mcp.rs`'s: `delete_routine` is in its `DANGER` list.
pub async fn routine_call(app: &AppHandle, name: &str, args: Value, caller: Option<&str>) -> Result<Value> {
    if name == "routine_needs_you" {
        // It writes the runs down: off the runtime, as every other.
        let (handle, caller) = (app.clone(), caller.map(str::to_string));
        return super::blocking(app.clone(), move |_| {
            super::routine_needs::needs_call(&handle, args, caller.as_deref())
        })
        .await;
    }
    if !is_chat(&app.state::<AppState>(), caller) {
        return Err(Error::Other(format!("{name} is for chats; this pane is not a chat")));
    }
    let handle = app.clone();
    let name = name.to_string();
    super::blocking(app.clone(), move |state| match name.as_str() {
        "list_routines" => {
            let view = routines::read(&handle, state.config.folder(), |all| all.view());
            Ok(json!({ "routines": view.routines.iter().map(|r| shown(r, &view.runs)).collect::<Vec<_>>() }))
        }
        "create_routine" => {
            let fields = patch(&args)?;
            asked(&fields, &Routine::default(), &args)?;
            let id = create(&handle, state, fields)?;
            one(&handle, state, &id)
        }
        "update_routine" => {
            let id = required(&args, "id")?.to_string();
            let fields = patch(&args)?;
            let was =
                routines::read(&handle, state.config.folder(), |all| all.routines.iter().find(|r| r.id == id).cloned())
                    .ok_or_else(|| Error::NotFound(format!("routine {id}")))?;
            asked(&fields, &was, &args)?;
            update(&handle, state, &id, fields)?;
            one(&handle, state, &id)
        }
        "run_routine" => {
            let run = start(&handle, state, required(&args, "id")?, None, false)?;
            Ok(run_shown(&run))
        }
        "delete_routine" => {
            delete(&handle, state, required(&args, "id")?)?;
            Ok(json!({ "deleted": true }))
        }
        other => Err(Error::Other(format!("unknown tool {other}"))),
    })
    .await
}

/// Turning on a routine on a ticket, or raising a limit, lets it act while
/// nobody watches: only with the user's yes (ROUT-11).
fn asked(fields: &RoutinePatch, was: &Routine, args: &Value) -> Result<()> {
    if fields.needs_yes(was) && args.get("confirm").and_then(Value::as_bool) != Some(true) {
        return Err(Error::Other(
            "Turning on a routine that starts on a ticket, or raising its limits, lets it act while \
             nobody watches. Ask the user, then call again with confirm: true."
                .into(),
        ));
    }
    Ok(())
}

/// The fields of a routine the call sets; `id` and `confirm` are not one.
fn patch(args: &Value) -> Result<RoutinePatch> {
    serde_json::from_value(args.clone()).map_err(|e| Error::Other(format!("Those fields are not a routine's: {e}")))
}

fn one(app: &AppHandle, state: &AppState, id: &str) -> Result<Value> {
    let view = routines::read(app, state.config.folder(), |all| all.view());
    let r =
        view.routines.iter().find(|r| r.routine.id == id).ok_or_else(|| Error::NotFound(format!("routine {id}")))?;
    Ok(shown(r, &view.runs))
}

fn shown(r: &RoutineView, runs: &[Run]) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        for kept in ["last_due", "started", "fresh"] {
            o.remove(kept);
        }
        o.insert(
            "runs".into(),
            runs.iter().filter(|x| x.routine_id == r.routine.id).take(RUNS).map(run_shown).collect(),
        );
    }
    v
}

fn run_shown(run: &Run) -> Value {
    json!({
        "id": run.id,
        "due": run.due,
        "started": run.started,
        "caught_up": run.caught_up,
        "state": run.state,
        "said": run.said,
        "ended": run.ended,
        "ticket": run.ticket,
        "title": run.title,
        "task_id": run.task_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routines::Every;

    #[test]
    fn a_tools_arguments_become_the_routines_fields_and_the_rest_is_left_out() {
        let p =
            patch(&json!({ "id": "r1", "confirm": true, "name": "Brief", "every": "weekdays", "weekday": 2 })).unwrap();
        assert_eq!(p.name.as_deref(), Some("Brief"));
        assert_eq!(p.every, Some(Every::Weekdays));
        assert_eq!(p.weekday, Some(2));
        assert!(p.prompt.is_none() && p.at.is_none() && p.on.is_none());
    }

    #[test]
    fn a_schedule_the_routines_do_not_know_is_refused_with_why() {
        let e = patch(&json!({ "every": "monthly" })).unwrap_err().to_string();
        assert!(e.contains("monthly"), "{e}");
    }

    #[test]
    fn every_tool_listed_is_one_this_module_answers() {
        for name in ["list_routines", "create_routine", "update_routine", "run_routine", "delete_routine"] {
            assert!(routine_owns(name), "{name}");
        }
        assert!(!routine_owns("list_tasks"));
    }
}
