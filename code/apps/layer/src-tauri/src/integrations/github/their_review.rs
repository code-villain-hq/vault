//! Someone else's pull request, reviewed by Layer for you (REV-15 to
//! REV-17): the pull request with its description, which the reviewer reads
//! as requirements, and one review posted from your account with the
//! findings you picked.

use serde_json::{json, Value};

use super::{to_pr, GitHub, PullRequest};
use crate::error::{Error, Result};
use crate::integrations::str_at;

/// How the posted review stands: GitHub's own two, with no Approve
/// (REV-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewEvent {
    Comment,
    RequestChanges,
}

impl ReviewEvent {
    fn as_str(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

/// One inline comment of a review: on `line` of `path`, on the side of the
/// pull request's head.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineComment {
    pub path: String,
    pub line: u32,
    pub body: String,
}

/// The review GitHub made: its page, and each inline comment's in the order
/// they were sent (the review's own page where one was not found).
#[derive(Debug, Clone, PartialEq)]
pub struct PostedReview {
    pub url: String,
    pub comment_urls: Vec<String>,
}

impl GitHub {
    /// A pull request, and its description as its author wrote it.
    pub(crate) async fn pull_with_body(&self, owner: &str, repo: &str, number: u64) -> Result<(PullRequest, String)> {
        let v = self.json(self.req(reqwest::Method::GET, &format!("/repos/{owner}/{repo}/pulls/{number}"))).await?;
        Ok((to_pr(&v), str_at(&v, "body")))
    }

    /// Post one review on `commit` of a pull request: `body` and `comments`,
    /// as `event`.
    #[allow(clippy::too_many_arguments)] // one call site; a struct would only rename them
    pub(crate) async fn post_review(
        &self,
        owner: &str,
        repo: &str,
        number: u64,
        commit: &str,
        event: ReviewEvent,
        body: &str,
        comments: &[InlineComment],
    ) -> Result<PostedReview> {
        if commit.len() < 7 || commit.len() > 64 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Other(format!("{commit:?} is not a commit")));
        }
        let path = format!("/repos/{owner}/{repo}/pulls/{number}/reviews");
        let mut review = json!({
            "commit_id": commit,
            "event": event.as_str(),
            "comments": comments
                .iter()
                .map(|c| json!({ "path": c.path, "line": c.line, "side": "RIGHT", "body": c.body }))
                .collect::<Vec<_>>(),
        });
        // An empty body is left out, not sent: the comments are the review.
        if !body.trim().is_empty() {
            review["body"] = json!(body);
        }
        let v = self.json(self.req(reqwest::Method::POST, &path).json(&review)).await?;
        let url = str_at(&v, "html_url");
        let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
        if comments.is_empty() || id == 0 {
            return Ok(PostedReview { comment_urls: vec![url.clone(); comments.len()], url });
        }
        // The review's answer has no comments in it: they are read back. A
        // failed read still leaves the review posted, so each links to it.
        let made = self
            .json(self.req(reqwest::Method::GET, &format!("{path}/{id}/comments?per_page=100")))
            .await
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        Ok(PostedReview { comment_urls: comment_urls(comments, &made, &url), url })
    }
}

/// Each sent comment's page, matched by file, line and text among those
/// GitHub made; the review's page for one it did not return.
fn comment_urls(sent: &[InlineComment], made: &[Value], review_url: &str) -> Vec<String> {
    let mut taken = vec![false; made.len()];
    sent.iter()
        .map(|c| {
            let at = made.iter().enumerate().position(|(i, m)| {
                !taken[i]
                    && str_at(m, "path") == c.path
                    && m.get("line").or_else(|| m.get("original_line")).and_then(Value::as_u64) == Some(c.line.into())
                    && str_at(m, "body").trim() == c.body.trim()
            });
            match at {
                Some(i) => {
                    taken[i] = true;
                    str_at(&made[i], "html_url")
                }
                None => review_url.to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_comment_links_to_the_one_github_made_for_it() {
        let sent = vec![
            InlineComment { path: "a.ts".into(), line: 3, body: "Same words".into() },
            InlineComment { path: "a.ts".into(), line: 9, body: "Same words".into() },
            InlineComment { path: "b.ts".into(), line: 1, body: "Lost".into() },
        ];
        let made = vec![
            json!({ "path": "a.ts", "line": 9, "body": "Same words", "html_url": "u9" }),
            json!({ "path": "a.ts", "line": 3, "body": "Same words\n", "html_url": "u3" }),
        ];
        assert_eq!(comment_urls(&sent, &made, "review"), ["u3", "u9", "review"]);
    }
}
