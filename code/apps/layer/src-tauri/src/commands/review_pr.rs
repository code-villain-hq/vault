//! Layer's review in the pull request (REVW-15, REVW-16). The tab is where
//! the user acts on a review; this is where a reviewer on GitHub sees it:
//! a section of each open PR's description and a status on its head. Only
//! GitHub's: a Bitbucket repository keeps its review on the tab.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::error::Result;
use crate::git;
use crate::integrations::github::StatusState;

use super::github_sources::checkout_client;
use super::review::{self, short};
use super::review_record::{Check, ReviewFinding, ReviewRecord, Tier, Trigger};
use super::AppState;

/// After a review starts or finishes, or Open PRs opens or reuses a PR:
/// carry the review into the task's open pull requests, off to the side.
/// A failure is written to the log; the tab still has the review.
pub(crate) fn publish_later(app: &AppHandle, task_id: &str) {
    spawn_publish(app, task_id, false);
}

/// At start: the pull requests of each review the app quit in the middle of
/// get what the tab says again, not the step it stopped on (REVW-16). Off
/// the startup path, as it reads every task's folder.
pub fn after_restart(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let tasks = state.config.with(|c| c.tasks.clone());
        for task in tasks {
            if review::progress_of(&task.id).is_none() && review::take_interrupted(&review::reviews_dir(&state, &task))
            {
                spawn_publish(&app, &task.id, true);
            }
        }
    });
}

/// One update at a time, each reading the review when its turn comes. Two
/// at once could land out of order: a step's "Checking findings…" after the
/// finished review's status, left on the PR for good (REVW-16).
static PUBLISHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn spawn_publish(app: &AppHandle, task_id: &str, interrupted: bool) {
    let (app, id) = (app.clone(), task_id.to_string());
    tauri::async_runtime::spawn(async move {
        let _turn = PUBLISHING.lock().await;
        if let Err(e) = publish(&app, &id, interrupted).await {
            eprintln!("villain-layer: the review of {id} could not reach its pull requests: {e}");
        }
    });
}

/// After a push Layer made (Push, Open PRs): review again by itself when
/// Settings allows it, the pushed work is not what was reviewed and a pull
/// request of the task is open (REVW-12); otherwise carry the review there
/// as it is, for the new head's status.
pub(crate) fn after_push_later(app: &AppHandle, task_id: &str) {
    let (app, id) = (app.clone(), task_id.to_string());
    tauri::async_runtime::spawn(async move {
        match review_again(&app, &id).await {
            Ok(true) => {}
            Ok(false) => publish_later(&app, &id),
            Err(e) => eprintln!("villain-layer: the review of {id} could not start after a push: {e}"),
        }
    });
}

/// A review ended: carry it into the pull requests, and when a push came
/// while it ran (`pushed`), review that push's head too (REVW-12).
pub(crate) fn after_review(app: &AppHandle, task_id: &str, pushed: bool) {
    publish_later(app, task_id);
    if pushed {
        after_push_later(app, task_id);
    }
}

/// Whether a review started (and so publishes by itself).
async fn review_again(app: &AppHandle, task_id: &str) -> Result<bool> {
    let state = app.state::<AppState>();
    if !state.config.with(|c| c.ui.review_after_push) {
        return Ok(false);
    }
    let task = state.config.task(task_id)?;
    let (behind, paths) = {
        let task = task.clone();
        super::blocking(app.clone(), move |state| {
            let r = review::state_of(state, &task);
            let behind = r.record.is_none() || !r.stale.is_empty() || !r.unreviewed.is_empty();
            // Its PR may be on a branch of another name (PR-14).
            let paths: Vec<(String, Vec<String>)> = state
                .config
                .checkouts_of(&task.id)
                .into_iter()
                .map(|c| {
                    let branches = super::pr_branches::branches_of(&c, &task.branch);
                    (c.path, branches)
                })
                .collect();
            Ok((behind, paths))
        })
        .await?
    };
    if !behind {
        return Ok(false);
    }
    let mut open = false;
    for (path, branches) in paths {
        let Ok((origin, client)) = checkout_client(&state, &path).await else { continue };
        let (owner, name) = origin.slug();
        if super::pr_branches::open_pull(&client, owner, name, &branches).await?.is_some() {
            open = true;
            break;
        }
    }
    if !open {
        return Ok(false);
    }
    let (app, id) = (app.clone(), task_id.to_string());
    let started = super::off_runtime(move || super::review_run::start(&app, &id, Trigger::Push)).await??;
    // Running: the push is kept, and that review's end looks again.
    Ok(matches!(started, super::Start::Started | super::Start::Running))
}

/// One repository of the task, as the review knows it.
struct Part {
    path: PathBuf,
    repo: String,
    /// The commit its review covered, if the last review covered it.
    reviewed: Option<String>,
    /// Where its pull request may be (PR-14).
    branches: Vec<String>,
}

/// `interrupted`: a review stopped with the app, so even a repository it
/// never covered gets its status put right.
async fn publish(app: &AppHandle, task_id: &str, interrupted: bool) -> Result<()> {
    let state = app.state::<AppState>();
    let task = state.config.task(task_id)?;
    let (record, running, parts) = {
        let task = task.clone();
        super::blocking(app.clone(), move |state| {
            let record = review::load(&review::reviews_dir(state, &task));
            let parts = state
                .config
                .checkouts_of(&task.id)
                .into_iter()
                .map(|c| Part {
                    path: PathBuf::from(&c.path),
                    repo: state.config.project(&c.project_id).map(|p| p.name).unwrap_or_default(),
                    reviewed: record
                        .as_ref()
                        .and_then(|r| r.repos.iter().find(|x| x.checkout_id == c.id))
                        .map(|x| x.to.clone()),
                    branches: super::pr_branches::branches_of(&c, &task.branch),
                })
                .collect::<Vec<_>>();
            Ok((record, review::progress_of(&task.id).map(|p| p.stage), parts))
        })
        .await?
    };
    for part in parts {
        // A repository the review never covered gets nothing; neither does
        // one whose origin is not on GitHub.
        let Some(reviewed) = part.reviewed.clone().or_else(|| (running.is_some() || interrupted).then(String::new))
        else {
            continue;
        };
        let Ok((origin, client)) = checkout_client(&state, &part.path.to_string_lossy()).await else { continue };
        let (owner, name) = origin.slug();
        let Some(pr) = super::pr_branches::open_pull(&client, owner, name, &part.branches).await? else { continue };
        // Uncommitted work that was reviewed, then committed and pushed as it
        // was, is the pushed commit's review (REVW-2).
        let reviewed = if reviewed.is_empty() || pr.head_sha == reviewed {
            reviewed
        } else {
            let (dir, at, head) = (part.path.clone(), reviewed.clone(), pr.head_sha.clone());
            let same = super::off_runtime(move || {
                let dir = Path::new(&dir);
                git::tree_of(dir, &at).is_some() && git::tree_of(dir, &at) == git::tree_of(dir, &head)
            })
            .await?;
            if same {
                pr.head_sha.clone()
            } else {
                reviewed
            }
        };
        let since = if reviewed.is_empty() || pr.head_sha == reviewed {
            0
        } else {
            let (dir, from, to) = (part.path.clone(), reviewed.clone(), pr.head_sha.clone());
            super::off_runtime(move || git::commits_between(Path::new(&dir), &from, &to)).await?
        };
        if let Some(record) = record.as_ref().filter(|_| !reviewed.is_empty()) {
            client.put_review_section(owner, name, pr.number, &section(record, &part.repo, &reviewed)).await?;
        }
        let (status, words) = status(record.as_ref(), &part.repo, &reviewed, &pr.head_sha, since, running.as_deref());
        client.set_review_status(owner, name, &pr.head_sha, status, &words).await?;
    }
    Ok(())
}

/// Whether a finding belongs on `repo`'s pull request: one in it, or one
/// across the task's repositories.
fn on(f: &ReviewFinding, repo: &str) -> bool {
    f.repo.as_deref().is_none_or(|r| r == repo)
}

/// What the description says (REVW-15): the verdict at the reviewed commit,
/// then each open must-fix and should-fix with its place.
fn section(record: &ReviewRecord, repo: &str, reviewed: &str) -> String {
    let shown: Vec<&ReviewFinding> = record
        .findings
        .iter()
        .filter(|f| on(f, repo) && f.open() && f.tier != Tier::CouldFix && f.check != Check::Rejected)
        .collect();
    let must = shown.iter().filter(|f| f.blocks()).count();
    let look = shown.len() - must;
    let verdict = match (must, look) {
        (0, 0) => "clean".to_string(),
        (0, n) => format!("nothing must be fixed, {n} worth a look"),
        (m, 0) => format!("{m} must fix"),
        (m, n) => format!("{m} must fix, {n} worth a look"),
    };
    let mut out = format!("**Layer's review** at `{}`: {verdict}.", short(reviewed));
    if record.error.is_some() {
        out.push_str(" Part of it failed; the review in Layer says which.");
    }
    for f in shown {
        let tier = if f.blocks() {
            "Must fix"
        } else if f.tier == Tier::MustFix {
            "Must fix, disputed"
        } else {
            "Worth a look"
        };
        let place = f.place();
        let at = if place.is_empty() { String::new() } else { format!(" (`{place}`)") };
        out.push_str(&format!("\n- {tier}: {}{at}", f.title.replace('\n', " ")));
    }
    if let Some(d) = review::diagram_of(&record.parts, repo) {
        out.push_str(&format!("\n\n{}", review::diagram_md(d)));
    }
    out
}

/// The head commit's status (REVW-16).
fn status(
    record: Option<&ReviewRecord>,
    repo: &str,
    reviewed: &str,
    head: &str,
    since: u32,
    // The step a running review is on, and never what it reads (REVW-20).
    running: Option<&str>,
) -> (StatusState, String) {
    if let Some(step) = running {
        return (StatusState::Pending, format!("{step}…"));
    }
    // No commit reviewed: a review that stopped before it covered this one.
    let Some(record) = record.filter(|_| !reviewed.is_empty()) else {
        return (StatusState::Pending, "Not reviewed yet".into());
    };
    if head != reviewed {
        let commits = match since {
            0 => String::new(),
            1 => "1 commit ".into(),
            n => format!("{n} commits "),
        };
        return (StatusState::Pending, format!("Out of date: {commits}since {}", short(reviewed)));
    }
    match record.findings.iter().filter(|f| on(f, repo) && f.blocks()).count() {
        0 => (StatusState::Success, format!("Clean at {}", short(reviewed))),
        n => (StatusState::Failure, format!("{n} must fix at {}", short(reviewed))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "4a1c9e0b7d2f";

    fn finding(id: &str, repo: Option<&str>, tier: Tier, check: Check) -> ReviewFinding {
        ReviewFinding {
            id: id.into(),
            repo: repo.map(Into::into),
            tier,
            check,
            title: format!("Finding {id}"),
            file: "src/auth/session.ts".into(),
            line: Some(88),
            ..Default::default()
        }
    }

    fn record(findings: Vec<ReviewFinding>) -> ReviewRecord {
        ReviewRecord { findings, ..Default::default() }
    }

    #[test]
    fn the_description_lists_what_must_be_fixed_in_this_repository_and_across_them() {
        let r = record(vec![
            finding("R1", Some("api"), Tier::MustFix, Check::Confirmed),
            finding("R2", Some("web"), Tier::MustFix, Check::Confirmed),
            finding("R3", None, Tier::ShouldFix, Check::Confirmed),
            finding("R4", Some("api"), Tier::CouldFix, Check::Confirmed),
        ]);

        let text = section(&r, "api", AT);

        assert_eq!(
            text,
            "**Layer's review** at `4a1c9e0`: 1 must fix, 1 worth a look.\n\
             - Must fix: Finding R1 (`src/auth/session.ts:88`)\n\
             - Worth a look: Finding R3 (`src/auth/session.ts:88`)"
        );
    }

    #[test]
    fn this_repositorys_diagram_is_folded_under_the_findings() {
        let part = |repo: &str, d: &str| review::SummaryPart {
            repo: Some(repo.into()),
            did: "Adds refunds.".into(),
            diagram: Some(d.into()),
            ..Default::default()
        };
        let r = ReviewRecord {
            parts: vec![
                part("web", "sequenceDiagram\n  Web->>Api: refund"),
                part("api", "sequenceDiagram\n  Api->>Db: insert"),
            ],
            ..Default::default()
        };

        let text = section(&r, "api", AT);

        assert!(text.ends_with(
            "clean.\n\n<details><summary>How it flows</summary>\n\n```mermaid\nsequenceDiagram\n  Api->>Db: insert\n```\n\n</details>"
        ));
        assert!(!text.contains("Web->>Api"), "only this repository's");
    }

    #[test]
    fn dismissed_and_earlier_findings_stay_out_of_the_description() {
        let mut gone = finding("R1", Some("api"), Tier::MustFix, Check::Confirmed);
        gone.dismissed = true;
        let mut before = finding("R2", Some("api"), Tier::ShouldFix, Check::Confirmed);
        before.pre_existing = true;

        assert_eq!(section(&record(vec![gone, before]), "api", AT), "**Layer's review** at `4a1c9e0`: clean.");
    }

    #[test]
    fn dismissing_the_last_must_fix_turns_the_status_clean() {
        let mut r = record(vec![finding("R1", Some("api"), Tier::MustFix, Check::Confirmed)]);
        assert_eq!(status(Some(&r), "api", AT, AT, 0, None).0, StatusState::Failure);

        r.findings[0].dismissed = true;

        assert_eq!(status(Some(&r), "api", AT, AT, 0, None), (StatusState::Success, "Clean at 4a1c9e0".into()));
    }

    #[test]
    fn a_disputed_must_fix_is_shown_but_does_not_fail_the_status() {
        let r = record(vec![finding("R1", Some("api"), Tier::MustFix, Check::Disputed)]);

        assert!(section(&r, "api", AT).contains("- Must fix, disputed: Finding R1"));
        assert_eq!(status(Some(&r), "api", AT, AT, 0, None), (StatusState::Success, "Clean at 4a1c9e0".into()));
    }

    #[test]
    fn the_status_fails_on_a_confirmed_must_fix_at_the_reviewed_commit() {
        let r = record(vec![
            finding("R1", Some("api"), Tier::MustFix, Check::Confirmed),
            finding("R2", None, Tier::MustFix, Check::Confirmed),
            finding("R3", Some("web"), Tier::MustFix, Check::Confirmed),
        ]);

        assert_eq!(status(Some(&r), "api", AT, AT, 0, None), (StatusState::Failure, "2 must fix at 4a1c9e0".into()));
    }

    #[test]
    fn a_head_past_the_reviewed_commit_is_out_of_date_not_clean() {
        let r = record(vec![]);

        assert_eq!(
            status(Some(&r), "api", AT, "b7d22f81aa", 3, None),
            (StatusState::Pending, "Out of date: 3 commits since 4a1c9e0".into())
        );
        assert_eq!(
            status(Some(&r), "api", AT, "b7d22f81aa", 0, None),
            (StatusState::Pending, "Out of date: since 4a1c9e0".into())
        );
    }

    #[test]
    fn a_repository_the_stopped_review_never_covered_is_not_reviewed_yet() {
        let r = record(vec![]);

        assert_eq!(
            status(Some(&r), "api", "", "b7d22f81aa", 0, None),
            (StatusState::Pending, "Not reviewed yet".into())
        );
        assert_eq!(status(None, "api", "", "b7d22f81aa", 0, None), (StatusState::Pending, "Not reviewed yet".into()));
    }

    #[test]
    fn a_running_review_is_pending_whatever_the_last_one_said() {
        let r = record(vec![finding("R1", Some("api"), Tier::MustFix, Check::Confirmed)]);

        assert_eq!(
            status(Some(&r), "api", AT, AT, 0, Some("Reviewing api")),
            (StatusState::Pending, "Reviewing api…".into())
        );
    }
}
