//! What Layer's reviews of each repository came to (REVW-28): every
//! finding and how it ended, kept in the config folder so it outlasts the
//! task, its worktrees and its `.reviews/`. A task's record says only what
//! its latest review found; learning what a repository gets wrong, and what
//! its people wave away, needs all of them.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::review_record::{Answer, Check, ReviewFinding, ReviewRecord, Tier};
use crate::error::Result;

/// In the config folder, one file per repository.
const HISTORY_DIR: &str = "review-history";
/// The most outcomes one repository keeps; the oldest go first.
const KEEP: usize = 2_000;
/// The most of a finding's text kept: enough to see what it was about.
const DETAIL_CAP: usize = 600;

/// Two reviews finishing together (two tasks on one repository) would each
/// read the file, add their own and write it whole: one would be lost.
static WRITING: Mutex<()> = Mutex::new(());

/// One finding of one task's reviews, and what became of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Outcome {
    pub task_id: String,
    /// The finding's id in that task's reviews (REVW-11).
    pub finding_id: String,
    /// When the review that first found it started.
    pub first_ms: i64,
    /// When the latest review that found it started.
    pub last_ms: i64,
    pub tier: Tier,
    pub check: Check,
    #[serde(default)]
    pub category: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub requirement: Option<String>,
    #[serde(default)]
    pub pre_existing: bool,
    /// Found where no commit had changed anything since the review before:
    /// the reviews before it missed it.
    #[serde(default)]
    pub missed_before: bool,
    #[serde(default)]
    pub dismissed: bool,
    /// Its fix went to an agent.
    #[serde(default)]
    pub sent: bool,
    /// What the agent answered, and why (REVW-23).
    #[serde(default)]
    pub answer: Option<Answer>,
    #[serde(default)]
    pub answer_why: String,
    /// A later review of the task no longer found it.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct History {
    #[serde(default)]
    pub outcomes: Vec<Outcome>,
}

/// A repository's file in `dir`: its name with anything but letters,
/// digits, `.`, `_` and `-` made `_`, so `team/api` cannot reach another
/// folder. The lessons (REVW-29) are kept the same way.
pub(super) fn repo_file(folder: &Path, dir: &str, repo: &str) -> PathBuf {
    let name: String =
        repo.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    let name = name.trim_start_matches('.');
    folder.join(dir).join(format!("{}.json", if name.is_empty() { "_" } else { name }))
}

fn file_of(folder: &Path, repo: &str) -> PathBuf {
    repo_file(folder, HISTORY_DIR, repo)
}

pub(crate) fn load(folder: &Path, repo: &str) -> History {
    std::fs::read_to_string(file_of(folder, repo)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(folder: &Path, repo: &str, history: &History) -> Result<()> {
    let path = file_of(folder, repo);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(history)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(DETAIL_CAP) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// The repository a finding is in: its own, or the review's only one. One
/// across several repositories belongs to none.
fn repo_of<'a>(f: &'a ReviewFinding, record: &'a ReviewRecord) -> Option<&'a str> {
    match (&f.repo, record.repos.as_slice()) {
        (Some(repo), _) => Some(repo),
        (None, [only]) => Some(&only.repo),
        _ => None,
    }
}

fn take(o: &mut Outcome, f: &ReviewFinding, started_ms: i64) {
    o.last_ms = o.last_ms.max(started_ms);
    o.tier = f.tier;
    o.check = f.check;
    o.category = f.category.clone();
    o.title = f.title.clone();
    o.detail = cut(&f.detail);
    o.file = f.file.clone();
    o.requirement = f.requirement.clone();
    o.pre_existing = f.pre_existing;
    o.missed_before |= f.missed_before;
    o.dismissed = f.dismissed;
    o.sent |= f.sent.is_some();
    if let Some(a) = &f.answer {
        o.answer = Some(a.answer);
        o.answer_why = cut(&a.why);
    }
    o.gone = false;
}

/// Fold a task's review into each repository's history: what it found,
/// as it stands now, and what it no longer finds. Saving the same record
/// again (a dismissal, a send, an answer) only updates it.
pub(crate) fn remember(folder: &Path, task_id: &str, record: &ReviewRecord) -> Result<()> {
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    for reviewed in &record.repos {
        let repo = reviewed.repo.as_str();
        let mut history = load(folder, repo);
        let found: Vec<&ReviewFinding> = record.findings.iter().filter(|f| repo_of(f, record) == Some(repo)).collect();
        for f in &found {
            let at = history.outcomes.iter().position(|o| o.task_id == task_id && o.finding_id == f.id);
            let o = match at {
                Some(i) => &mut history.outcomes[i],
                None => {
                    history.outcomes.push(Outcome {
                        task_id: task_id.to_string(),
                        finding_id: f.id.clone(),
                        first_ms: record.started_ms,
                        ..Outcome::default()
                    });
                    let last = history.outcomes.len() - 1;
                    &mut history.outcomes[last]
                }
            };
            take(o, f, record.started_ms);
        }
        // Found by an earlier review of this task, not by this one.
        for o in history.outcomes.iter_mut().filter(|o| o.task_id == task_id && o.last_ms < record.started_ms) {
            o.gone = true;
        }
        let over = history.outcomes.len().saturating_sub(KEEP);
        history.outcomes.drain(..over);
        save(folder, repo, &history)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::review_record::{AgentAnswer, ReviewedRepo, SentFix};
    use super::*;

    fn folder() -> PathBuf {
        std::env::temp_dir().join(format!("vl-review-history-{}", uuid::Uuid::new_v4()))
    }

    fn finding(id: &str, title: &str) -> ReviewFinding {
        ReviewFinding {
            id: id.into(),
            tier: Tier::MustFix,
            check: Check::Confirmed,
            title: title.into(),
            file: "src/session.rs".into(),
            ..Default::default()
        }
    }

    fn review(started_ms: i64, findings: Vec<ReviewFinding>) -> ReviewRecord {
        ReviewRecord {
            started_ms,
            repos: vec![ReviewedRepo { repo: "api".into(), ..Default::default() }],
            findings,
            ..Default::default()
        }
    }

    #[test]
    fn a_finding_is_kept_once_per_task_and_says_how_it_ended() {
        let dir = folder();
        let mut first = review(100, vec![finding("R1", "Refresh races"), finding("R2", "Unwrap in a test")]);
        remember(&dir, "t1", &first).unwrap();
        // Dismissed and sent from the same review: the same two outcomes, updated.
        first.findings[1].dismissed = true;
        first.findings[0].sent =
            Some(SentFix { pane_id: "p".into(), agent: "Claude".into(), at_ms: 150, asked: "".into() });
        first.findings[0].answer = Some(AgentAnswer {
            answer: Answer::Disputes,
            why: "The lock is held by the caller.".into(),
            commit: None,
            pane_id: None,
            agent: "Claude".into(),
            at_ms: 160,
        });
        remember(&dir, "t1", &first).unwrap();
        let h = load(&dir, "api");
        assert_eq!(h.outcomes.len(), 2, "saving the same review again adds nothing");
        assert!(h.outcomes[1].dismissed);
        assert!(h.outcomes[0].sent);
        assert_eq!(h.outcomes[0].answer, Some(Answer::Disputes));
        assert_eq!(h.outcomes[0].answer_why, "The lock is held by the caller.");

        // The next review no longer finds R1: it is gone; R2 is still there.
        remember(&dir, "t1", &review(200, vec![finding("R2", "Unwrap in a test")])).unwrap();
        let h = load(&dir, "api");
        assert!(h.outcomes[0].gone && !h.outcomes[1].gone);
        assert_eq!((h.outcomes[1].first_ms, h.outcomes[1].last_ms), (100, 200));

        // Another task's R1 is another finding.
        remember(&dir, "t2", &review(300, vec![finding("R1", "Refresh races")])).unwrap();
        assert_eq!(load(&dir, "api").outcomes.len(), 3);
    }

    #[test]
    fn a_finding_across_repositories_belongs_to_none_and_a_name_stays_in_its_folder() {
        let dir = folder();
        let mut r = review(100, vec![finding("R1", "Two services disagree")]);
        r.repos.push(ReviewedRepo { repo: "../web".into(), ..Default::default() });
        remember(&dir, "t", &r).unwrap();
        assert!(load(&dir, "api").outcomes.is_empty());
        assert!(load(&dir, "../web").outcomes.is_empty());
        assert!(dir.join(HISTORY_DIR).join("_web.json").exists(), "the name cannot leave the folder");
    }

    #[test]
    fn a_repository_keeps_only_its_latest_outcomes() {
        let dir = folder();
        let many: Vec<ReviewFinding> = (0..KEEP + 5).map(|i| finding(&format!("R{i}"), "x")).collect();
        remember(&dir, "t", &review(100, many)).unwrap();
        let h = load(&dir, "api");
        assert_eq!(h.outcomes.len(), KEEP);
        assert_eq!(h.outcomes[0].finding_id, "R5");
    }
}
