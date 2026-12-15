//! A task finishes on its own once the last of its pull requests merges
//! (TASK-23), whoever merged it and whether the window is open or not:
//! every read of a task's pull requests (`read_task_prs`) is compared with
//! the one before, as the Henchman's watch does. Only the change to merged
//! starts it, so a task someone chose to keep is never finished again.

use parking_lot::Mutex;
use tauri::{AppHandle, Manager};

use crate::messages::{Kind, Level, New};
use crate::pty::{Activity, PaneInfo};

use super::github::CheckoutPr;
use super::ticket_flow::{stage, Stage};
use super::AppState;

/// Tasks being finished now, by any of the three ways (the dialog, an agent,
/// this module): two reads seeing the same merge finish once, and a click on
/// Finish task never runs beside the automatic finish it raced. That race
/// left the dialog saying "Not found: task …" about a task the other run had
/// already put away.
static FINISHING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The right to finish one task, held until dropped.
pub(crate) struct Claim(String);

/// `None` while another finish of this task is running.
pub(crate) fn claim(task_id: &str) -> Option<Claim> {
    let mut on = FINISHING.lock();
    if on.iter().any(|t| t == task_id) {
        return None;
    }
    on.push(task_id.to_string());
    Some(Claim(task_id.to_string()))
}

impl Drop for Claim {
    fn drop(&mut self) {
        FINISHING.lock().retain(|t| t != &self.0);
    }
}

/// A task's pull requests were read again: finish it if this read is the
/// one that saw the last of them merge.
pub(crate) fn seen(task_id: &str, before: &[CheckoutPr], now: &[CheckoutPr]) {
    if !became_merged(before, now) {
        return;
    }
    // Nothing finishes in tests, which have no app.
    let Some(app) = crate::workspace::app().cloned() else { return };
    let Some(claim) = claim(task_id) else { return };
    let id = task_id.to_string();
    tauri::async_runtime::spawn(async move {
        let news = finish(&app, &id).await;
        drop(claim);
        if let Some(news) = news {
            crate::messages::record_all(&app, vec![news]);
        }
    });
}

/// Open before, every pull request merged now (TKT-8's merged stage).
fn became_merged(before: &[CheckoutPr], now: &[CheckoutPr]) -> bool {
    let was_open = before.iter().any(|r| r.pr.as_ref().is_some_and(|p| p.state == "open"));
    was_open && stage(now) == Some(Stage::Merged)
}

/// Why it can't be finished without asking: an agent in it is at work.
fn busy(panes: &[PaneInfo]) -> Option<String> {
    let at_work = |p: &&PaneInfo| p.running && matches!(p.activity, Activity::Working | Activity::Asking);
    panes.iter().find(at_work).map(|p| format!("{} is still working in it.", p.title))
}

/// Finish it, and what to say about it. Nothing is said of a task that is
/// gone already, an epic or a review.
async fn finish(app: &AppHandle, task_id: &str) -> Option<New> {
    let state = app.state::<AppState>();
    let task = state.config.task(task_id).ok()?;
    if task.epic || task.review.is_some() {
        return None;
    }
    let target = Some(crate::target::Target::task(task_id).to_string());
    let kept = |why: String| New {
        kind: Kind::Pr,
        level: Level::Info,
        title: format!("{} merged, not finished", task.name),
        body: format!("{why} Finish it with Finish task when it is ready."),
        target: target.clone(),
    };
    if let Some(why) = busy(&state.ptys.list(Some(task_id))) {
        return Some(kept(why));
    }
    let landed = match super::finish_tool::merged_heads(&state, task_id).await {
        Ok(l) => l,
        Err(e) => return Some(kept(e.to_string())),
    };
    // Where TASK-9 would pre-select, and nowhere when that is a guess.
    let ticket = match super::finish_tool::jira_key(&state, &task) {
        Some(key) => match super::finish_tool::closing(&state, key, None).await {
            Ok(c) => Some((key.to_string(), c)),
            Err(e) => return Some(kept(e.to_string())),
        },
        None => None,
    };
    let transition = ticket.as_ref().and_then(|(_, c)| c.chosen.as_ref()).map(|t| t.id.clone());
    let done = match super::tasks::finish_claimed(app.clone(), task_id.to_string(), transition, landed, false).await {
        Ok(d) => d,
        Err(e) => return Some(kept(e.to_string())),
    };
    if let Some(r) = done.repos.iter().find(|r| !r.ok) {
        return Some(kept(format!("{}: {}.", r.repo, r.detail)));
    }
    let deleted = done.branches.iter().filter(|b| b.detail == "deleted").count();
    let left = done.branches.iter().filter(|b| !b.ok).count();
    let mut body = format!("Every pull request merged. Worktrees removed, {deleted} branch{} deleted", plural(deleted));
    if left > 0 {
        body.push_str(&format!(", {left} kept with work of its own"));
    }
    body.push('.');
    if let Some((key, c)) = ticket {
        let said = match (c.already, c.chosen, done.ticket_moved, done.ticket_error) {
            (Some(status), ..) => format!("{key} was already {status}."),
            (_, Some(t), true, _) => format!("{key} → {}.", t.to_status),
            (.., Some(e)) => format!("{key} was not moved: {e}"),
            _ => format!("{key} stays where it is: more than one done status, and none chosen for merged work."),
        };
        body = format!("{body} {said}");
    }
    Some(New { kind: Kind::Pr, level: Level::Success, title: format!("Finished {}", task.name), body, target: None })
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "es"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::github::PullRequest;

    fn row(state: &str, merged: bool) -> CheckoutPr {
        CheckoutPr {
            source: None,
            checkout_id: "c".into(),
            repo: "api".into(),
            pr: Some(PullRequest {
                number: 1,
                title: "t".into(),
                state: state.into(),
                draft: false,
                author: "me".into(),
                head: "ACME-1".into(),
                head_sha: "abc".into(),
                base: "main".into(),
                url: String::new(),
                mergeable_state: None,
                merged,
                comments: 0,
                review_comments: 0,
            }),
            checks: Vec::new(),
            checks_state: Default::default(),
            reviews: Vec::new(),
            past: Vec::new(),
            verdict: "none".into(),
            base: "main".into(),
            changed: 0,
            to_reply: 0,
            error: None,
        }
    }

    #[test]
    fn one_finish_of_a_task_runs_at_a_time() {
        let first = claim("task-once");
        assert!(first.is_some());
        assert!(claim("task-once").is_none());
        assert!(claim("task-other").is_some());
        drop(first);
        assert!(claim("task-once").is_some());
    }

    #[test]
    fn the_read_that_sees_the_last_merge_finishes_the_task() {
        assert!(became_merged(&[row("open", false)], &[row("closed", true)]));
    }

    #[test]
    fn a_task_merged_before_this_read_is_left_to_finish_task() {
        assert!(!became_merged(&[row("closed", true)], &[row("closed", true)]));
    }

    #[test]
    fn one_pull_request_still_open_keeps_the_task() {
        let mut other = row("open", false);
        other.checkout_id = "d".into();
        assert!(!became_merged(&[row("open", false), other.clone()], &[row("closed", true), other]));
    }

    #[test]
    fn work_the_merged_pull_request_lacks_keeps_the_task() {
        let mut now = row("closed", true);
        now.changed = 2;
        assert!(!became_merged(&[row("open", false)], &[now]));
    }

    #[test]
    fn closed_without_merging_finishes_nothing() {
        assert!(!became_merged(&[row("open", false)], &[row("closed", false)]));
    }

    #[test]
    fn many_branches_read_as_a_plural() {
        assert_eq!(plural(1), "");
        assert_eq!(plural(2), "es");
    }
}
