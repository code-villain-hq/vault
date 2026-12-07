//! Filing an epic's sub-tasks (EPIC-7): a ticket under the epic, a task, and
//! its share of the spec; from the epic's File, or from its chat, which may
//! name the ones it wants (EPIC-12).

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::config::{SubTaskOf, Task};
use crate::error::{Error, Result};
use crate::spec::SubTask;
use crate::tickets::{NewTicket, Ticket, Tracker};

use super::epics::{
    an_epic, filed_of, folder, is, plan, remember, remembered, requirements_of, seed_sub_task, view, EpicView,
};
use super::task_context::{keep_ticket, write_task_context};
use super::tasks::{new_task, NewTask};
use super::tickets::{default_ticket_type, tracker};
use super::AppState;

/// What filing did: the tab as it is now, and each sub-task that could not
/// be filed, with why.
#[derive(Debug, Serialize)]
pub struct Filed {
    pub epic: EpicView,
    pub failed: Vec<SubTaskFailure>,
    /// Sub-tasks whose ticket is already done: filing leaves them out.
    pub done: Vec<SubTaskDone>,
}

#[derive(Debug, Serialize)]
pub struct SubTaskDone {
    pub title: String,
    pub key: String,
    /// The ticket's status, as the tracker names it.
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct SubTaskFailure {
    pub title: String,
    pub error: String,
}

/// One sub-task to file, with what filing needs from the epic.
struct ToFile {
    sub: SubTask,
    description: String,
    project_ids: Vec<String>,
    remembered: Option<String>,
}

/// File the sub-tasks not filed yet (EPIC-7): a ticket under the epic, a
/// task, and its share of the spec. No agent starts and no ticket
/// moves.
#[tauri::command]
pub async fn file_sub_tasks(
    app: AppHandle,
    epic_id: String,
    issue_type: Option<String>,
    fields: Option<Value>,
) -> Result<Filed> {
    file_some(app, epic_id, issue_type, fields, &[]).await
}

/// As File, but only the sub-tasks `only` names, when it names any (EPIC-12).
pub(crate) async fn file_some(
    app: AppHandle,
    epic_id: String,
    issue_type: Option<String>,
    fields: Option<Value>,
    only: &[String],
) -> Result<Filed> {
    let state = app.state::<AppState>();
    let epic = an_epic(&state, &epic_id)?;
    let e = epic.clone();
    let (planned, todo) = super::blocking(app.clone(), move |state| Ok(to_file(state, &e))).await?;
    if !planned {
        return Err(Error::Other("write the epic's tasks first: they say what its sub-tasks are".into()));
    }
    let todo =
        chosen(todo, only, |one| [Some(one.sub.title.as_str()), one.sub.key.as_deref(), one.remembered.as_deref()])?;
    let tracker = if epic.issue_key.is_some() {
        Some(super::tickets::linked_tracker(&state, &epic)?)
    } else {
        tracker(&state).ok()
    };
    let issue_type = match (&tracker, epic.issue_key.is_some(), issue_type.filter(|t| !t.trim().is_empty())) {
        (Some(_), true, Some(t)) => t,
        (Some(_), true, None) => default_ticket_type(&state).await?,
        _ => String::new(),
    };
    let fields = fields.unwrap_or(Value::Null);
    let (mut failed, mut done) = (Vec::new(), Vec::new());
    for one in todo {
        let title = one.sub.title.clone();
        match file_one(&app, &epic, one, tracker.as_ref(), &issue_type, &fields).await {
            Ok(Some((key, status))) => done.push(SubTaskDone { title, key, status }),
            Ok(None) => {}
            Err(e) => failed.push(SubTaskFailure { title, error: e.to_string() }),
        }
    }
    let epic = super::blocking(app, move |state| Ok(view(state, &an_epic(state, &epic_id)?))).await?;
    Ok(Filed { epic, failed, done })
}

fn to_file(state: &AppState, epic: &Task) -> (bool, Vec<ToFile>) {
    let (planned, subs) = plan(state, epic);
    let filed = filed_of(state, &epic.id);
    let requirements = requirements_of(state, epic);
    let checkouts = state.config.checkouts_of(&epic.id);
    let remembered = remembered(state, epic);
    let todo = subs
        .into_iter()
        .filter(|sub| !filed.iter().any(|t| is(t, &sub.title)))
        .map(|sub| {
            let mut d = format!("Part of {}.\n", epic.name);
            let serves = sub.serves();
            if !serves.is_empty() {
                d.push_str("\nRequirements:\n");
                for r in requirements.iter().filter(|r| serves.contains(&r.id)) {
                    d.push_str(&format!("- {}: {}\n", r.id, r.text));
                }
            }
            for repo in &sub.repos {
                d.push_str(&format!("\nSteps in {}:\n", repo.folder));
                for s in &repo.steps {
                    d.push_str(&format!("- {}. {}\n", s.number, s.text));
                }
            }
            let project_ids = sub
                .repos
                .iter()
                .filter_map(|r| {
                    checkouts
                        .iter()
                        .find(|c| folder(&c.path).as_deref() == Some(r.folder.as_str()))
                        .map(|c| c.project_id.clone())
                })
                .collect();
            let remembered = remembered.get(&sub.title.to_lowercase()).cloned();
            ToFile { sub, description: d, project_ids, remembered }
        })
        .collect();
    (planned, todo)
}

/// File one sub-task. Its ticket and status when the ticket was already done,
/// and so left out.
async fn file_one(
    app: &AppHandle,
    epic: &Task,
    one: ToFile,
    tracker: Option<&Tracker>,
    issue_type: &str,
    fields: &Value,
) -> Result<Option<(String, String)>> {
    let state = app.state::<AppState>();
    let ToFile { sub, description, project_ids, remembered } = one;
    if project_ids.is_empty() {
        return Err(Error::Other("none of its repositories is in the epic".into()));
    }
    let issue: Option<Ticket> = match (tracker, sub.key.clone().or(remembered), epic.issue_key.as_deref()) {
        (Some(client), Some(key), parent) => {
            let ticket = client.ticket(&key).await?;
            // Work already done needs no task, and moving it under the epic
            // would rewrite a closed ticket's parent.
            if ticket.status_category == "done" {
                return Ok(Some((ticket.key, ticket.status)));
            }
            if let (Some(parent), Some(_)) = (parent, &sub.key) {
                client
                    .put_under(&key, parent)
                    .await
                    .map_err(|e| Error::Other(format!("{key} could not be moved under the epic: {e}")))?;
            }
            Some(ticket)
        }
        (Some(client), None, Some(parent)) => {
            let new = NewTicket {
                summary: sub.title.clone(),
                description: description.clone(),
                issue_type: issue_type.to_string(),
                project_key: None,
                parent_key: Some(parent.to_string()),
                fields: Some(fields.clone()),
            };
            let key = client.file(&new).await?;
            let (e, t, k) = (epic.clone(), sub.title.clone(), key.clone());
            super::blocking(app.clone(), move |state| remember(state, &e, &t, &k)).await?;
            Some(client.ticket(&key).await?)
        }
        _ => None,
    };

    let (key, url) = (issue.as_ref().map(|i| i.key.clone()), issue.as_ref().map(|i| i.url.clone()));
    // A ticket that already has a task is that task: a second would check
    // the same branch out twice.
    let had = key
        .as_deref()
        .and_then(|k| state.config.with(|c| c.tasks.iter().find(|t| t.issue_key.as_deref() == Some(k)).cloned()));
    let of = SubTaskOf { epic: epic.id.clone(), title: sub.title.clone() };
    if let Some(task) = had {
        let id = task.id.clone();
        state.config.update(move |c| {
            if let Some(t) = c.tasks.iter_mut().find(|t| t.id == id) {
                t.sub_task = Some(of);
            }
        })?;
        return Ok(None);
    }

    let new = NewTask {
        name: match &key {
            Some(k) => format!("{k} {}", sub.title),
            None => sub.title.clone(),
        },
        project_ids,
        branch: None,
        branch_suffix: None,
        base: None,
        issue_key: key,
        issue_url: url,
        epic_key: epic.issue_key.clone(),
        epic: false,
        sub_task: Some(of),
        toolset: None,
    };
    let epic = epic.clone();
    let task = super::blocking(app.clone(), move |state| {
        let task = new_task(state, new)?;
        seed_sub_task(state, &epic, &task, &sub)?;
        write_task_context(state, &task)?;
        Ok(task)
    })
    .await?;
    if let Some(issue) = issue {
        keep_ticket(app.clone(), task, issue).await;
    }
    Ok(None)
}

/// The sub-tasks to file: those `only` names, by any of the names `names`
/// gives each (its title, its ticket key), or all when `only` names none.
/// The epic's chat could once file only the whole plan: asked to start two
/// sub-tasks, it had to file eight, Done tickets among them, or none.
///
/// A name that is no sub-task still to file is refused, so a typo files
/// nothing rather than something else.
fn chosen<'a, T: 'a>(todo: Vec<T>, only: &[String], names: impl Fn(&T) -> [Option<&str>; 3]) -> Result<Vec<T>> {
    let only: Vec<&str> = only.iter().map(|n| n.trim()).filter(|n| !n.is_empty()).collect();
    if only.is_empty() {
        return Ok(todo);
    }
    let named = |one: &T, name: &str| names(one).iter().flatten().any(|n| n.eq_ignore_ascii_case(name));
    let unknown: Vec<&str> = only.iter().copied().filter(|n| !todo.iter().any(|one| named(one, n))).collect();
    if !unknown.is_empty() {
        return Err(Error::Other(format!(
            "no sub-task still to file is named {}; epic_subtasks lists them",
            unknown.join(", ")
        )));
    }
    Ok(todo.into_iter().filter(|one| only.iter().any(|n| named(one, n))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Sub = (&'static str, Option<&'static str>);

    fn pick(todo: Vec<Sub>, only: &[&str]) -> Result<Vec<&'static str>> {
        let only: Vec<String> = only.iter().map(|n| n.to_string()).collect();
        let picked = chosen(todo, &only, |(title, key)| [Some(*title), *key, None])?;
        Ok(picked.into_iter().map(|(title, _)| title).collect())
    }

    fn plan() -> Vec<Sub> {
        vec![("Audit", Some("DT-22111")), ("Refresh", Some("DT-22125")), ("Login", None)]
    }

    #[test]
    fn filing_takes_only_the_sub_tasks_asked_for_by_title_or_ticket() {
        assert_eq!(pick(plan(), &["dt-22125", "login"]).unwrap(), ["Refresh", "Login"]);
    }

    #[test]
    fn filing_with_none_named_takes_them_all() {
        assert_eq!(pick(plan(), &[]).unwrap(), ["Audit", "Refresh", "Login"]);
        assert_eq!(pick(plan(), &[" "]).unwrap(), ["Audit", "Refresh", "Login"]);
    }

    #[test]
    fn filing_a_sub_task_that_is_not_there_files_nothing() {
        let refused = pick(plan(), &["DT-22125", "DT-99"]);
        assert!(refused.is_err_and(|e| e.to_string().contains("DT-99")));
    }
}
