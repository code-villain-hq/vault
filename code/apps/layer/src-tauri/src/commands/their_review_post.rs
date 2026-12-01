//! Posting what you picked of Layer's review of someone else's pull request
//! (REV-17): one GitHub review from your account, a comment on its line
//! for each finding on the diff, and the rest in the review's body.

use std::collections::HashMap;

use serde::Deserialize;
use tauri::AppHandle;

use crate::error::{Error, Result};
use crate::integrations::github::{InlineComment, ReviewEvent};

use super::review::{self, ReviewFinding};
use super::their_review::{changed, load, save, Posted, PrRef, TheirReview, TheirReviewState};

/// A finding you picked, with the comment as you left it.
#[derive(Debug, Clone, Deserialize)]
pub struct TheirPick {
    pub id: String,
    pub comment: String,
}

/// A review's comment is held to this; GitHub's own limit is 65,536.
const COMMENT_CAP: usize = 20_000;

/// Post the picked findings as one review (REV-17). `request_changes`
/// posts it as Request changes, otherwise as a comment; there is no
/// Approve.
#[tauri::command]
pub async fn their_review_post(
    app: AppHandle,
    repo: String,
    number: u64,
    url: String,
    picks: Vec<TheirPick>,
    request_changes: bool,
) -> Result<TheirReviewState> {
    let pr = PrRef::parse(&repo, number, &url)?;
    let dir = super::blocking(app.clone(), {
        let pr = pr.clone();
        move |state| Ok(pr.dir(state))
    })
    .await?;
    let review = {
        let dir = dir.clone();
        super::off_runtime(move || load(&dir))
            .await?
            .ok_or_else(|| Error::NotFound("this pull request has no review".into()))?
    };
    let plan = plan(&review, &picks)?;
    let event = if request_changes { ReviewEvent::RequestChanges } else { ReviewEvent::Comment };

    let client = {
        use tauri::Manager;
        pr.client(&app.state::<super::AppState>())?
    };
    let posted =
        client.post_review(&pr.owner, &pr.name, pr.number, &review.head_sha, event, &plan.body, &plan.inline).await?;

    let at_ms = review::now_ms();
    let sha = review.head_sha.clone();
    let mut made: Vec<Posted> = plan
        .inline_ids
        .iter()
        .zip(&posted.comment_urls)
        .map(|(id, url)| Posted { id: id.clone(), url: url.clone(), sha: sha.clone(), at_ms })
        .collect();
    made.extend(plan.body_ids.iter().map(|id| Posted {
        id: id.clone(),
        url: posted.url.clone(),
        sha: sha.clone(),
        at_ms,
    }));

    let key = pr.key();
    let out = super::off_runtime(move || -> Result<TheirReviewState> {
        // Read again: a review may have finished while this one was posted.
        let mut now = load(&dir).unwrap_or(review);
        now.posted.retain(|p| !made.iter().any(|m| m.id == p.id));
        now.posted.extend(made);
        save(&dir, &now)?;
        Ok(TheirReviewState {
            review: Some(now),
            progress: review::progress_of(&super::their_review::running_id(&key)),
        })
    })
    .await
    .and_then(|r| r);
    changed(&app, &pr.key());
    // Posted either way: a failed save only loses the links.
    out.map_err(|e| Error::Other(format!("Posted on GitHub, but Layer could not keep that it was: {e}")))
}

/// What one review sends: a comment per finding on the diff, the others
/// in its body.
#[derive(Debug, PartialEq)]
struct Plan {
    inline: Vec<InlineComment>,
    inline_ids: Vec<String>,
    body: String,
    body_ids: Vec<String>,
}

fn plan(review: &TheirReview, picks: &[TheirPick]) -> Result<Plan> {
    if picks.is_empty() {
        return Err(Error::Other("Pick at least one finding to post.".into()));
    }
    if review.head_sha.is_empty() {
        return Err(Error::Other("This review has nothing to post. Review it again.".into()));
    }
    let mut out = Plan { inline: Vec::new(), inline_ids: Vec::new(), body: String::new(), body_ids: Vec::new() };
    let mut body = Vec::new();
    for pick in picks {
        let f: &ReviewFinding = review
            .record
            .findings
            .iter()
            .find(|f| f.id == pick.id && !f.dismissed)
            .ok_or_else(|| Error::NotFound(format!("no finding {} to post. Review it again.", pick.id)))?;
        let text = pick.comment.trim();
        if text.is_empty() {
            return Err(Error::Other(format!("The comment for \"{}\" is empty.", f.title)));
        }
        let text: String = text.chars().take(COMMENT_CAP).collect();
        match f.line.filter(|_| !review.off_diff.contains(&f.id) && !f.file.is_empty()) {
            Some(line) => {
                out.inline.push(InlineComment { path: f.file.clone(), line, body: text });
                out.inline_ids.push(f.id.clone());
            }
            None => {
                let at = match f.line {
                    Some(line) if !f.file.is_empty() => format!(" · `{}:{line}`", f.file),
                    _ if !f.file.is_empty() => format!(" · `{}`", f.file),
                    _ => String::new(),
                };
                body.push(format!("**{}**{at}\n\n{text}", f.title));
                out.body_ids.push(f.id.clone());
            }
        }
    }
    out.body = body.join("\n\n---\n\n");
    Ok(out)
}

/// Per file, the lines of the head a review may comment on: those in a
/// hunk of `patch`, by its `+start,count` ranges.
pub(super) fn diff_lines(patch: &str) -> HashMap<String, Vec<(u32, u32)>> {
    let mut out: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
    let mut file: Option<String> = None;
    for line in patch.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            // A deleted file has no lines in the head; a quoted path is left
            // to the body rather than guessed at.
            file = path.strip_prefix("b/").filter(|p| !p.starts_with('"')).map(str::to_string);
        } else if line.starts_with("diff --git ") {
            file = None;
        } else if let (Some(f), Some(rest)) = (&file, line.strip_prefix("@@ ")) {
            let Some(plus) = rest.split(' ').find_map(|w| w.strip_prefix('+')) else { continue };
            let (start, count) = match plus.split_once(',') {
                Some((s, c)) => (s.parse::<u32>(), c.parse::<u32>()),
                None => (plus.parse::<u32>(), Ok(1)),
            };
            if let (Ok(start), Ok(count)) = (start, count) {
                if count > 0 {
                    out.entry(f.clone()).or_default().push((start, start + count - 1));
                }
            }
        }
    }
    out
}

/// Whether `line` of `file` is one a review comment can be left on.
pub(super) fn on_diff(lines: &HashMap<String, Vec<(u32, u32)>>, file: &str, line: Option<u32>) -> bool {
    let Some(line) = line else { return false };
    lines.get(file).is_some_and(|ranges| ranges.iter().any(|(a, b)| (*a..=*b).contains(&line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::review::{ReviewFinding, ReviewRecord};

    const PATCH: &str = "diff --git a/src/a.ts b/src/a.ts\n\
index 1..2 100644\n\
--- a/src/a.ts\n\
+++ b/src/a.ts\n\
@@ -10,3 +10,5 @@ fn x\n\
 a\n\
+b\n\
@@ -40 +42 @@\n\
-c\n\
+d\n\
diff --git a/gone.ts b/gone.ts\n\
--- a/gone.ts\n\
+++ /dev/null\n\
@@ -1,2 +0,0 @@\n\
-x\n";

    #[test]
    fn a_comment_can_go_only_on_a_line_of_a_hunk_in_the_head() {
        let lines = diff_lines(PATCH);
        assert!(on_diff(&lines, "src/a.ts", Some(10)));
        assert!(on_diff(&lines, "src/a.ts", Some(14)));
        assert!(!on_diff(&lines, "src/a.ts", Some(15)));
        assert!(on_diff(&lines, "src/a.ts", Some(42)));
        assert!(!on_diff(&lines, "src/a.ts", None));
        assert!(!on_diff(&lines, "gone.ts", Some(1)));
    }

    fn finding(id: &str, file: &str, line: Option<u32>) -> ReviewFinding {
        ReviewFinding { id: id.into(), title: format!("Title {id}"), file: file.into(), line, ..Default::default() }
    }

    #[test]
    fn findings_off_the_diff_go_in_the_body_with_their_place() {
        let review = TheirReview {
            head_sha: "abcdef1".into(),
            off_diff: vec!["f2".into()],
            record: ReviewRecord {
                findings: vec![finding("f1", "a.ts", Some(3)), finding("f2", "b.ts", Some(9)), finding("f3", "", None)],
                ..Default::default()
            },
            ..Default::default()
        };
        let pick = |id: &str| TheirPick { id: id.into(), comment: format!(" say {id} ") };

        let p = plan(&review, &[pick("f1"), pick("f2"), pick("f3")]).unwrap();

        assert_eq!(p.inline, vec![InlineComment { path: "a.ts".into(), line: 3, body: "say f1".into() }]);
        assert_eq!(p.inline_ids, ["f1"]);
        assert_eq!(p.body_ids, ["f2", "f3"]);
        assert_eq!(p.body, "**Title f2** · `b.ts:9`\n\nsay f2\n\n---\n\n**Title f3**\n\nsay f3");
        assert!(plan(&review, &[]).is_err());
        assert!(plan(&review, &[TheirPick { id: "f1".into(), comment: "  ".into() }]).is_err());
    }
}
