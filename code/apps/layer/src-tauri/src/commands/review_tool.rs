//! The review's tools for agents. `request_review` (REVW-13): the builder
//! asks for Layer's review when it thinks the work is done. It returns at
//! once; the result is the user's, on the task's Review tab, and an agent
//! hears of it only when the user sends it the fixes. `answer_review`
//! (REVW-23): the agent answers each finding it was sent, on that tab.

use std::path::Path;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::git;
use crate::mcp::{required, str_prop, tool};

use super::review::{self, AgentAnswer, Answer, ReviewRecord, ReviewedRepo, Trigger};
use super::review_run::Start;
use super::AppState;

pub fn review_tools() -> Vec<Value> {
    vec![request_tool(), answer_tool()]
}

fn answer_tool() -> Value {
    tool(
        "answer_review",
        "Answer a finding of Layer's review that you were sent to fix; the answer shows on the \
         finding, on the task's Review tab. fixed: you committed the fix (Layer refuses it until \
         the finding's repository has a commit since the review, and names that commit). \
         disputes: you think the finding is wrong; say why, with the file and line that show it. \
         A dispute does not clear the finding: the next review's verifier weighs it, or the user \
         agrees.",
        json!({
            "task_id": str_prop("Task id, as in the fixes you were sent"),
            "finding_id": str_prop("The finding's id, as in the fixes you were sent: R1, R2, …"),
            "answer": { "type": "string", "enum": ["fixed", "disputes"] },
            "why": str_prop("For disputes, why the finding is wrong; for fixed, what you changed, in a sentence"),
        }),
        vec!["task_id", "finding_id", "answer", "why"],
    )
}

fn request_tool() -> Value {
    tool(
        "request_review",
        "Ask Layer to review a task's work before it is pushed: a reviewer reads each \
         repository's changes since its branch point, committed or not, against the ticket, and \
         a verifier checks each finding. It returns at once; the findings go to the \
         user on the task's Review tab, who sends you the ones to fix. After five reviews in a \
         row that nobody asked for, the next waits for the user.",
        json!({ "task_id": str_prop("Task id from list_tasks") }),
        vec!["task_id"],
    )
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
            "Nothing to review: no repository of this task has changed since its branch point, committed or not."
        }
        Start::Held => {
            "Not started: five reviews in a row ran without the user asking. The next waits for them to press Review."
        }
    };
    Ok(json!({ "status": started, "message": said }))
}

/// Put an agent's answer on a finding of `record` (REVW-23). `moved` gives
/// the commit a repository (None: any of them) has made since the review,
/// if it has.
pub(crate) fn put_answer(
    record: &mut ReviewRecord,
    finding_id: &str,
    answer: Answer,
    why: &str,
    moved: impl Fn(Option<&str>) -> Option<String>,
    said_by: (Option<String>, String),
) -> Result<()> {
    let f = record.findings.iter_mut().find(|f| f.id == finding_id).ok_or_else(|| {
        Error::Other(format!(
            "The latest review has no finding {finding_id}. A newer review may have replaced the one whose \
             fixes you were sent: answer only the ids in the fixes."
        ))
    })?;
    let why = why.trim();
    let commit = match answer {
        Answer::Fixed => Some(moved(f.repo.as_deref()).ok_or_else(|| {
            Error::Other(format!(
                "Not answered: {} has no commit since the review. Commit the fix, then answer fixed.",
                f.repo.as_deref().unwrap_or("no repository of this task")
            ))
        })?),
        Answer::Disputes if why.is_empty() => {
            return Err(Error::Other("Say why the finding is wrong: a dispute needs a reason.".into()));
        }
        Answer::Disputes => None,
    };
    let (pane_id, agent) = said_by;
    f.answer = Some(AgentAnswer { answer, why: why.to_string(), commit, pane_id, agent, at_ms: review::now_ms() });
    Ok(())
}

/// The short HEAD of the task's repository `repo` (None: the first of them)
/// where something was committed since the review.
fn moved_since(state: &AppState, task_id: &str, reviewed: &[ReviewedRepo], repo: Option<&str>) -> Option<String> {
    let checkouts = state.config.checkouts_of(task_id);
    reviewed.iter().filter(|r| repo.is_none_or(|name| r.repo == name)).find_map(|r| {
        let checkout = checkouts.iter().find(|c| c.id == r.checkout_id)?;
        let dir = Path::new(&checkout.path);
        let head = git::head_commit(dir).ok()?;
        // A commit, not an edit: what HEAD holds now is not what was read.
        // A review of uncommitted work read a commit on no branch, so HEAD
        // must also have moved off the one that work sat on.
        let committed = git::tree_of(dir, &head) != git::tree_of(dir, &r.to) && !(r.uncommitted && head == r.head);
        committed.then(|| review::short(&head))
    })
}

pub async fn answer_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let task_id = required(&args, "task_id")?.to_string();
    let finding_id = required(&args, "finding_id")?.trim().to_string();
    let answer = match required(&args, "answer")? {
        "fixed" => Answer::Fixed,
        "disputes" => Answer::Disputes,
        other => return Err(Error::Other(format!("answer is fixed or disputes, not {other}"))),
    };
    let why = args.get("why").and_then(Value::as_str).unwrap_or_default().to_string();
    let said_by = {
        let state = app.state::<AppState>();
        match caller.and_then(|p| state.ptys.info(p).ok()) {
            Some(pane) => (Some(pane.id), pane.topic.unwrap_or(pane.title)),
            None => (None, "An agent".to_string()),
        }
    };
    let id = task_id.clone();
    let said = super::blocking(app.clone(), move |state| {
        let task = state.config.task(&id)?;
        if review::progress_of(&task.id).is_some() {
            return Err(Error::Other(
                "A new review of this task is running; its findings replace the ones you were sent. \
                 Wait for the user to send you its fixes."
                    .into(),
            ));
        }
        let dir = review::reviews_dir(state, &task);
        let mut record = review::load(&dir).ok_or_else(|| Error::NotFound("this task has no review".into()))?;
        let reviewed = record.repos.clone();
        let moved = |repo: Option<&str>| moved_since(state, &task.id, &reviewed, repo);
        put_answer(&mut record, &finding_id, answer, &why, moved, said_by)?;
        review::keep(state, &dir, &task, &record)?;
        let f = record.findings.iter().find(|f| f.id == finding_id);
        Ok(match f.and_then(|f| f.answer.as_ref()) {
            Some(AgentAnswer { commit: Some(c), .. }) => format!("Answered: {finding_id} fixed in {c}."),
            _ => format!("Answered: {finding_id} disputed. The next review's verifier weighs your reason."),
        })
    })
    .await?;
    review::changed(app, &task_id);
    Ok(json!({ "message": said }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::review::{ReviewFinding, Tier};

    fn record() -> ReviewRecord {
        ReviewRecord {
            findings: vec![ReviewFinding {
                id: "R1".into(),
                repo: Some("api".into()),
                tier: Tier::MustFix,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn by() -> (Option<String>, String) {
        (Some("p1".into()), "Fix login race".into())
    }

    #[test]
    fn fixed_needs_a_commit_and_names_it() {
        let mut r = record();
        let err = put_answer(&mut r, "R1", Answer::Fixed, "took the lock", |_| None, by()).unwrap_err();
        assert!(err.to_string().contains("api has no commit since the review"));
        assert!(r.findings[0].answer.is_none());

        put_answer(
            &mut r,
            "R1",
            Answer::Fixed,
            "took the lock",
            |repo| (repo == Some("api")).then(|| "c91e4f2".into()),
            by(),
        )
        .unwrap();
        let a = r.findings[0].answer.as_ref().unwrap();
        assert_eq!(
            (a.answer, a.commit.as_deref(), a.agent.as_str()),
            (Answer::Fixed, Some("c91e4f2"), "Fix login race")
        );
    }

    #[test]
    fn a_dispute_needs_a_reason_and_never_clears_the_finding() {
        let mut r = record();
        assert!(put_answer(&mut r, "R1", Answer::Disputes, "  ", |_| None, by()).is_err());
        put_answer(&mut r, "R1", Answer::Disputes, "The lock is taken in withSession().", |_| None, by()).unwrap();
        let f = &r.findings[0];
        assert_eq!(f.answer.as_ref().map(|a| a.answer), Some(Answer::Disputes));
        assert!(!f.dismissed && f.check == review::Check::Unverified, "only the user or a verifier settles it");
    }

    #[test]
    fn an_unknown_finding_is_refused() {
        let mut r = record();
        let err = put_answer(&mut r, "R9", Answer::Disputes, "no", |_| None, by()).unwrap_err();
        assert!(err.to_string().contains("no finding R9"));
    }
}
