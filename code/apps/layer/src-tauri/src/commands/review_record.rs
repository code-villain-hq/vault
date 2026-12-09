//! What a review keeps (§30, REVW-18): the record saved as
//! `.reviews/latest.json`, its findings, and the state the Review tab reads.
//! What follows from it is `review.rs`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
// The reviewer's own words (must_fix, should_fix, could_fix), as serde writes them.
#[allow(clippy::enum_variant_names)]
pub enum Tier {
    MustFix,
    ShouldFix,
    #[default]
    CouldFix,
}

impl Tier {
    pub(crate) fn rank(self) -> u8 {
        match self {
            Tier::MustFix => 3,
            Tier::ShouldFix => 2,
            Tier::CouldFix => 1,
        }
    }
}

/// What the verifier made of a finding (REVW-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    Confirmed,
    Disputed,
    Rejected,
    /// The verifier did not answer: shown, and like a disputed one it
    /// never blocks.
    #[default]
    Unverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
    Critical,
    #[default]
    Unknown,
}

impl Risk {
    fn rank(self) -> u8 {
        match self {
            Risk::Unknown => 0,
            Risk::Low => 1,
            Risk::Medium => 2,
            Risk::High => 3,
            Risk::Critical => 4,
        }
    }

    pub(crate) fn at_least(self, floor: Risk) -> Risk {
        if floor.rank() > self.rank() {
            floor
        } else {
            self
        }
    }
}

/// Who started a review. Only the user's resets the count of automatic
/// ones (REVW-12): an agent that asks again and again is a loop too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    #[default]
    User,
    Agent,
    Push,
}

/// What an agent said about a finding it was sent (REVW-23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Fixed,
    Disputes,
}

/// An agent's answer to a finding, from `answer_review` (REVW-23). It never
/// clears a finding: the next review's verifier weighs a dispute, or the
/// user agrees by dismissing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentAnswer {
    pub answer: Answer,
    #[serde(default)]
    pub why: String,
    /// For fixed: the commit it names, the repository's HEAD when it answered.
    #[serde(default)]
    pub commit: Option<String>,
    /// The pane that answered, to name it as the picker does while it runs.
    #[serde(default)]
    pub pane_id: Option<String>,
    /// Its name then, for when the pane is gone.
    #[serde(default)]
    pub agent: String,
    pub at_ms: i64,
}

/// A finding's fix as it was sent to an agent (REVW-22), kept in the record
/// so the tab still says so after the window or the app was closed: once
/// it said nothing, and the same fix went out twice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentFix {
    pub pane_id: String,
    /// The agent's name then, for when the pane is gone.
    pub agent: String,
    pub at_ms: i64,
    /// What it was asked: the user's words, or the reviewer's.
    #[serde(default)]
    pub asked: String,
}

/// One thing the review found (REVW-5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReviewFinding {
    /// Kept from one review of the task to the next for the same problem
    /// (REVW-11).
    pub id: String,
    /// The repository it is in; None for one across them (S-3).
    #[serde(default)]
    pub repo: Option<String>,
    pub tier: Tier,
    #[serde(default)]
    pub category: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    /// Relative to the repository.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub requirement: Option<String>,
    #[serde(default)]
    pub fix_prompt: String,
    /// What to write to the author of someone else's pull request (REV-16);
    /// empty in a review of your own branch.
    #[serde(default)]
    pub comment: String,
    /// In a file the branch did not change: never blocks.
    #[serde(default)]
    pub pre_existing: bool,
    #[serde(default)]
    pub check: Check,
    #[serde(default)]
    pub check_note: String,
    #[serde(default)]
    pub dismissed: bool,
    /// Not found by the review before this one.
    #[serde(default)]
    pub new: bool,
    /// New, where no commit changed its file since the review before: that
    /// review missed it (REVW-28).
    #[serde(default)]
    pub missed_before: bool,
    /// What an agent answered about it in this review (REVW-23).
    #[serde(default)]
    pub answer: Option<AgentAnswer>,
    /// The agent's dispute of the same finding in the review before, which
    /// this review's verifier was given (REVW-23).
    #[serde(default)]
    pub disputed_before: Option<AgentAnswer>,
    /// Its fix, sent to an agent from this review (REVW-22).
    #[serde(default)]
    pub sent: Option<SentFix>,
}

impl ReviewFinding {
    /// Open and counted: neither dismissed nor there before the branch.
    pub(crate) fn open(&self) -> bool {
        !self.dismissed && !self.pre_existing
    }

    /// What the tab asks to have fixed, and counts (REVW-24): an open,
    /// confirmed must-fix or worth-a-look.
    pub(crate) fn wants_work(&self) -> bool {
        self.open() && self.check == Check::Confirmed && self.tier != Tier::CouldFix
    }

    /// What holds the work back: an open, confirmed must-fix (REVW-7).
    pub(crate) fn blocks(&self) -> bool {
        self.open() && self.tier == Tier::MustFix && self.check == Check::Confirmed
    }

    /// Sent to an agent that has not answered since (REVW-22): not sent again.
    pub(crate) fn awaiting(&self) -> bool {
        match (&self.sent, &self.answer) {
            (Some(s), Some(a)) => a.at_ms < s.at_ms,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    pub(crate) fn place(&self) -> String {
        match (self.file.is_empty(), self.line) {
            (true, _) => String::new(),
            (false, Some(line)) => format!("{}:{line}", self.file),
            (false, None) => self.file.clone(),
        }
    }
}

/// One repository's part of a review: the commits it covered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReviewedRepo {
    pub checkout_id: String,
    pub repo: String,
    /// The branch point.
    pub from: String,
    /// The commit reviewed: HEAD, or with `uncommitted` a commit of the
    /// uncommitted work on top of HEAD that is on no branch (REVW-2).
    pub to: String,
    /// HEAD when the review started; empty in an older record.
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub files: u32,
    #[serde(default)]
    pub added: u32,
    #[serde(default)]
    pub removed: u32,
}

impl ReviewedRepo {
    /// Where the review read it, as a person says it: a short commit, with
    /// "+ uncommitted" when it read work not committed yet (REVW-2).
    pub fn at(&self) -> String {
        if self.uncommitted && !self.head.is_empty() {
            format!("{} + uncommitted", super::review::short(&self.head))
        } else {
            super::review::short(&self.to)
        }
    }
}

/// A finding the user dismissed, at the tier it had (REVW-8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dismissal {
    pub id: String,
    pub tier: Tier,
}

/// A whole review, as `.reviews/latest.json` keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReviewRecord {
    pub started_ms: i64,
    #[serde(default)]
    pub finished_ms: i64,
    #[serde(default)]
    pub trigger: Trigger,
    /// Automatic reviews in a row, this one included.
    #[serde(default)]
    pub auto_runs: u32,
    #[serde(default)]
    pub repos: Vec<ReviewedRepo>,
    #[serde(default)]
    pub findings: Vec<ReviewFinding>,
    /// Findings the verifiers disproved.
    #[serde(default)]
    pub rejected: u32,
    /// Titles of the findings before this review that it did not find again.
    #[serde(default)]
    pub fixed: Vec<String>,
    /// Findings that wanted work in the reviews of this task before this one
    /// and were gone in the next, added up: the "fixed" of the tab's
    /// fixed/all count (REVW-24).
    #[serde(default)]
    pub fixed_total: u32,
    /// Titles of the findings an agent disputed that this review's verifiers
    /// then disproved: not counted in `rejected` (REVW-23).
    #[serde(default)]
    pub agreed: Vec<String>,
    #[serde(default)]
    pub risk: Risk,
    #[serde(default)]
    pub risk_why: Vec<String>,
    /// The parts as text, for `report.md` and the pull request; an older
    /// review has only this, as `repo: two sentences` lines.
    #[serde(default)]
    pub summary: String,
    /// What the branch does, one part per repository (REVW-26).
    #[serde(default)]
    pub parts: Vec<SummaryPart>,
    /// A stage that failed; what the others found is kept.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub dismissed: Vec<Dismissal>,
}

/// What the branch does in one repository (REVW-26): a sentence, a few short
/// points, and what it changes that the requirements do not ask for. How
/// well it does it is left to the findings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SummaryPart {
    /// Named only when the review covered several.
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub did: String,
    #[serde(default)]
    pub points: Vec<String>,
    #[serde(default)]
    pub unrelated: Option<String>,
    /// How the change flows, as a Mermaid sequence diagram, when Draw a
    /// diagram is on (REVW-27).
    #[serde(default)]
    pub diagram: Option<String>,
}

/// The parts as Markdown: each sentence, its points as a list under it.
pub fn summary_text(parts: &[SummaryPart]) -> String {
    let mut out = Vec::new();
    for p in parts {
        let mut text = match &p.repo {
            Some(repo) => format!("{repo}: {}", p.did),
            None => p.did.clone(),
        };
        for point in &p.points {
            text.push_str(&format!("\n- {point}"));
        }
        if let Some(u) = &p.unrelated {
            text.push_str(&format!("\n- Also carries: {u}"));
        }
        out.push(text);
    }
    out.join("\n\n")
}

/// The diagram of `repo`'s part (REVW-27): the only part's when the review
/// covered one repository, whose part names none.
pub fn diagram_of<'a>(parts: &'a [SummaryPart], repo: &str) -> Option<&'a str> {
    parts.iter().find(|p| p.repo.as_deref().is_none_or(|r| r == repo)).and_then(|p| p.diagram.as_deref())
}

/// A diagram as Markdown that GitHub draws, folded under "How it flows".
pub fn diagram_md(diagram: &str) -> String {
    format!("<details><summary>How it flows</summary>\n\n```mermaid\n{diagram}\n```\n\n</details>")
}

/// A repository whose HEAD moved since it was reviewed (REVW-10).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stale {
    pub checkout_id: String,
    pub repo: String,
    pub reviewed: String,
    pub commits_since: u32,
}

/// What the Review tab shows (REVW-1).
#[derive(Debug, Clone, Serialize)]
pub struct ReviewState {
    /// none, reviewing, failed, stale, blocked, look or clean.
    pub verdict: String,
    pub record: Option<ReviewRecord>,
    pub progress: Option<super::review_progress::Progress>,
    pub stale: Vec<Stale>,
    /// Repositories with commits no review has seen, for a first review.
    pub unreviewed: Vec<String>,
    /// Files with uncommitted changes, which a review does not see.
    pub uncommitted: u32,
    pub must_fix: u32,
    /// The automatic reviews ran out (REVW-12): the next waits for Review.
    pub held: bool,
}
