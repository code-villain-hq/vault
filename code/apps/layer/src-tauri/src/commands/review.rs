//! Layer's review of a task before it is pushed (§30): the record the
//! Review tab reads, what follows from it (verdict, risk), and the commands
//! that start one, dismiss a finding and send the fixes to an agent. The run
//! itself is `review_run.rs`; the pull request's side is `review_pr.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Emitter};

use crate::config::Task;
use crate::error::{Error, Result};
use crate::git;

use super::AppState;

/// Beside the worktrees, in the task folder (REVW-18).
pub(crate) const REVIEWS_DIR: &str = ".reviews";
/// The fixes, when they are too long to type (REVW-9).
pub(crate) const FIXES_FILE: &str = "REVIEW_FIXES.md";
/// Automatic reviews in a row before the next waits for a click (REVW-12).
pub(crate) const AUTO_LIMIT: u32 = 5;

pub use super::review_progress::*;
pub use super::review_record::*;

pub(crate) fn now_ms() -> i64 {
    code_villain_time::Timestamp::now().as_millisecond()
}

/// The review's folder: the task folder's `.reviews/`, or for a task with
/// no folder of its own (the one-repo layout) one under the config folder,
/// never inside a worktree (DISK-1).
pub(crate) fn reviews_dir(state: &AppState, task: &Task) -> PathBuf {
    match super::agent_file_dir(state, task) {
        Some(dir) => dir.join(REVIEWS_DIR),
        None => state.config.folder().join("reviews").join(&task.id),
    }
}

/// Left in `.reviews/` while a review runs. A review the app quit in the
/// middle of (a release installed over it, a crash) left its pull requests
/// pending on the step it was on, "Checking findings…", for good (REVW-16).
const RUNNING_MARK: &str = "running";

pub(crate) fn mark_running(dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(dir.join(RUNNING_MARK), "")) {
        eprintln!("villain-layer: could not mark a review running in {}: {e}", dir.display());
    }
}

pub(crate) fn unmark_running(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(RUNNING_MARK));
}

/// Whether a review was running here when the app last quit; the mark goes.
pub(crate) fn take_interrupted(dir: &Path) -> bool {
    std::fs::remove_file(dir.join(RUNNING_MARK)).is_ok()
}

pub(crate) fn load(dir: &Path) -> Option<ReviewRecord> {
    serde_json::from_str(&std::fs::read_to_string(dir.join("latest.json")).ok()?).ok()
}

/// Write the record and its report, each whole (via a temp file).
pub(crate) fn save(dir: &Path, task: &Task, record: &ReviewRecord) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let write = |name: &str, text: String| -> Result<()> {
        let tmp = dir.join(format!(".{name}.tmp"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, dir.join(name))?;
        Ok(())
    };
    write("latest.json", serde_json::to_string_pretty(record)?)?;
    write("report.md", report_md(&task.name, record))
}

/// Save the record, and fold it into each repository's history (REVW-28).
/// The history is what Layer learns from: a failure to write it is said,
/// never the save's.
pub(crate) fn keep(state: &AppState, dir: &Path, task: &Task, record: &ReviewRecord) -> Result<()> {
    save(dir, task, record)?;
    if let Err(e) = super::review_history::remember(state.config.folder(), &task.id, record) {
        eprintln!("villain-layer: the review history of {} could not be written: {e}", task.id);
    }
    Ok(())
}

/// What the tab leads with (REVW-1, REVW-7, REVW-10).
pub(crate) fn verdict(record: Option<&ReviewRecord>, stale: bool, running: bool) -> &'static str {
    if running {
        return "reviewing";
    }
    let Some(record) = record else { return "none" };
    if record.repos.is_empty() && record.error.is_some() {
        return "failed";
    }
    if stale {
        return "stale";
    }
    let open = |tier: Tier| record.findings.iter().any(|f| f.open() && f.tier == tier && f.check != Check::Rejected);
    if record.findings.iter().any(ReviewFinding::blocks) {
        "blocked"
    } else if open(Tier::ShouldFix) || open(Tier::MustFix) {
        "look"
    } else {
        "clean"
    }
}

const SENSITIVE: &[&str] =
    &["auth", "login", "session", "password", "secret", "token", "crypto", "payment", "billing", "permission"];
const MANIFESTS: &[&str] = &[
    "package.json",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "requirements.txt",
    "pyproject.toml",
    "Gemfile",
    "composer.json",
];

fn is_test(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("test") || p.contains("spec.") || p.contains("__tests__") || p.ends_with("_spec.rb")
}

fn is_code(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default();
    matches!(
        ext,
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "java" | "kt" | "rb" | "php" | "cs" | "swift" | "scala"
    )
}

/// The risk a review never goes below (REVW-7), and why, from what the
/// branches touched alone.
pub(crate) fn risk_floor(touched: &[(String, Vec<git::Touched>)]) -> (Risk, Vec<String>) {
    let mut why = Vec::new();
    let mut high = false;
    let mut lines = 0;
    let (mut code, mut tests) = (false, false);
    for (repo, files) in touched {
        for f in files {
            let lower = f.path.to_ascii_lowercase();
            let name = lower.rsplit('/').next().unwrap_or_default();
            let reason = if lower.contains("migration") || lower.contains("migrate") {
                Some("a migration")
            } else if name.ends_with(".lock") || name == "package-lock.json" || name == "go.sum" {
                Some("a lockfile")
            } else if MANIFESTS.iter().any(|m| name == m.to_ascii_lowercase()) {
                Some("a dependency manifest")
            } else if lower.starts_with(".github/workflows/") || name == "dockerfile" || lower.contains(".gitlab-ci") {
                Some("CI or deployment")
            } else if SENSITIVE.iter().any(|s| lower.contains(s)) {
                Some("auth, payments or secrets")
            } else {
                None
            };
            if let Some(reason) = reason {
                high = true;
                why.push(format!("{reason}: {repo}/{}", f.path));
            }
            lines += f.added + f.removed;
            if is_test(&f.path) {
                tests = true;
            } else if is_code(&f.path) {
                code = true;
            }
        }
    }
    why.truncate(5);
    if high {
        return (Risk::High, why);
    }
    if lines > 400 {
        return (Risk::Medium, vec![format!("{lines} lines changed")]);
    }
    if code && !tests {
        return (Risk::Medium, vec!["code changed with no test changed".into()]);
    }
    (Risk::Low, Vec::new())
}

/// Mark the findings the user dismissed before, and keep what they
/// dismissed. One whose tier went up is open again (REVW-8).
pub(crate) fn carry_dismissals(findings: &mut [ReviewFinding], dismissed: &[Dismissal]) -> Vec<Dismissal> {
    let mut kept = Vec::new();
    for d in dismissed {
        match findings.iter_mut().find(|f| f.id == d.id) {
            Some(f) if f.tier.rank() > d.tier.rank() => f.dismissed = false,
            Some(f) => {
                f.dismissed = true;
                kept.push(d.clone());
            }
            // Not found this time: kept, in case it comes back.
            None => kept.push(d.clone()),
        }
    }
    kept
}

fn tier_word(t: Tier) -> &'static str {
    match t {
        Tier::MustFix => "Must fix",
        Tier::ShouldFix => "Worth a look",
        Tier::CouldFix => "Could fix",
    }
}

/// The record as a person reads it (`report.md`).
pub(crate) fn report_md(task: &str, r: &ReviewRecord) -> String {
    let mut out = format!("# Layer review: {task}\n\n");
    for repo in &r.repos {
        out.push_str(&format!(
            "- {}: {} files, +{} −{}, at {}\n",
            repo.repo,
            repo.files,
            repo.added,
            repo.removed,
            repo.at()
        ));
    }
    out.push_str(&format!("\nRisk: {:?}", r.risk).to_lowercase());
    if !r.risk_why.is_empty() {
        out.push_str(&format!(" ({})", r.risk_why.join("; ")));
    }
    out.push_str("\n\n");
    if !r.summary.is_empty() {
        out.push_str(&format!("{}\n\n", r.summary));
    }
    for p in &r.parts {
        if let Some(d) = &p.diagram {
            let place = p.repo.as_ref().map(|repo| format!(" in {repo}")).unwrap_or_default();
            out.push_str(&format!("How it flows{place}:\n\n```mermaid\n{d}\n```\n\n"));
        }
    }
    if let Some(e) = &r.error {
        out.push_str(&format!("Part of the review failed: {e}\n\n"));
    }
    for tier in [Tier::MustFix, Tier::ShouldFix, Tier::CouldFix] {
        let list: Vec<_> = r.findings.iter().filter(|f| f.tier == tier).collect();
        if list.is_empty() {
            continue;
        }
        out.push_str(&format!("## {}\n\n", tier_word(tier)));
        for f in list {
            let mut marks = Vec::new();
            if f.dismissed {
                marks.push("dismissed");
            }
            if f.pre_existing {
                marks.push("was there before");
            }
            if f.check == Check::Disputed {
                marks.push("disputed");
            }
            if f.check == Check::Unverified {
                marks.push("not verified");
            }
            let marks = if marks.is_empty() { String::new() } else { format!(" ({})", marks.join(", ")) };
            let repo = f.repo.as_deref().map(|r| format!("{r}: ")).unwrap_or_default();
            out.push_str(&format!("- **{}** {}{}{marks}\n", f.id, repo, f.title));
            if !f.place().is_empty() {
                out.push_str(&format!("  `{}`\n", f.place()));
            }
            if !f.detail.is_empty() {
                out.push_str(&format!("  {}\n", f.detail));
            }
            if !f.fix_prompt.is_empty() {
                out.push_str(&format!("  Fix: {}\n", f.fix_prompt));
            }
        }
        out.push('\n');
    }
    if r.rejected > 0 {
        out.push_str(&format!("{} more were checked and disproved.\n", r.rejected));
    }
    out
}

pub(crate) fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// Whether the work in `dir` is still what `r` reviewed: the same tree, so
/// uncommitted work that was reviewed and then committed as it was stays
/// reviewed, and an edit after the review, committed or not, does not.
pub(crate) fn still_reviewed(dir: &Path, r: &ReviewedRepo, dirty: bool) -> bool {
    let now =
        if dirty { git::work_tree(dir).ok() } else { git::head_commit(dir).ok().and_then(|h| git::tree_of(dir, &h)) };
    now.is_some() && now == git::tree_of(dir, &r.to)
}

/// The tab's state for `task`: the record, whether it is still of each
/// repository's work, and what is running.
pub(crate) fn state_of(state: &AppState, task: &Task) -> ReviewState {
    let record = load(&reviews_dir(state, task));
    let progress = progress_of(&task.id);
    let mut stale = Vec::new();
    let mut unreviewed = Vec::new();
    let mut uncommitted = 0;
    for checkout in state.config.checkouts_of(&task.id) {
        let dir = Path::new(&checkout.path);
        let Ok(head) = git::head_commit(dir) else { continue };
        let dirty = git::status(dir).map(|s| s.dirty_files).unwrap_or(0);
        uncommitted += dirty;
        let reviewed = record.as_ref().and_then(|r| r.repos.iter().find(|x| x.checkout_id == checkout.id));
        let name = state.config.project(&checkout.project_id).map(|p| p.name).unwrap_or_default();
        match reviewed {
            Some(r) if !still_reviewed(dir, r, dirty > 0) => stale.push(Stale {
                checkout_id: checkout.id.clone(),
                repo: name,
                reviewed: r.at(),
                commits_since: git::commits_between(dir, &r.to, &head),
            }),
            Some(_) => {}
            None => {
                let point = git::baseline(dir, &checkout.base, checkout.base_commit.as_deref());
                if dirty > 0 || git::commits_between(dir, &point, &head) > 0 {
                    unreviewed.push(name);
                }
            }
        }
    }
    // A repository with commits the review left out is as good as stale,
    // once there is a review at all.
    let out_of_date = !stale.is_empty() || (record.is_some() && !unreviewed.is_empty());
    let verdict = verdict(record.as_ref(), out_of_date, progress.is_some()).to_string();
    let must_fix = record.as_ref().map(|r| r.findings.iter().filter(|f| f.blocks()).count() as u32).unwrap_or(0);
    let held = record.as_ref().is_some_and(|r| r.auto_runs >= AUTO_LIMIT);
    ReviewState { verdict, record, progress, stale, unreviewed, uncommitted, must_fix, held }
}

/// Tell the UI a task's review changed.
pub(crate) fn changed(app: &AppHandle, task_id: &str) {
    let _ = app.emit("review:changed", task_id);
}

/// The Review tab's state for a task.
#[tauri::command]
pub async fn task_review(app: AppHandle, task_id: String) -> Result<ReviewState> {
    super::blocking(app, move |state| {
        let task = state.config.task(&task_id)?;
        Ok(state_of(state, &task))
    })
    .await
}

/// Start a review of the task's work, committed or not (Review on the tab). Returns
/// at once; `review:changed` says when it moves on.
#[tauri::command]
pub async fn task_review_start(app: AppHandle, task_id: String) -> Result<super::Start> {
    let handle = app.clone();
    super::blocking(app, move |_| super::review_run::start(&handle, &task_id, Trigger::User)).await
}

/// Dismiss a finding, or take the dismissal back (REVW-8).
#[tauri::command]
pub async fn task_review_dismiss(app: AppHandle, task_id: String, finding_id: String, dismissed: bool) -> Result<()> {
    let id = task_id.clone();
    super::blocking(app.clone(), move |state| {
        let task = state.config.task(&id)?;
        let dir = reviews_dir(state, &task);
        let mut record = load(&dir).ok_or_else(|| Error::NotFound("this task has no review".into()))?;
        let finding = record
            .findings
            .iter_mut()
            .find(|f| f.id == finding_id)
            .ok_or_else(|| Error::NotFound(format!("no finding {finding_id}")))?;
        finding.dismissed = dismissed;
        let tier = finding.tier;
        record.dismissed.retain(|d| d.id != finding_id);
        if dismissed {
            record.dismissed.push(Dismissal { id: finding_id, tier });
        }
        keep(state, &dir, &task, &record)
    })
    .await?;
    changed(&app, &task_id);
    // The PR's status and description say what the tab says (REVW-15/16):
    // a dismissed must-fix once left "N must fix" failing on the PR until
    // the next review or push, while the tab said Ready to push.
    super::review_pr::publish_later(&app, &task_id);
    Ok(())
}

/// The fixes for `finding_ids` as one prompt, with the user's words for any
/// finding in `edits` (REVW-21), typed into `pane_id` when given (REVW-9),
/// and returned either way, for the clipboard or to start an agent with.
/// With `draft`, it is only put in the agent's box, not sent.
#[tauri::command]
pub async fn task_review_fix(
    app: AppHandle,
    task_id: String,
    finding_ids: Vec<String>,
    edits: HashMap<String, String>,
    pane_id: Option<String>,
    draft: bool,
) -> Result<String> {
    let id = task_id.clone();
    let (prompt, sent) = super::blocking(app.clone(), move |state| {
        let task = state.config.task(&id)?;
        let dir = reviews_dir(state, &task);
        let mut record = load(&dir).ok_or_else(|| Error::NotFound("this task has no review".into()))?;
        let chosen: Vec<&ReviewFinding> = record.findings.iter().filter(|f| finding_ids.contains(&f.id)).collect();
        if chosen.is_empty() {
            return Err(Error::Other("nothing chosen to fix".into()));
        }
        if !draft && chosen.iter().all(|f| f.awaiting()) {
            return Err(Error::Other("these were sent already; the agent has not answered yet".into()));
        }
        // Drafted, or for the clipboard, nothing is sent and nothing is marked.
        let pane = match pane_id {
            Some(pane) if !draft => pane,
            other => {
                let prompt = fix_prompt(&task.id, &task.branch, &chosen, &edits);
                if let Some(pane) = other {
                    super::put_in_box(state, &task, &pane, FIXES_FILE, &prompt)?;
                }
                return Ok((prompt, false));
            }
        };
        // One sent and not answered yet is not sent again with the rest.
        let chosen: Vec<&ReviewFinding> = chosen.into_iter().filter(|f| !f.awaiting()).collect();
        let prompt = fix_prompt(&task.id, &task.branch, &chosen, &edits);
        super::hand_over(state, &task, &pane, FIXES_FILE, &prompt)?;
        let agent = state.ptys.info(&pane).map(|p| p.topic.unwrap_or(p.title)).unwrap_or_default();
        let ids: Vec<String> = chosen.iter().map(|f| f.id.clone()).collect();
        mark_sent(&mut record, &ids, &edits, &pane, &agent, now_ms());
        keep(state, &dir, &task, &record)?;
        Ok((prompt, true))
    })
    .await?;
    if sent {
        changed(&app, &task_id);
    }
    Ok(prompt)
}

/// What the agent is asked for a finding: the user's words over the
/// reviewer's; an emptied box means the reviewer's.
fn asked_for<'a>(f: &'a ReviewFinding, edits: &'a HashMap<String, String>) -> &'a str {
    let edited = edits.get(&f.id).map(|e| e.trim()).filter(|e| !e.is_empty());
    edited.unwrap_or(if f.fix_prompt.is_empty() { &f.detail } else { &f.fix_prompt })
}

/// Mark `ids` as sent to `pane` now (REVW-22).
fn mark_sent(
    record: &mut ReviewRecord,
    ids: &[String],
    edits: &HashMap<String, String>,
    pane: &str,
    agent: &str,
    at_ms: i64,
) {
    for f in record.findings.iter_mut().filter(|f| ids.contains(&f.id)) {
        let asked = asked_for(f, edits).to_string();
        f.sent = Some(SentFix { pane_id: pane.into(), agent: agent.into(), at_ms, asked });
    }
}

/// What an agent is told to fix: each finding's place and instruction, and
/// to say what it did.
pub(crate) fn fix_prompt(
    task_id: &str,
    branch: &str,
    findings: &[&ReviewFinding],
    edits: &HashMap<String, String>,
) -> String {
    let mut out = format!(
        "Layer's review of `{branch}` found {} to fix before this is pushed:\n",
        if findings.len() == 1 { "one thing".to_string() } else { format!("{} things", findings.len()) }
    );
    for (i, f) in findings.iter().enumerate() {
        let repo = f.repo.as_deref().map(|r| format!("[{r}] ")).unwrap_or_default();
        let place = if f.place().is_empty() { String::new() } else { format!(" ({})", f.place()) };
        out.push_str(&format!("\n{}. {} {repo}{}{place}\n", i + 1, f.id, f.title));
        out.push_str(&format!("   {}\n", asked_for(f, edits)));
    }
    out.push_str(&format!(
        "\nFix each, and commit. Where you think the review is wrong, say so and why instead of \
         changing the code. Then answer each on Layer's Review tab with the answer_review tool \
         (task_id `{task_id}`, the finding's id as above): fixed once it is committed, or disputes \
         with why. Say what you did about each here too, by number."
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(id: &str, tier: Tier, check: Check) -> ReviewFinding {
        ReviewFinding {
            id: id.into(),
            repo: Some("api".into()),
            tier,
            title: format!("{id} title"),
            file: "src/a.ts".into(),
            line: Some(3),
            check,
            ..Default::default()
        }
    }

    fn record(findings: Vec<ReviewFinding>) -> ReviewRecord {
        ReviewRecord {
            repos: vec![ReviewedRepo {
                checkout_id: "c".into(),
                repo: "api".into(),
                to: "abc1234".into(),
                ..Default::default()
            }],
            findings,
            ..Default::default()
        }
    }

    #[test]
    fn a_sent_fix_is_kept_with_what_it_asked_and_waits_for_the_agents_answer() {
        let mut r = record(vec![
            finding("R1", Tier::MustFix, Check::Confirmed),
            finding("R2", Tier::ShouldFix, Check::Confirmed),
        ]);
        let edits = HashMap::from([("R1".to_string(), "Take the lock first.".to_string())]);

        mark_sent(&mut r, &["R1".into()], &edits, "p1", "Fix login race", 1_000);

        let sent = r.findings[0].sent.as_ref().unwrap();
        assert_eq!((sent.agent.as_str(), sent.asked.as_str()), ("Fix login race", "Take the lock first."));
        assert!(r.findings[0].awaiting() && !r.findings[1].awaiting());
        let answer = |at_ms| AgentAnswer {
            answer: Answer::Disputes,
            why: "It is taken in withSession().".into(),
            commit: None,
            pane_id: Some("p1".into()),
            agent: "Fix login race".into(),
            at_ms,
        };
        r.findings[0].answer = Some(answer(2_000));
        assert!(!r.findings[0].awaiting(), "answered: the user may send it back");
        mark_sent(&mut r, &["R1".into()], &HashMap::new(), "p1", "Fix login race", 3_000);
        assert!(r.findings[0].awaiting(), "sent back after the answer");
    }

    #[test]
    fn only_a_confirmed_open_must_fix_blocks() {
        let blocked = record(vec![finding("R1", Tier::MustFix, Check::Confirmed)]);
        assert_eq!(verdict(Some(&blocked), false, false), "blocked");

        let disputed = record(vec![finding("R1", Tier::MustFix, Check::Disputed)]);
        assert_eq!(verdict(Some(&disputed), false, false), "look", "disputed never blocks, but is worth a look");

        let mut dismissed = finding("R1", Tier::MustFix, Check::Confirmed);
        dismissed.dismissed = true;
        assert_eq!(verdict(Some(&record(vec![dismissed])), false, false), "clean");

        let mut before = finding("R1", Tier::MustFix, Check::Confirmed);
        before.pre_existing = true;
        assert_eq!(verdict(Some(&record(vec![before])), false, false), "clean", "was there before");

        let could = record(vec![finding("R2", Tier::CouldFix, Check::Confirmed)]);
        assert_eq!(verdict(Some(&could), false, false), "clean");
    }

    #[test]
    fn running_and_out_of_date_come_before_what_was_found() {
        let blocked = record(vec![finding("R1", Tier::MustFix, Check::Confirmed)]);
        assert_eq!(verdict(Some(&blocked), true, false), "stale");
        assert_eq!(verdict(Some(&blocked), true, true), "reviewing");
        assert_eq!(verdict(None, false, false), "none");
        let failed = ReviewRecord { error: Some("claude is not on your PATH".into()), ..Default::default() };
        assert_eq!(verdict(Some(&failed), false, false), "failed");
    }

    fn touched(path: &str, added: u32) -> git::Touched {
        git::Touched { path: path.into(), added, removed: 0 }
    }

    #[test]
    fn the_risk_floor_follows_what_the_branch_touched() {
        let (risk, why) = risk_floor(&[("api".into(), vec![touched("db/migrations/004_refunds.sql", 10)])]);
        assert_eq!(risk, Risk::High);
        assert!(why[0].contains("migration"));

        let (risk, _) = risk_floor(&[("web".into(), vec![touched("package.json", 1)])]);
        assert_eq!(risk, Risk::High, "a dependency manifest");

        let (risk, why) = risk_floor(&[("api".into(), vec![touched("src/refunds.ts", 30)])]);
        assert_eq!((risk, why[0].as_str()), (Risk::Medium, "code changed with no test changed"));

        let (risk, _) =
            risk_floor(&[("api".into(), vec![touched("src/refunds.ts", 30), touched("src/refunds.test.ts", 20)])]);
        assert_eq!(risk, Risk::Low);

        let (risk, _) = risk_floor(&[("api".into(), vec![touched("README.md", 900)])]);
        assert_eq!(risk, Risk::Medium, "past 400 lines");
        assert_eq!(Risk::Low.at_least(Risk::High), Risk::High);
        assert_eq!(Risk::Critical.at_least(Risk::High), Risk::Critical);
    }

    #[test]
    fn a_dismissal_holds_until_the_finding_gets_worse() {
        let mut findings =
            vec![finding("R1", Tier::ShouldFix, Check::Confirmed), finding("R2", Tier::MustFix, Check::Confirmed)];
        let earlier = vec![
            Dismissal { id: "R1".into(), tier: Tier::ShouldFix },
            Dismissal { id: "R2".into(), tier: Tier::ShouldFix },
            Dismissal { id: "R9".into(), tier: Tier::CouldFix },
        ];
        let kept = carry_dismissals(&mut findings, &earlier);
        assert!(findings[0].dismissed, "same tier: still dismissed");
        assert!(!findings[1].dismissed, "went up to must fix: open again");
        assert_eq!(kept.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["R1", "R9"]);
    }

    #[test]
    fn the_fix_prompt_names_each_place_and_instruction() {
        let mut a = finding("R1", Tier::MustFix, Check::Confirmed);
        a.fix_prompt = "Round half up in partialRefund.".into();
        let b = ReviewFinding {
            repo: None,
            file: String::new(),
            line: None,
            detail: "The two sides disagree.".into(),
            ..finding("R2", Tier::MustFix, Check::Confirmed)
        };
        let text = fix_prompt("t1", "dt-482", &[&a, &b], &HashMap::new());
        assert!(text.contains("found 2 things"));
        assert!(text.contains("1. R1 [api] R1 title (src/a.ts:3)\n   Round half up in partialRefund."));
        assert!(text.contains("2. R2 R2 title\n   The two sides disagree."));
        assert!(text.contains("answer_review tool (task_id `t1`"), "asks for an answer on the tab (REVW-23)");
    }

    #[test]
    fn the_fix_prompt_sends_the_users_words_over_the_reviewers() {
        let mut a = finding("R1", Tier::MustFix, Check::Confirmed);
        a.fix_prompt = "Round half up in partialRefund.".into();
        let mut b = finding("R2", Tier::MustFix, Check::Confirmed);
        b.fix_prompt = "Keep the reviewer's words.".into();
        let edits = HashMap::from([
            ("R1".to_string(), "  Round half to even, as finance asked.\n".to_string()),
            ("R2".to_string(), "   ".to_string()),
        ]);
        let text = fix_prompt("t1", "dt-482", &[&a, &b], &edits);
        assert!(text.contains("(src/a.ts:3)\n   Round half to even, as finance asked.\n"));
        assert!(!text.contains("Round half up"));
        assert!(text.contains("Keep the reviewer's words."), "an emptied box falls back to the reviewer's");
    }

    #[test]
    fn a_record_survives_the_file_and_the_report_reads() {
        let dir = std::env::temp_dir().join(format!("vl-review-rec-{}", uuid::Uuid::new_v4()));
        let task: Task = serde_json::from_value(serde_json::json!({
            "id": "t", "name": "Partial refunds", "root": "/tmp/x", "branch": "dt-482",
            "created_at": "2026-11-28T00:00:00Z"
        }))
        .unwrap();
        let mut r = record(vec![finding("R1", Tier::MustFix, Check::Confirmed)]);
        r.rejected = 2;
        save(&dir, &task, &r).unwrap();
        assert_eq!(load(&dir), Some(r));
        let report = std::fs::read_to_string(dir.join("report.md")).unwrap();
        assert!(report.starts_with("# Layer review: Partial refunds"));
        assert!(report.contains("## Must fix") && report.contains("2 more were checked and disproved"));
    }

    #[test]
    fn a_review_the_app_quit_in_the_middle_of_is_found_once_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("vl-review-mark-{}", uuid::Uuid::new_v4()));

        mark_running(&dir);
        assert!(take_interrupted(&dir));
        assert!(!take_interrupted(&dir), "the mark goes once it is found");

        mark_running(&dir);
        unmark_running(&dir);
        assert!(!take_interrupted(&dir), "a review that finished leaves nothing");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reviewed_uncommitted_work_stays_reviewed_when_committed_as_it_was_and_not_after_an_edit() {
        let dir = std::env::temp_dir().join(format!("vl-fresh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| git::run_for_tests(&dir, args).unwrap();
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "one"]);
        let head = git::head_commit(&dir).unwrap();

        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        let (to, uncommitted) = git::work_commit(&dir).unwrap();
        let r = ReviewedRepo { to, head: head.clone(), uncommitted, ..Default::default() };
        assert_eq!(r.at(), format!("{} + uncommitted", short(&head)));
        assert!(still_reviewed(&dir, &r, true), "nothing changed since the review");

        std::fs::write(dir.join("a.txt"), "three\n").unwrap();
        assert!(!still_reviewed(&dir, &r, true), "an edit after the review");

        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "two"]);
        assert!(still_reviewed(&dir, &r, false), "committed as it was reviewed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
