//! Merge from the Pull requests tab (PR-20).

use tauri::State;

use super::AppState;
use crate::error::{Error, Result};

/// Merge the open pull request of a checkout, at the head the tab showed.
/// Reads the task's pull requests again after, which can finish it (TASK-23).
#[tauri::command]
pub async fn github_merge_pr(
    state: State<'_, AppState>,
    checkout_id: String,
    expected_url: String,
    head_sha: String,
) -> Result<String> {
    let checkout = state.config.checkout(&checkout_id)?;
    let task = state.config.task(&checkout.task_id)?;
    let (origin, client) = super::github_sources::checkout_client(&state, &checkout.path).await?;
    let (owner, name) = origin.slug();
    let branches = super::pr_branches::branches(&checkout, &task.branch).await?;
    let listed = super::pr_branches::open_pull(&client, owner, name, &branches)
        .await?
        .ok_or_else(|| Error::NotFound(format!("an open PR for {}", task.branch)))?;
    super::github_sources::verify_pull_url(&expected_url, &listed.url)?;
    // The list leaves out whether it can merge: only the PR itself says.
    let pr = client.pull(owner, name, listed.number).await?;
    if let Some(why) = cannot_merge(pr.draft, pr.mergeable_state.as_deref(), &pr.head_sha, &head_sha) {
        return Err(Error::Other(why));
    }
    let method = client.merge_method(owner, name).await?;
    client.merge_pull(owner, name, pr.number, method, &head_sha).await?;
    // What it can no longer read is said on the tab; the merge stands.
    let _ = super::github::task_prs(&state, &task.id).await;
    Ok(format!("Merged #{} ({})", pr.number, said(method)))
}

/// Why it may not merge now, as the tab would say it; `None` when it may.
fn cannot_merge(draft: bool, mergeable: Option<&str>, head: &str, shown: &str) -> Option<String> {
    if head != shown {
        return Some("Someone pushed to it since it was read. Nothing was merged: look at it again first.".into());
    }
    if draft {
        return Some("It is a draft: mark it ready for review first.".into());
    }
    match mergeable {
        Some("clean" | "has_hooks") => None,
        Some(state) => Some(blocked(state).into()),
        None => Some(blocked("unknown").into()),
    }
}

/// What GitHub's `mergeable_state` means for Merge, in the tab's words.
pub(crate) fn blocked(state: &str) -> &'static str {
    match state {
        "blocked" => "Required checks or reviews haven't passed yet.",
        "behind" => "Its branch is behind the base: update it first.",
        "dirty" => "It conflicts with the base.",
        "unstable" => "Checks are failing.",
        "draft" => "It is a draft: mark it ready for review first.",
        _ => "GitHub is still working out whether it can merge.",
    }
}

fn said(method: &str) -> &'static str {
    match method {
        "merge" => "merge commit",
        "rebase" => "rebased",
        _ => "squashed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clean_ready_pull_request_at_the_shown_head_merges() {
        assert_eq!(cannot_merge(false, Some("clean"), "a1", "a1"), None);
        assert_eq!(cannot_merge(false, Some("has_hooks"), "a1", "a1"), None);
    }

    #[test]
    fn a_push_since_the_tab_was_read_merges_nothing() {
        let why = cannot_merge(false, Some("clean"), "b2", "a1");
        assert!(why.is_some_and(|w| w.contains("Nothing was merged")));
    }

    #[test]
    fn checks_or_reviews_still_missing_keep_it_from_merging() {
        assert_eq!(cannot_merge(false, Some("blocked"), "a1", "a1").as_deref(), Some(blocked("blocked")));
        assert_eq!(cannot_merge(false, None, "a1", "a1").as_deref(), Some(blocked("unknown")));
        assert!(cannot_merge(true, Some("clean"), "a1", "a1").is_some_and(|w| w.contains("draft")));
    }
}
