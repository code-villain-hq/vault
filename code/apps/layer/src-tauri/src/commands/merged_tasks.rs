//! The tasks whose every pull request merged and that are still here
//! (TASK-23, TASK-24): what a read of the pull requests says of a task, what
//! is left in it, and the list the lair shows. Finishing them is
//! `auto_finish.rs`'s.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use code_villain_time::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Landing;
use crate::error::Result;
use crate::git;
use crate::pty::{Activity, PaneInfo, PaneKind};

use super::github::CheckoutPr;
use super::AppState;

/// How long an agent that held a task up must have been still before the
/// task is finished under it: someone may be reading what it said last.
const QUIET: SignedDuration = SignedDuration::from_mins(30);
/// Commits named in a reason; the rest are counted.
const NAMED: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MergedState {
    /// Nothing stands in the way: it waits for the person's word.
    Ready,
    /// It has work the merged pull requests lack, or finishing it failed.
    Held,
    /// An agent is at work in it, or was a moment ago.
    Busy,
}

/// One merged task that is not finished, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MergedTask {
    pub task_id: String,
    pub state: MergedState,
    pub why: Option<String>,
    /// It merged before Layer watched it, so Layer asks before finishing it.
    pub backlog: bool,
}

/// Worked out again by every read of the pull requests, so not kept on disk.
static MERGED: Mutex<BTreeMap<String, MergedTask>> = Mutex::new(BTreeMap::new());

/// What one read of a task's pull requests says about finishing it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Read {
    /// One is open: it is not over.
    Open,
    /// Every one that was not given up on has merged.
    Merged,
    /// None merged, or none at all.
    Nothing,
    /// A repository could not be read, so nothing is known.
    Unknown,
}

pub(super) fn read(rows: &[CheckoutPr]) -> Read {
    let prs = || rows.iter().filter_map(|r| r.pr.as_ref());
    if prs().any(|p| p.state == "open") {
        Read::Open
    } else if rows.iter().any(|r| r.error.is_some()) {
        Read::Unknown
    } else if prs().any(|p| p.merged) {
        Read::Merged
    } else {
        Read::Nothing
    }
}

fn agents(panes: &[PaneInfo]) -> impl Iterator<Item = &PaneInfo> {
    panes.iter().filter(|p| p.running && p.kind == PaneKind::Agent)
}

/// The agent in the middle of something in it, if one is.
pub(super) fn at_work(panes: &[PaneInfo]) -> Option<String> {
    agents(panes).find_map(|p| match p.activity {
        Activity::Working => Some(format!("{} is still working in it.", p.title)),
        Activity::Asking => Some(format!("{} is waiting for your answer in it.", p.title)),
        _ => None,
    })
}

/// The agent that stopped a moment ago, in a task one held up before.
pub(super) fn just_stopped(panes: &[PaneInfo], now: Timestamp) -> Option<String> {
    let p = agents(panes).find(|p| now - p.activity_since < QUIET)?;
    Some(format!("{} has only just stopped working in it.", p.title))
}

/// Whether to say why it is not finished: an agent at work once, anything
/// else each time the reason is another one.
pub(super) fn is_news(known: &Landing, now: MergedState, why: &str) -> bool {
    match now {
        MergedState::Busy => !known.waited,
        _ => known.said.as_deref() != Some(why),
    }
}

/// What the task holds that its merged pull requests lack, one sentence per
/// repository; empty when nothing would be lost. Runs git: call it off the
/// runtime.
pub(super) fn leftovers(state: &AppState, task_id: &str, rows: &[CheckoutPr]) -> Vec<String> {
    let mut out = Vec::new();
    for c in state.config.checkouts_of(task_id) {
        let Some(row) = rows.iter().find(|r| r.checkout_id == c.id) else { continue };
        let dir = PathBuf::from(&c.path);
        let dirty = git::status(&dir).map(|s| s.dirty_files as usize).unwrap_or_default();
        if dirty > 0 {
            out.push(format!("{} has {}.", row.repo, count(dirty, "uncommitted change")));
        }
        if row.changed == 0 {
            continue;
        }
        let head = row.pr.as_ref().filter(|p| p.merged).map(|p| p.head_sha.as_str());
        let commits = match head {
            Some(head) => git::commits_lacking(&dir, &c.base, head),
            None => git::commits_since(&dir, &c.base, c.base_commit.as_deref()),
        }
        .unwrap_or_default();
        if !commits.is_empty() {
            let lacks = if head.is_some() { "its merged pull request lacks" } else { "no merged pull request has" };
            let mut names: Vec<String> =
                commits.iter().take(NAMED).map(|c| format!("{} {}", c.short, c.subject)).collect();
            if commits.len() > NAMED {
                names.push(format!("and {} more", commits.len() - NAMED));
            }
            out.push(format!("{} has {} {lacks}: {}.", row.repo, count(commits.len(), "commit"), names.join("; ")));
        } else if dirty == 0 {
            let files = count(row.changed, "changed file");
            out.push(format!("{} has {files} its merged pull request lacks.", row.repo));
        }
    }
    out
}

fn count(n: usize, of: &str) -> String {
    format!("{n} {of}{}", if n == 1 { "" } else { "s" })
}

pub(super) fn landing(state: &AppState, task_id: &str) -> Landing {
    state.config.with(|c| c.landings.get(task_id).cloned().unwrap_or_default())
}

/// Change what is remembered of a task, writing the config only when it did
/// change, and dropping what was kept for tasks that are gone.
pub(super) fn remember(state: &AppState, task_id: &str, f: impl FnOnce(&mut Landing)) {
    let before = landing(state, task_id);
    let mut now = before.clone();
    f(&mut now);
    if now == before {
        return;
    }
    let saved = state.config.update(|c| {
        let ids: HashSet<&str> = c.tasks.iter().map(|t| t.id.as_str()).collect();
        c.landings.retain(|id, _| ids.contains(id.as_str()));
        if ids.contains(task_id) {
            c.landings.insert(task_id.to_string(), now);
        }
    });
    if let Err(e) = saved {
        eprintln!("villain-layer: what is known of {task_id}'s merge could not be kept: {e}");
    }
}

/// A pull request is open: Layer may finish the task once it merges, whoever
/// chose to keep it before.
pub(super) fn opened(state: &AppState, task_id: &str) {
    remember(state, task_id, |l| *l = Landing { open_seen: true, ..Default::default() });
}

/// Put a task on the list, or take it off, and tell the window.
pub(super) fn show(app: &AppHandle, task_id: &str, row: Option<MergedTask>) {
    let changed = {
        let mut merged = MERGED.lock();
        match row {
            Some(row) if merged.get(task_id) == Some(&row) => false,
            Some(row) => {
                merged.insert(task_id.to_string(), row);
                true
            }
            None => merged.remove(task_id).is_some(),
        }
    };
    if changed {
        let _ = app.emit("tasks:merged", listed(&app.state::<AppState>()));
    }
}

fn listed(state: &AppState) -> Vec<MergedTask> {
    let ids: HashSet<String> = state.config.with(|c| c.tasks.iter().map(|t| t.id.clone()).collect());
    let mut merged = MERGED.lock();
    merged.retain(|id, _| ids.contains(id));
    merged.values().cloned().collect()
}

/// The merged tasks not finished, for the lair (TASK-24).
#[tauri::command]
pub fn merged_tasks(app: AppHandle) -> Vec<MergedTask> {
    listed(&app.state::<AppState>())
}

/// The person keeps a merged task: it is neither finished nor asked about
/// again, unless another pull request opens in it.
#[tauri::command]
pub async fn keep_merged_task(app: AppHandle, task_id: String) -> Result<()> {
    let id = task_id.clone();
    super::blocking(app.clone(), move |state| {
        state.config.task(&id)?;
        remember(state, &id, |l| l.keep = true);
        Ok(())
    })
    .await?;
    show(&app, &task_id, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::auto_finish::tests::row;
    use crate::commands::projects::ensure_store;
    use crate::commands::repos::tests::{add_task, commit, setup, state};
    use std::path::Path;

    fn agent(activity: Activity, since: Timestamp) -> PaneInfo {
        PaneInfo {
            id: "p".into(),
            task_id: "t".into(),
            checkout_id: None,
            kind: PaneKind::Agent,
            title: "Claude Code".into(),
            agent_id: Some("claude".into()),
            cwd: "/w".into(),
            running: true,
            exit_code: None,
            started_at: since,
            last_output_at: since,
            notice: None,
            stuck: None,
            activity,
            activity_since: since,
            topic: None,
            acp: false,
            loop_said: None,
            hand_back: None,
            held: false,
            spared: None,
        }
    }

    #[test]
    fn one_open_pull_request_or_one_repository_unread_is_not_merged() {
        let unread = CheckoutPr { error: Some("502".into()), pr: None, ..row("open", false) };
        assert_eq!(read(&[row("closed", true)]), Read::Merged);
        assert_eq!(read(&[row("closed", true), row("closed", false)]), Read::Merged, "one was given up on");
        assert_eq!(read(&[row("closed", true), row("open", false)]), Read::Open);
        assert_eq!(read(&[row("closed", true), unread]), Read::Unknown);
        assert_eq!(read(&[row("closed", false)]), Read::Nothing);
        assert_eq!(read(&[]), Read::Nothing);
    }

    #[test]
    fn an_agent_that_held_a_task_up_must_be_still_a_while_before_it_is_finished() {
        let now = Timestamp::now();
        let just = now - SignedDuration::from_mins(5);
        let long = now - SignedDuration::from_mins(31);
        assert!(at_work(&[agent(Activity::Working, long)]).is_some());
        assert!(at_work(&[agent(Activity::Asking, long)]).is_some());
        assert!(at_work(&[agent(Activity::Idle, just)]).is_none());
        assert!(just_stopped(&[agent(Activity::Idle, just)], now).is_some());
        assert!(just_stopped(&[agent(Activity::Idle, long)], now).is_none());
        let shell = [PaneInfo { kind: PaneKind::Shell, ..agent(Activity::Working, just) }];
        assert!(at_work(&shell).is_none() && just_stopped(&shell, now).is_none());
    }

    #[test]
    fn each_reason_is_said_once_and_an_agent_at_work_only_the_first_time() {
        let said = Landing { open_seen: true, waited: true, said: Some("one".into()), ..Default::default() };
        assert!(!is_news(&said, MergedState::Held, "one"));
        assert!(is_news(&said, MergedState::Held, "two"));
        assert!(!is_news(&said, MergedState::Busy, "Codex is still working in it."));
        assert!(is_news(&Landing::default(), MergedState::Busy, "Codex is still working in it."));
    }

    /// DT-22437: a commit made after the pull request merged kept the task,
    /// and nothing said so.
    #[test]
    fn work_the_merged_pull_request_lacks_is_named() {
        let (root, mut cfg) = setup();
        add_task(&mut cfg, &root, "T-1");
        let state = state(&root, cfg);
        let store = ensure_store(&state, "api").unwrap();
        let c = state.config.checkouts_of("T-1")[0].clone();
        let dir = Path::new(&c.path);
        git::add_worktree(&store, dir, "T-1", "main").unwrap();
        commit(dir, "merged.txt");
        let head = git::run_for_tests(dir, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
        let mut now = row("closed", true);
        now.checkout_id = c.id.clone();
        if let Some(pr) = now.pr.as_mut() {
            pr.head_sha = head;
        }
        assert!(leftovers(&state, "T-1", &[now.clone()]).is_empty());

        commit(dir, "after.txt");
        now.changed = 1;
        let left = leftovers(&state, "T-1", &[now.clone()]);
        assert_eq!(left.len(), 1, "{left:?}");
        assert!(left[0].starts_with("api has 1 commit its merged pull request lacks: "), "{left:?}");
        assert!(left[0].contains("after.txt") && !left[0].contains("merged.txt"), "{left:?}");

        std::fs::write(dir.join("stray.txt"), "x").unwrap();
        let left = leftovers(&state, "T-1", &[now]);
        assert_eq!(left[0], "api has 1 uncommitted change.");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_task_seen_open_is_remembered_across_a_restart_and_opening_another_undoes_keep() {
        let (root, mut cfg) = setup();
        add_task(&mut cfg, &root, "T-1");
        cfg.landings.insert("gone".into(), Landing { keep: true, ..Default::default() });
        let state = state(&root, cfg);
        assert!(!landing(&state, "T-1").open_seen);

        remember(&state, "T-1", |l| l.keep = true);
        assert!(state.config.with(|c| !c.landings.contains_key("gone")), "a deleted task is forgotten");
        opened(&state, "T-1");

        let raw = state.config.with(|c| serde_json::to_string(c).unwrap());
        let again: crate::config::AppConfig = serde_json::from_str(&raw).unwrap();
        assert_eq!(again.landings["T-1"], Landing { open_seen: true, ..Default::default() });
        std::fs::remove_dir_all(&root).ok();
    }
}
