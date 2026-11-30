//! Pushes from this Mac, as git records them. Every `git push` from a
//! worktree, Layer's own Push or an agent's in its terminal, moves the
//! branch's `refs/remotes/origin/<branch>` and logs it as "update by push";
//! a fetch logs "fetch: …" instead. Read from the file, as git writes it:
//! the watcher that reads it runs on every change.

use std::path::{Path, PathBuf};

/// The folder of `git_dir` whose files change when one of its branches is
/// pushed or fetched: one reflog file per branch, under its name.
fn push_log_dir(git_dir: &Path) -> PathBuf {
    git_dir.join("logs").join("refs").join("remotes").join("origin")
}

/// The commit `branch` was last pushed at, when its last update was a push.
/// None when it was a fetch (someone else's push), or nothing was logged.
pub fn last_push(git_dir: &Path, branch: &str) -> Option<String> {
    if branch.is_empty() || branch.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    let text = std::fs::read_to_string(push_log_dir(git_dir).join(branch)).ok()?;
    // "<old> <new> <who> <when> <zone>\t<message>"
    let (head, message) = text.lines().rev().find(|l| !l.trim().is_empty())?.split_once('\t')?;
    if !message.starts_with("update by push") {
        return None;
    }
    head.split(' ').nth(1).filter(|sha| sha.len() >= 40).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::super::run;
    use super::*;

    fn sandbox() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vl-pushes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn clone(root: &Path, remote: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        run(root, &["clone", "-q", remote.to_str().unwrap(), dir.to_str().unwrap()]).unwrap();
        run(&dir, &["config", "user.email", "me@work.example"]).unwrap();
        run(&dir, &["config", "user.name", "Me"]).unwrap();
        dir
    }

    fn commit_and_push(dir: &Path, text: &str) -> String {
        std::fs::write(dir.join("a.txt"), text).unwrap();
        run(dir, &["add", "-A"]).unwrap();
        run(dir, &["commit", "-qm", text]).unwrap();
        run(dir, &["push", "-q", "origin", "HEAD:task"]).unwrap();
        run(dir, &["rev-parse", "HEAD"]).unwrap().trim().to_string()
    }

    #[test]
    fn a_push_from_a_terminal_is_found_and_a_fetch_of_someone_elses_is_not() {
        let root = sandbox();
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        run(&remote, &["init", "-q", "-b", "main", "--bare"]).unwrap();
        let mine = clone(&root, &remote, "mine");
        let git_dir = mine.join(".git");
        assert_eq!(last_push(&git_dir, "task"), None);

        let pushed = commit_and_push(&mine, "one\n");
        assert_eq!(last_push(&git_dir, "task"), Some(pushed));

        let theirs = clone(&root, &remote, "theirs");
        run(&theirs, &["fetch", "-q", "origin", "task"]).unwrap();
        run(&theirs, &["checkout", "-q", "-b", "task", "origin/task"]).unwrap();
        commit_and_push(&theirs, "two\n");
        run(&mine, &["fetch", "-q", "origin"]).unwrap();
        assert_eq!(last_push(&git_dir, "task"), None, "a fetch is not a push from here");

        // A task's folder is a worktree: its pushes are logged in the
        // repository it belongs to.
        let wt = root.join("wt");
        run(&mine, &["worktree", "add", "-q", "-b", "task", wt.to_str().unwrap(), "origin/task"]).unwrap();
        let from_worktree = commit_and_push(&wt, "three\n");
        assert_eq!(last_push(&git_dir, "task"), Some(from_worktree));

        assert_eq!(last_push(&git_dir, "../task"), None);
        std::fs::remove_dir_all(&root).ok();
    }
}
