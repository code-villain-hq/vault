//! A task finishes on its own once the last of its pull requests merges
//! (TASK-23), whoever merged it and whether the window is open or not:
//! every read of a task's pull requests (`read_task_prs`) asks. One Layer
//! never saw open merged before it watched: the person is asked first
//! (TASK-24). One they chose to keep is left alone.

use code_villain_time::Timestamp;
use parking_lot::Mutex;
use tauri::{AppHandle, Manager};

use crate::config::Task;
use crate::error::Result;
use crate::messages::{Kind, Level, New};

use super::github::CheckoutPr;
use super::merged_tasks::{self, MergedState, MergedTask, Read};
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

/// A task's pull requests were read again (TASK-23). Asked at every read, not
/// only the one that sees the merge: a task passed over once, for an agent at
/// work or a commit nobody had pushed, was never tried again.
pub(crate) fn seen(state: &AppState, task_id: &str, rows: &[CheckoutPr]) {
    let read = merged_tasks::read(rows);
    if read == Read::Open {
        merged_tasks::opened(state, task_id);
    }
    // Nothing finishes in tests, which have no app.
    let Some(app) = crate::workspace::app().cloned() else { return };
    match read {
        Read::Unknown => {}
        Read::Open | Read::Nothing => merged_tasks::show(&app, task_id, None),
        Read::Merged => {
            let Some(claim) = claim(task_id) else { return };
            let (id, rows) = (task_id.to_string(), rows.to_vec());
            tauri::async_runtime::spawn(async move {
                settle(&app, &id, rows).await;
                drop(claim);
            });
        }
    }
}

/// What to do with a merged task: finish it, or say why not.
async fn settle(app: &AppHandle, task_id: &str, rows: Vec<CheckoutPr>) {
    let state = app.state::<AppState>();
    let Ok(task) = state.config.task(task_id) else { return };
    let known = merged_tasks::landing(&state, task_id);
    if task.epic || task.review.is_some() || known.keep {
        return merged_tasks::show(app, task_id, None);
    }
    let held = match obstacle(app, task_id, rows, known.waited).await {
        Ok(None) if known.open_seen => match finish(app, &task).await {
            Ok(news) => {
                merged_tasks::show(app, task_id, None);
                crate::messages::record_all(app, vec![news]);
                return;
            }
            Err(why) => Some((MergedState::Held, why)),
        },
        Ok(held) => held,
        Err(e) => Some((MergedState::Held, e.to_string())),
    };
    let (now, why) = match held {
        Some((now, why)) => (now, Some(why)),
        None => (MergedState::Ready, None),
    };
    // One that merged before Layer watched is asked about in the lair, not
    // announced: a hundred of them would push everything else out of the log.
    let say = why.as_ref().filter(|w| known.open_seen && merged_tasks::is_news(&known, now, w));
    if let Some(why) = say {
        crate::messages::record_all(app, vec![kept(&task, now, why)]);
    }
    merged_tasks::remember(&state, task_id, |l| {
        l.waited |= now == MergedState::Busy;
        if let Some(why) = say.filter(|_| now == MergedState::Held) {
            l.said = Some(why.clone());
        }
    });
    let row = MergedTask { task_id: task_id.into(), state: now, why, backlog: !known.open_seen };
    merged_tasks::show(app, task_id, Some(row));
}

/// What stands in the way of finishing it, if anything.
async fn obstacle(
    app: &AppHandle,
    task_id: &str,
    rows: Vec<CheckoutPr>,
    waited: bool,
) -> Result<Option<(MergedState, String)>> {
    let panes = app.state::<AppState>().ptys.list(Some(task_id));
    // Before what is left in it: files an agent is still changing are its
    // work under way, and each count of them would read as a new reason.
    if let Some(why) = merged_tasks::at_work(&panes) {
        return Ok(Some((MergedState::Busy, why)));
    }
    let id = task_id.to_string();
    let left = super::blocking(app.clone(), move |state| Ok(merged_tasks::leftovers(state, &id, &rows))).await?;
    if !left.is_empty() {
        return Ok(Some((MergedState::Held, left.join(" "))));
    }
    let still = waited.then(|| merged_tasks::just_stopped(&panes, Timestamp::now())).flatten();
    Ok(still.map(|why| (MergedState::Busy, why)))
}

fn kept(task: &Task, now: MergedState, why: &str) -> New {
    let then = match now {
        MergedState::Busy => "Layer finishes it once that agent has been still for a while.",
        _ => "Layer finishes it once that is settled, or use Finish task.",
    };
    New {
        kind: Kind::Pr,
        level: Level::Info,
        title: format!("{} merged, not finished", task.name),
        body: format!("{why} {then}"),
        target: Some(crate::target::Target::task(&task.id).to_string()),
    }
}

/// Finish a merged task on the person's word (TASK-24). `Some` is why it was
/// not finished; everything is read again first, since what they saw may be
/// minutes old.
#[tauri::command]
pub async fn finish_merged_task(app: AppHandle, task_id: String) -> Result<Option<String>> {
    let Some(_claim) = claim(&task_id) else {
        return Ok(Some("Layer is already finishing it.".into()));
    };
    let state = app.state::<AppState>();
    let task = state.config.task(&task_id)?;
    let rows = super::github::task_prs(&state, &task_id).await?;
    match merged_tasks::read(&rows) {
        Read::Merged => {}
        Read::Unknown => return Ok(Some("A pull request could not be read. Try again.".into())),
        Read::Open | Read::Nothing => return Ok(Some("Not every pull request has merged.".into())),
    }
    if let Some((_, why)) = obstacle(&app, &task_id, rows, false).await? {
        return Ok(Some(why));
    }
    match finish(&app, &task).await {
        Ok(_) => {
            merged_tasks::show(&app, &task_id, None);
            Ok(None)
        }
        Err(why) => Ok(Some(why)),
    }
}

/// Finish it, and what to say about it; or why it could not be.
async fn finish(app: &AppHandle, task: &Task) -> std::result::Result<New, String> {
    let state = app.state::<AppState>();
    let landed = super::finish_tool::merged_heads(&state, &task.id).await.map_err(|e| e.to_string())?;
    // Where TASK-9 would pre-select, and nowhere when that is a guess.
    let ticket = match super::finish_tool::jira_key(&state, task) {
        Some(key) => {
            let closing = super::finish_tool::closing(&state, key, None).await.map_err(|e| e.to_string())?;
            Some((key.to_string(), closing))
        }
        None => None,
    };
    let transition = ticket.as_ref().and_then(|(_, c)| c.chosen.as_ref()).map(|t| t.id.clone());
    let done = super::tasks::finish_claimed(app.clone(), task.id.clone(), transition, landed, false)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(r) = done.repos.iter().find(|r| !r.ok) {
        return Err(format!("{}: {}.", r.repo, r.detail));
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
            (Some(status), ..) => format!("{key} is in {status}."),
            (_, Some(t), true, _) => format!("{key} → {}.", t.to_status),
            (.., Some(e)) => format!("{key} was not moved: {e}"),
            _ => format!("{key} was not moved: more than one done status, and none chosen for merged work."),
        };
        body = format!("{body} {said}");
    }
    Ok(New { kind: Kind::Pr, level: Level::Success, title: format!("Finished {}", task.name), body, target: None })
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "es"
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::integrations::github::PullRequest;

    pub(crate) fn row(state: &str, merged: bool) -> CheckoutPr {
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
            said: Default::default(),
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
    fn many_branches_read_as_a_plural() {
        assert_eq!(plural(1), "");
        assert_eq!(plural(2), "es");
    }
}
