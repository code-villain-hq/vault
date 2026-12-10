//! What an older Layer left that "only a ticket's task has checkouts"
//! (TASK-22) no longer allows, put right once at launch.
//!
//! Epics used to cut a worktree of every repository, on a branch nothing
//! pushed; they fell hundreds of commits behind and were taken for work.
//! And a task deleted while its folder was already gone could leave its
//! checkout record behind, which then showed up as a repository of nothing.

use std::collections::HashSet;
use std::path::Path;

use crate::config::{AppConfig, Checkout};
use crate::git;

use super::AppState;

/// What the config says needs tidying, before git is asked anything.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Records of checkouts whose task is gone and whose folder is too.
    pub forget: Vec<String>,
    /// Each epic that has checkouts, and the repositories they make it.
    pub epics: Vec<(String, Vec<String>)>,
    /// An epic's checkouts, each removed if it holds nothing of its own.
    pub epic_checkouts: Vec<Checkout>,
}

pub(crate) fn plan(cfg: &AppConfig, exists: impl Fn(&str) -> bool) -> Plan {
    let tasks: HashSet<&str> = cfg.tasks.iter().map(|t| t.id.as_str()).collect();
    let forget =
        cfg.checkouts.iter().filter(|c| !tasks.contains(c.task_id.as_str()) && !exists(&c.path)).map(|c| c.id.clone());
    let mut epics = Vec::new();
    let mut epic_checkouts = Vec::new();
    for epic in cfg.tasks.iter().filter(|t| t.epic) {
        let mine: Vec<&Checkout> = cfg.checkouts.iter().filter(|c| c.task_id == epic.id).collect();
        if mine.is_empty() {
            continue;
        }
        let mut repos = epic.repos.clone();
        for c in &mine {
            if !repos.contains(&c.project_id) {
                repos.push(c.project_id.clone());
            }
        }
        epics.push((epic.id.clone(), repos));
        epic_checkouts.extend(mine.into_iter().cloned());
    }
    Plan { forget: forget.collect(), epics, epic_checkouts }
}

/// Tidies what `plan` finds. Returns, for the user, each epic worktree kept
/// because it holds work of its own, and how many records were forgotten.
pub(crate) fn run(state: &AppState) -> (Vec<String>, usize) {
    let plan = state.config.with(|c| plan(c, |p| Path::new(p).exists()));
    if plan.forget.is_empty() && plan.epics.is_empty() {
        return (Vec::new(), 0);
    }
    let mut gone: Vec<String> = plan.forget.clone();
    let mut kept = Vec::new();
    for c in &plan.epic_checkouts {
        match remove_if_empty(state, c) {
            Ok(None) => gone.push(c.id.clone()),
            Ok(Some(why)) => kept.push(format!("{}: {why}", c.path)),
            Err(e) => kept.push(format!("{}: {e}", c.path)),
        }
    }
    let forgotten = plan.forget.len();
    let projects: Vec<String> = state.config.with(|c| {
        c.checkouts.iter().filter(|ch| plan.forget.contains(&ch.id)).map(|ch| ch.project_id.clone()).collect()
    });
    let _ = state.config.update(|c| {
        c.checkouts.retain(|ch| !gone.contains(&ch.id));
        for (id, repos) in &plan.epics {
            if let Some(t) = c.tasks.iter_mut().find(|t| &t.id == id) {
                t.repos = repos.clone();
            }
        }
    });
    for id in projects {
        if let Ok(p) = state.config.project(&id) {
            let _ = git::prune_worktrees(&p.repo());
        }
    }
    for (id, _) in &plan.epics {
        if let Ok(task) = state.config.task(id) {
            let _ = super::task_context::write_task_context(state, &task);
        }
    }
    (kept, forgotten)
}

/// `run`, once at launch, with a message naming each worktree kept.
pub(crate) fn at_launch(app: &tauri::AppHandle, state: &AppState) {
    use crate::messages::{record_all, Kind, Level, New};
    let (kept, forgotten) = run(state);
    if forgotten > 0 {
        eprintln!("forgot {forgotten} checkout record(s) of deleted tasks");
    }
    if kept.is_empty() {
        return;
    }
    let one = kept.len() == 1;
    let title = if one {
        "An epic worktree was kept: it holds work of its own".to_string()
    } else {
        format!("{} epic worktrees were kept: they hold work of their own", kept.len())
    };
    let body = format!(
        "An epic has no worktrees now; its sub-tasks do. Move this work to the ticket it belongs to, then remove the worktree.\n\n{}",
        kept.join("\n")
    );
    record_all(app, vec![New { kind: Kind::Notice, level: Level::Info, title, body, target: None }]);
}

/// Removes an epic's worktree and its branch when it has no changes and no
/// commits of its own; otherwise says what it holds and leaves it.
fn remove_if_empty(state: &AppState, c: &Checkout) -> crate::error::Result<Option<String>> {
    let dir = Path::new(&c.path);
    if !dir.exists() {
        return Ok(None);
    }
    let status = git::status(dir)?;
    if status.dirty_files > 0 {
        return Ok(Some(format!(
            "{} uncommitted change{}",
            status.dirty_files,
            if status.dirty_files == 1 { "" } else { "s" }
        )));
    }
    let facts = git::branch_facts(dir, &status.branch, &c.base, c.base_commit.as_deref());
    if facts.commits > 0 {
        return Ok(Some(format!(
            "{} commit{} of its own on {}",
            facts.commits,
            if facts.commits == 1 { "" } else { "s" },
            status.branch
        )));
    }
    let project = state.config.project(&c.project_id)?;
    let repo = super::owner_of(&project, &c.path);
    git::remove_worktree(&repo, &c.path, false)?;
    // Nothing on it but its base's commits, so nothing is lost with it.
    if !status.branch.is_empty() && !status.branch.starts_with('(') {
        let _ = git::delete_branch(&repo, &status.branch);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::projects::ensure_store;
    use crate::commands::repos::tests::{add_task, commit, setup, state};

    /// An epic `E-1` with a worktree of `api` cut the way older versions did.
    fn epic_with_a_worktree() -> (std::path::PathBuf, AppState, Checkout) {
        let (root, mut cfg) = setup();
        add_task(&mut cfg, &root, "E-1");
        cfg.tasks[0].epic = true;
        let state = state(&root, cfg);
        let store = ensure_store(&state, "api").unwrap();
        let checkout = state.config.checkouts_of("E-1")[0].clone();
        git::add_worktree(&store, Path::new(&checkout.path), "E-1", "main").unwrap();
        (root, state, checkout)
    }

    #[test]
    fn an_epics_clean_worktree_is_removed_with_its_branch_and_becomes_its_repository() {
        let (root, state, checkout) = epic_with_a_worktree();

        let (kept, forgotten) = run(&state);

        assert!(kept.is_empty(), "{kept:?}");
        assert_eq!(forgotten, 0);
        assert!(state.config.checkouts_of("E-1").is_empty());
        assert_eq!(state.config.task("E-1").unwrap().repos, ["api"]);
        assert!(!Path::new(&checkout.path).exists());
        let store = ensure_store(&state, "api").unwrap();
        assert!(!git::branch_exists(&store, "E-1"), "its branch held nothing of its own");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_epic_worktree_with_work_in_it_is_kept_and_named() {
        let (root, state, checkout) = epic_with_a_worktree();
        std::fs::write(Path::new(&checkout.path).join("stray.txt"), "work").unwrap();

        let (kept, _) = run(&state);

        assert_eq!(kept.len(), 1);
        assert!(kept[0].contains(&checkout.path) && kept[0].contains("1 uncommitted change"), "{kept:?}");
        assert_eq!(state.config.checkouts_of("E-1").len(), 1);
        assert!(Path::new(&checkout.path).join("stray.txt").exists());
        assert_eq!(state.config.task("E-1").unwrap().repos, ["api"], "it is still its repository");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_epic_worktree_with_a_commit_of_its_own_is_kept() {
        let (root, state, checkout) = epic_with_a_worktree();
        commit(Path::new(&checkout.path), "work.txt");

        let (kept, _) = run(&state);

        assert!(kept.len() == 1 && kept[0].contains("1 commit of its own on E-1"), "{kept:?}");
        assert!(Path::new(&checkout.path).join("work.txt").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_orphan_record_is_forgotten_only_when_its_folder_is_gone_too() {
        let (root, mut cfg) = setup();
        add_task(&mut cfg, &root, "T-1");
        let mine = cfg.checkouts[0].clone();
        let mut gone = mine.clone();
        gone.id = "orphan".into();
        gone.task_id = "deleted".into();
        gone.path = root.join("gone").to_string_lossy().into_owned();
        let mut on_disk = gone.clone();
        on_disk.id = "orphan-on-disk".into();
        on_disk.path = root.to_string_lossy().into_owned();
        cfg.checkouts.extend([gone, on_disk]);
        let state = state(&root, cfg);

        let (_, forgotten) = run(&state);

        assert_eq!(forgotten, 1);
        let ids: Vec<String> = state.config.with(|c| c.checkouts.iter().map(|c| c.id.clone()).collect());
        assert_eq!(ids, [mine.id.clone(), "orphan-on-disk".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }
}
