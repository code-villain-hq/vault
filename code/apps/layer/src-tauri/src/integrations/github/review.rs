//! Layer's review on GitHub (REVW-15, REVW-16): a section of the pull
//! request's description the app owns, and a commit status on its head.
//! What goes in them is decided in `commands/review_pr.rs`; this only
//! writes them.

use serde_json::{json, Value};

use super::siblings::with_section;
use super::GitHub;
use crate::error::{Error, Result};

pub(crate) const START: &str = "<!-- layer-review:start -->";
pub(crate) const END: &str = "<!-- layer-review:end -->";
/// The status's name on GitHub, what a team names in branch protection.
pub const CONTEXT: &str = "Layer review";
/// GitHub refuses a longer description.
const DESCRIPTION_MAX: usize = 140;

/// A commit status's state, as GitHub spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusState {
    Pending,
    Success,
    Failure,
}

impl StatusState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

impl GitHub {
    /// Write `text` as the review section of a pull request's description,
    /// leaving the rest as the author wrote it. Nothing is sent when the
    /// section already says that.
    pub(crate) async fn put_review_section(&self, owner: &str, name: &str, number: u64, text: &str) -> Result<()> {
        let path = format!("/repos/{owner}/{name}/pulls/{number}");
        let v = self.json(self.req(reqwest::Method::GET, &path)).await?;
        let body = v.get("body").and_then(Value::as_str).unwrap_or_default();
        let next = with_review(body, text);
        if next != body {
            self.json(self.req(reqwest::Method::PATCH, &path).json(&json!({ "body": next }))).await?;
        }
        Ok(())
    }

    /// Set the "Layer review" status on a commit.
    pub(crate) async fn set_review_status(
        &self,
        owner: &str,
        name: &str,
        sha: &str,
        state: StatusState,
        description: &str,
    ) -> Result<()> {
        // The sha comes back from GitHub, but it still goes into a URL path.
        if sha.len() < 7 || sha.len() > 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Other(format!("{sha:?} is not a commit")));
        }
        let description: String = description.chars().take(DESCRIPTION_MAX).collect();
        self.json(self.req(reqwest::Method::POST, &format!("/repos/{owner}/{name}/statuses/{sha}")).json(&json!({
            "state": state.as_str(),
            "description": description,
            "context": CONTEXT,
        })))
        .await?;
        Ok(())
    }
}

/// `body` with its review section replaced by `text`, or added at the end.
pub fn with_review(body: &str, text: &str) -> String {
    with_section(body, START, END, &format!("{START}\n{}\n{END}", text.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_gains_the_review_below_what_was_written() {
        let body = with_review("Fixes the race.", "**Layer's review** at `4a1c9e0`: clean.");
        assert_eq!(
            body,
            "Fixes the race.\n\n<!-- layer-review:start -->\n**Layer's review** at `4a1c9e0`: clean.\n<!-- layer-review:end -->"
        );
    }

    #[test]
    fn a_later_review_replaces_only_its_own_section() {
        let first = with_review("Fixes the race.\n\nThanks!", "2 must fix.");
        let edited = first.replace("Thanks!", "Thanks, all!");

        let second = with_review(&edited, "clean.");

        assert!(second.starts_with("Fixes the race.\n\nThanks, all!\n\n<!-- layer-review:start -->\nclean."));
        assert!(!second.contains("must fix"));
        assert_eq!(with_review(&second, "clean."), second);
    }

    #[test]
    fn the_sibling_list_and_the_review_keep_each_other() {
        let web = super::super::Sibling {
            repo: "web".into(),
            owner: "acme".into(),
            name: "web".into(),
            number: 12,
            url: "https://github.com/acme/web/pull/12".into(),
        };
        let listed = super::super::siblings::with_siblings("Spec.", &[&web], None);

        let both = with_review(&listed, "clean.");

        let again = super::super::siblings::with_siblings(&both, &[&web], None);

        assert!(again.starts_with("Spec.\n\n"));
        assert!(again.contains("web: https://github.com/acme/web/pull/12"));
        assert!(again.contains("<!-- layer-review:start -->\nclean.\n<!-- layer-review:end -->"));
    }
}
