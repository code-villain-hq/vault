//! A review after any push from a task's folder (REVW-12). Layer's own Push
//! and Open PRs start one directly; an agent's `git push` in its terminal
//! went unseen, and its pull request kept the review of the commit before.
//! Every push moves the branch's remote-tracking ref in the app's copy of
//! the repository and logs it there (`git::last_push`), so following the
//! copies' reflogs sees every push, whoever made it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use notify::{EventKind, RecursiveMode, Watcher};
use tauri::{AppHandle, Manager};

use crate::git;

use super::AppState;

/// Follow the reflogs of every copy under the task folders' `.repos`, from
/// start to quit. A copy made later lands in the same folder, so it is
/// followed too; a task folder moved in Settings is followed from the next
/// start.
pub fn spawn_push_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let root = app.state::<AppState>().config.worktree_root().join(".repos");
        // FSEvents reports real paths: compare with the real one.
        let root = match std::fs::create_dir_all(&root).and_then(|_| root.canonicalize()) {
            Ok(r) => r,
            Err(e) => return eprintln!("villain-layer: pushes from agents won't start reviews: {e}"),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = notify::recommended_watcher(move |e| drop(tx.send(e)));
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => return eprintln!("villain-layer: pushes from agents won't start reviews: {e}"),
        };
        if let Err(e) = watcher.watch(&root, RecursiveMode::Recursive) {
            return eprintln!("villain-layer: pushes from agents won't start reviews: {e}");
        }
        // The last push acted on, per copy and branch: git writes a reflog
        // line in more than one step, and each step is an event.
        let mut done: HashMap<(PathBuf, String), String> = HashMap::new();
        for event in rx.into_iter().flatten() {
            if matches!(event.kind, EventKind::Access(_)) {
                continue;
            }
            for (git_dir, branch) in event.paths.iter().filter_map(|p| pushed_ref(p)) {
                let Some(sha) = git::last_push(&git_dir, &branch) else { continue };
                if done.get(&(git_dir.clone(), branch.clone())) == Some(&sha) {
                    continue;
                }
                done.insert((git_dir.clone(), branch.clone()), sha);
                for task_id in tasks_on(&app.state::<AppState>(), &git_dir, &branch) {
                    super::review_pr::after_push_later(&app, &task_id);
                }
            }
        }
    });
}

/// The copy and branch a changed reflog file is for:
/// `<copy>/logs/refs/remotes/origin/<branch>`.
fn pushed_ref(path: &Path) -> Option<(PathBuf, String)> {
    let text = path.to_str()?;
    let (git_dir, branch) = text.split_once("/logs/refs/remotes/origin/")?;
    if branch.is_empty() || branch.ends_with(".lock") {
        return None;
    }
    Some((PathBuf::from(git_dir), branch.to_string()))
}

/// The tasks on `branch` with a folder in the copy at `git_dir`.
fn tasks_on(state: &AppState, git_dir: &Path, branch: &str) -> Vec<String> {
    let (tasks, checkouts) = state.config.with(|c| {
        let tasks: Vec<String> = c.tasks.iter().filter(|t| t.branch == branch).map(|t| t.id.clone()).collect();
        (tasks, c.checkouts.clone())
    });
    let mut out: Vec<String> = checkouts
        .into_iter()
        .filter(|c| tasks.contains(&c.task_id) && git::owner(Path::new(&c.path)).is_some_and(|o| o == git_dir))
        .map(|c| c.task_id)
        .collect();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reflog_file_names_its_copy_and_branch() {
        assert_eq!(
            pushed_ref(Path::new("/w/.repos/api.git/logs/refs/remotes/origin/DT-22830")),
            Some((PathBuf::from("/w/.repos/api.git"), "DT-22830".into()))
        );
        assert_eq!(
            pushed_ref(Path::new("/w/.repos/api.git/logs/refs/remotes/origin/michael/fix-cart")),
            Some((PathBuf::from("/w/.repos/api.git"), "michael/fix-cart".into()))
        );
        assert_eq!(pushed_ref(Path::new("/w/.repos/api.git/logs/refs/heads/DT-22830")), None);
        assert_eq!(pushed_ref(Path::new("/w/.repos/api.git/objects/ab/cdef")), None);
    }
}
