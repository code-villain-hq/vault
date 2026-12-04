//! Which branches a checkout's pull requests come from (PR-14): the task's
//! own, the one its folder is on when an agent moved it to another, and the
//! one on origin that branch pushes to when it was pushed under another name.
//! Asked for the task's branch alone, a PR an agent opened from a branch of
//! its own was on GitHub while the task said "no PR".

use std::collections::HashMap;
use std::path::PathBuf;

use crate::config::Checkout;
use crate::error::Result;
use crate::git;
use crate::integrations::github::{GitHub, PullRequest};

use super::{off_runtime, AppState};

/// The branches to ask GitHub about for `checkout`, the task's first.
/// Runs git, so not on the async workers.
pub(crate) fn branches_of(checkout: &Checkout, task_branch: &str) -> Vec<String> {
    let mut out = vec![task_branch.to_string()];
    out.extend(git::other_branches(&PathBuf::from(&checkout.path), task_branch, &checkout.base));
    out
}

/// [`branches_of`], off the async runtime.
pub(crate) async fn branches(checkout: &Checkout, task_branch: &str) -> Result<Vec<String>> {
    let (checkout, task_branch) = (checkout.clone(), task_branch.to_string());
    off_runtime(move || branches_of(&checkout, &task_branch)).await
}

/// The branch on origin a push of the task's branch goes to (PR-3): the one
/// it already pushes to under another name, when that branch has the
/// repository's open pull request into the folder's base; else its own name.
/// Pushed under its own name, the branch of `git push -u origin
/// DT-1:fix-memory` started a second branch beside its pull request, and
/// `-u` then pointed it there, so the PR was lost to the task again.
///
/// GitHub decides rather than the branch's settings alone: a branch cut from
/// a base it was later moved off still tracks that old base.
pub(crate) async fn push_target(state: &AppState, checkout: &Checkout, task_branch: &str) -> Result<String> {
    let renamed = {
        let (dir, branch, base) = (PathBuf::from(&checkout.path), task_branch.to_string(), checkout.base.clone());
        off_runtime(move || git::pushes_to(&dir, &branch, &base)).await?
    };
    let Some(up) = renamed else {
        return Ok(task_branch.to_string());
    };
    let (origin, client) = super::github_sources::checkout_client(state, &checkout.path).await?;
    let (owner, name) = origin.slug();
    let open = client.pull_for_branch(owner, name, &up).await?;
    Ok(if open.is_some_and(|pr| pr.base == checkout.base) { up } else { task_branch.to_string() })
}

/// [`push_target`] for every checkout of a task, by checkout id. A
/// repository GitHub could not be asked about has the reason instead, and is
/// not pushed: under its own name it might start a second branch.
pub(crate) async fn push_targets(
    state: &AppState,
    checkouts: &[Checkout],
    task_branch: &str,
) -> HashMap<String, std::result::Result<String, String>> {
    let found = futures_util::future::join_all(checkouts.iter().map(|c| push_target(state, c, task_branch))).await;
    checkouts
        .iter()
        .zip(found)
        .map(|(c, to)| {
            let to = to.map_err(|e| format!("could not ask GitHub which branch has its pull request: {e}"));
            (c.id.clone(), to)
        })
        .collect()
}

/// Every pull request from `branches`, newest first.
pub(crate) async fn pulls(client: &GitHub, owner: &str, name: &str, branches: &[String]) -> Result<Vec<PullRequest>> {
    let found =
        futures_util::future::try_join_all(branches.iter().map(|b| client.pulls_for_branch(owner, name, b))).await?;
    Ok(newest_first(found.into_iter().flatten().collect()))
}

/// The newest open pull request from `branches`.
pub(crate) async fn open_pull(
    client: &GitHub,
    owner: &str,
    name: &str,
    branches: &[String],
) -> Result<Option<PullRequest>> {
    let found =
        futures_util::future::try_join_all(branches.iter().map(|b| client.pull_for_branch(owner, name, b))).await?;
    Ok(newest_first(found.into_iter().flatten().collect()).into_iter().next())
}

/// GitHub numbers a repository's pull requests in the order they were
/// opened, so the highest is the newest. One PR is listed once.
fn newest_first(mut prs: Vec<PullRequest>) -> Vec<PullRequest> {
    prs.sort_by_key(|p| std::cmp::Reverse(p.number));
    prs.dedup_by_key(|p| p.number);
    prs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn pr(number: u64, head: &str) -> PullRequest {
        PullRequest {
            number,
            title: String::new(),
            state: "open".into(),
            draft: false,
            author: String::new(),
            head: head.into(),
            head_sha: String::new(),
            base: "main".into(),
            url: String::new(),
            mergeable_state: None,
            merged: false,
            comments: 0,
            review_comments: 0,
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        git::run_for_tests(dir, args).map(|_| ()).unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    }

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vl-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("mkdir: {e}"));
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "one"]);
        dir
    }

    fn checkout(dir: &Path, base: &str) -> Checkout {
        Checkout {
            id: "c".into(),
            task_id: "t".into(),
            project_id: "p".into(),
            path: dir.to_string_lossy().into_owned(),
            base: base.into(),
            base_commit: None,
            push_lease: None,
            point_before_update: None,
            last_head: None,
        }
    }

    #[test]
    fn a_folder_an_agent_moved_to_its_own_branch_is_asked_about_that_branch_too() {
        let dir = repo();
        git(&dir, &["checkout", "-q", "-b", "fix/DT-22699-flight-offer-refused"]);
        assert_eq!(
            branches_of(&checkout(&dir, "main"), "DT-22303"),
            vec!["DT-22303".to_string(), "fix/DT-22699-flight-offer-refused".to_string()],
        );
    }

    #[test]
    fn a_folder_on_the_task_branch_is_asked_about_it_once() {
        let dir = repo();
        git(&dir, &["checkout", "-q", "-b", "DT-22303"]);
        assert_eq!(branches_of(&checkout(&dir, "main"), "DT-22303"), vec!["DT-22303".to_string()]);
    }

    #[test]
    fn a_task_branch_pushed_under_another_name_is_asked_about_that_name_too() {
        let dir = repo();
        git(&dir, &["checkout", "-q", "-b", "DT-22596"]);
        git(&dir, &["config", "branch.DT-22596.remote", "origin"]);
        git(&dir, &["config", "branch.DT-22596.merge", "refs/heads/reduce-local-memory"]);
        assert_eq!(
            branches_of(&checkout(&dir, "main"), "DT-22596"),
            vec!["DT-22596".to_string(), "reduce-local-memory".to_string()],
        );
    }

    #[test]
    fn a_branch_pushing_to_its_base_or_to_another_remote_adds_nothing() {
        let dir = repo();
        git(&dir, &["checkout", "-q", "-b", "DT-1"]);
        git(&dir, &["config", "branch.DT-1.remote", "origin"]);
        git(&dir, &["config", "branch.DT-1.merge", "refs/heads/development"]);
        assert_eq!(branches_of(&checkout(&dir, "development"), "DT-1"), vec!["DT-1".to_string()]);
        git(&dir, &["config", "branch.DT-1.remote", "fork"]);
        git(&dir, &["config", "branch.DT-1.merge", "refs/heads/fix-it"]);
        assert_eq!(branches_of(&checkout(&dir, "development"), "DT-1"), vec!["DT-1".to_string()]);
    }

    #[test]
    fn an_agents_branch_and_where_it_pushes_are_both_asked_about() {
        let dir = repo();
        git(&dir, &["checkout", "-q", "-b", "fix/memory"]);
        git(&dir, &["config", "branch.fix/memory.remote", "origin"]);
        git(&dir, &["config", "branch.fix/memory.merge", "refs/heads/reduce-local-memory"]);
        assert_eq!(
            branches_of(&checkout(&dir, "main"), "DT-1"),
            vec!["DT-1".to_string(), "fix/memory".to_string(), "reduce-local-memory".to_string()],
        );
    }

    #[test]
    fn a_folder_on_its_base_or_the_default_branch_or_detached_adds_nothing() {
        let dir = repo();
        git(&dir, &["branch", "development"]);
        git(&dir, &["checkout", "-q", "development"]);
        assert_eq!(branches_of(&checkout(&dir, "development"), "DT-1"), vec!["DT-1".to_string()]);
        git(&dir, &["checkout", "-q", "main"]);
        assert_eq!(branches_of(&checkout(&dir, "development"), "DT-1"), vec!["DT-1".to_string()]);
        git(&dir, &["checkout", "-q", "--detach"]);
        assert_eq!(branches_of(&checkout(&dir, "main"), "DT-1"), vec!["DT-1".to_string()]);
    }

    #[test]
    fn pull_requests_from_both_branches_are_listed_newest_first_and_once() {
        let prs = newest_first(vec![pr(731, "DT-22303"), pr(763, "fix/x"), pr(731, "DT-22303"), pr(12, "DT-22303")]);
        assert_eq!(prs.iter().map(|p| p.number).collect::<Vec<_>>(), vec![763, 731, 12]);
    }
}
