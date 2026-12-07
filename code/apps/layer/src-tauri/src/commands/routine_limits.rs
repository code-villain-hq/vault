//! Holding a routine's runs to its limits in Layer's MCP tools (ROUT-18).
//! The server knows which pane calls, from the connection and not from what
//! the agent says (MCP-9), so a run cannot name another pane to escape; a
//! live run on a ticket is counted there, before the person's yes (MCP-10).

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::routines::{self, Limits, Run, Used};

use super::AppState;

/// The outward steps a limit counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Prs,
    Tickets,
    Comments,
    /// Posts to the channel set in Settings → Slack; a run on a schedule
    /// has no task, and may post all the same.
    Slack,
}

fn step(tool: &str) -> Option<Step> {
    match tool {
        "open_prs" => Some(Step::Prs),
        "jira_create_issue" | "github_create_issue" => Some(Step::Tickets),
        "jira_comment" | "github_comment" => Some(Step::Comments),
        "slack_post" => Some(Step::Slack),
        _ => None,
    }
}

/// Who stands behind a call at Layer's MCP server, for the person's yes
/// (MCP-10, `approvals.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// An agent a person is at: Layer asks them.
    Person,
    /// A live run of a routine, which nobody waits at. Within the routine's
    /// limits it needs no question; past them it is refused, never asked.
    Routine { within_limits: bool },
    /// The Henchman, carrying out a standing order the user gave (HEN-7):
    /// the order is the user's yes, so nobody is asked.
    Order,
}

/// A call from a live run of a routine, within its limit, is counted and
/// stands as the routine's own yes (a pull request as a draft); past it, it
/// is refused, saying the limit. Any other tool from a run is a routine's
/// all the same: `Standing::Routine`, which is never asked. Any other caller
/// is a person's. `confirm` is not looked at: the agent types it itself.
pub fn routine_hold(app: &AppHandle, tool: &str, args: Value, caller: Option<&str>) -> Result<(Value, Standing)> {
    let Some(pane) = caller else {
        return Ok((args, Standing::Person));
    };
    let state = app.state::<AppState>();
    routines::change(app, state.config.folder(), |all| {
        let Some(run) = all.runs.iter().find(|r| r.state.live() && r.pane_id.as_deref() == Some(pane)) else {
            return (Ok((args, Standing::Person)), false);
        };
        let held = Standing::Routine { within_limits: false };
        let (Some(step), Some(routine)) = (step(tool), all.routines.iter().find(|r| r.id == run.routine_id)) else {
            return (Ok((args, held)), false);
        };
        if step != Step::Slack && run.task_id.is_none() {
            return (Ok((args, held)), false);
        }
        let (name, limits, run_id) = (routine.name.clone(), routine.limits, run.id.clone());
        let out = allow(&name, &limits, run, step, args);
        let counted = out.is_ok();
        if counted {
            if let Some(run) = all.run_mut(&run_id) {
                count(&mut run.used, step);
            }
        }
        (out.map(|args| (args, Standing::Routine { within_limits: true })), counted)
    })
}

/// Whether `run` may make this call on its own, and the call as it is
/// then made.
fn allow(routine: &str, limits: &Limits, run: &Run, step: Step, mut args: Value) -> Result<Value> {
    let refuse = |what: String| {
        Err(Error::Other(format!(
            "{what} Tell the user with routine_needs_you what you wanted to do. \
             (This is a run of the routine {routine}, which acts without the user only within its limits.)"
        )))
    };
    let (used, limit, what) = match step {
        Step::Prs => (run.used.prs, limits.prs, "open_prs calls"),
        Step::Tickets => (run.used.tickets, limits.tickets, "tickets filed"),
        Step::Comments => (run.used.comments, limits.comments, "comments"),
        Step::Slack => (run.used.slack, limits.slack, "Slack posts"),
    };
    let arg = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
    match step {
        Step::Prs if Some(arg("task_id").as_str()) != run.task_id.as_deref() => {
            return refuse("A run opens pull requests only for its own task.".into());
        }
        Step::Comments if !run.ticket.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&arg("key"))) => {
            return refuse("A run comments only on its own ticket.".into());
        }
        _ => {}
    }
    if used >= limit {
        return refuse(format!("This run has made {used} of its {limit} {what}."));
    }
    if step == Step::Prs {
        if let Some(o) = args.as_object_mut() {
            o.insert("draft".into(), Value::Bool(true));
        }
    }
    Ok(args)
}

fn count(used: &mut Used, step: Step) {
    match step {
        Step::Prs => used.prs += 1,
        Step::Tickets => used.tickets += 1,
        Step::Comments => used.comments += 1,
        Step::Slack => used.slack += 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run() -> Run {
        Run { id: "a".into(), task_id: Some("t1".into()), ticket: Some("ACME-7".into()), ..Default::default() }
    }

    #[test]
    fn a_pull_request_within_the_limit_is_opened_as_a_draft() {
        let args = json!({ "task_id": "t1", "title": "Fix", "draft": false });
        let out = allow("Ready", &Limits::default(), &run(), Step::Prs, args).unwrap();
        assert_eq!(out["draft"], true, "a run's pull requests are drafts (ROUT-15)");
    }

    #[test]
    fn past_the_limit_the_call_is_refused_saying_to_tell_the_user() {
        let mut r = run();
        r.used.prs = 1;
        let e = allow("Ready", &Limits::default(), &r, Step::Prs, json!({ "task_id": "t1" })).unwrap_err().to_string();
        assert!(e.contains("1 of its 1 open_prs calls"), "{e}");
        assert!(e.contains("routine_needs_you"), "{e}");
    }

    #[test]
    fn a_run_comments_only_on_its_own_ticket_and_opens_prs_only_for_its_task() {
        let limits = Limits::default();
        assert!(allow("R", &limits, &run(), Step::Comments, json!({ "key": "acme-7" })).is_ok());
        assert!(allow("R", &limits, &run(), Step::Comments, json!({ "key": "ACME-8" })).is_err());
        assert!(allow("R", &limits, &run(), Step::Prs, json!({ "task_id": "t2" })).is_err());
    }

    #[test]
    fn filing_a_ticket_or_posting_to_slack_is_refused_while_its_limit_is_zero() {
        let limits = Limits::default();
        assert!(allow("R", &limits, &run(), Step::Tickets, json!({})).is_err());
        let e = allow("R", &limits, &run(), Step::Slack, json!({})).unwrap_err().to_string();
        assert!(e.contains("0 of its 0 Slack posts"), "{e}");
    }

    #[test]
    fn a_run_on_a_schedule_posts_to_slack_within_its_limit() {
        let limits = Limits { slack: 1, ..Default::default() };
        let mut r = Run { task_id: None, ticket: None, ..run() };
        assert!(allow("Weekly", &limits, &r, Step::Slack, json!({ "text": "hi" })).is_ok());
        count(&mut r.used, Step::Slack);
        let e = allow("Weekly", &limits, &r, Step::Slack, json!({})).unwrap_err().to_string();
        assert!(e.contains("1 of its 1 Slack posts"), "{e}");
    }

    #[test]
    fn only_the_limited_tools_are_counted() {
        assert_eq!(step("github_comment"), Some(Step::Comments));
        assert_eq!(step("list_tasks"), None);
        let mut used = Used::default();
        count(&mut used, Step::Comments);
        count(&mut used, Step::Slack);
        assert_eq!((used.comments, used.prs, used.slack), (1, 0, 1));
    }
}
