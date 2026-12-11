//! Merging a pull request from Layer (PR-20).
//!
//! GitHub merges only with a method the repository allows, and says which
//! it allows on the repository itself. The head the tab showed goes along
//! as `sha`: a push since then makes GitHub refuse, rather than merge code
//! nobody on the tab has seen.

use serde_json::{json, Value};

use super::{failure, GitHub};
use crate::error::{Error, Result};

impl GitHub {
    /// How pull requests merge in `owner/repo`: squash when it is allowed,
    /// else the first it allows. A token that may not see the settings
    /// gets none of the three, and squash is tried, which GitHub refuses by
    /// name if the repository forbids it.
    pub async fn merge_method(&self, owner: &str, repo: &str) -> Result<&'static str> {
        let v = self.json(self.req(reqwest::Method::GET, &format!("/repos/{owner}/{repo}"))).await?;
        Ok(method(&v))
    }

    /// Merge pull request `number` at `head_sha` with `method`. Returns the
    /// merge commit's sha.
    pub async fn merge_pull(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        method: &str,
        head_sha: &str,
    ) -> Result<String> {
        let req = self
            .req(reqwest::Method::PUT, &format!("/repos/{owner}/{repo}/pulls/{number}/merge"))
            .json(&json!({ "merge_method": method, "sha": head_sha }))
            .build()?;
        let res = self.client.execute(req).await?;
        if res.url().origin().ascii_serialization() != self.api_origin {
            return Err(Error::Other("GitHub redirected the API request to another site.".into()));
        }
        let status = res.status();
        let sso = res.headers().get("x-github-sso").and_then(|v| v.to_str().ok()).map(str::to_owned);
        let body = res.text().await?;
        if let Some(why) = refused(status.as_u16(), &body) {
            return Err(Error::Other(why));
        }
        if !status.is_success() {
            return Err(failure(status, sso.as_deref(), &body));
        }
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        Ok(v.get("sha").and_then(Value::as_str).unwrap_or_default().to_string())
    }
}

fn method(repo: &Value) -> &'static str {
    let allows = |k: &str| repo.get(k).and_then(Value::as_bool);
    let ways = [("allow_squash_merge", "squash"), ("allow_merge_commit", "merge"), ("allow_rebase_merge", "rebase")];
    ways.iter().find(|(k, _)| allows(k) == Some(true)).map(|(_, m)| *m).unwrap_or("squash")
}

/// GitHub's own words when it will not merge: 405 when the pull request
/// can't merge as it stands, 409 when its head moved since it was read.
fn refused(status: u16, body: &str) -> Option<String> {
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    match status {
        405 => Some(if said.is_empty() {
            "GitHub won't merge this pull request as it stands.".into()
        } else {
            format!("GitHub won't merge it: {said}")
        }),
        409 => Some("Someone pushed to it since it was read. Nothing was merged: look at it again first.".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squash_wins_when_the_repository_allows_it() {
        let v = json!({ "allow_merge_commit": true, "allow_squash_merge": true, "allow_rebase_merge": true });
        assert_eq!(method(&v), "squash");
    }

    #[test]
    fn without_squash_the_first_method_allowed_is_used() {
        let v = json!({ "allow_merge_commit": false, "allow_squash_merge": false, "allow_rebase_merge": true });
        assert_eq!(method(&v), "rebase");
        let v = json!({ "allow_merge_commit": true, "allow_squash_merge": false, "allow_rebase_merge": true });
        assert_eq!(method(&v), "merge");
    }

    #[test]
    fn settings_the_token_may_not_see_try_squash() {
        assert_eq!(method(&json!({ "name": "web" })), "squash");
    }

    #[test]
    fn a_moved_head_is_refused_without_merging() {
        let why = refused(409, r#"{"message":"Head branch was modified. Review and try the merge again."}"#);
        assert!(why.is_some_and(|w| w.contains("Nothing was merged")));
    }

    #[test]
    fn a_pull_request_that_cannot_merge_says_githubs_reason() {
        let why = refused(405, r#"{"message":"Required status check \"ci\" is expected."}"#);
        assert_eq!(why.as_deref(), Some("GitHub won't merge it: Required status check \"ci\" is expected."));
        assert_eq!(refused(200, "{}"), None);
    }
}
