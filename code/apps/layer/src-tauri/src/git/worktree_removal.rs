//! Removing a worktree, and the folder git no longer lists.

use std::path::Path;

use super::{run, status};
use crate::error::{Error, Result};

/// Stop the fsmonitor daemon watching `dir`, if one is. With `core.fsmonitor`
/// on in the user's config, every worktree git has run in has one, and
/// deleting the folder does not stop it: each finished task left a daemon
/// behind for as long as the Mac ran. None there, or no fsmonitor, is fine.
pub(super) fn stop_watching(dir: &Path) {
    let _ = run(dir, &["fsmonitor--daemon", "stop"]);
}

pub fn remove_worktree(repo: &Path, path: &str, force: bool) -> Result<()> {
    // git's own "is it clean" check honours `status.showUntrackedFiles=no`,
    // and with that set it removed a worktree holding new files the agent had
    // not committed — silently, without --force.
    let mut args = vec!["-c", "status.showUntrackedFiles=normal", "worktree", "remove"];
    // A worktree with submodules is always refused without --force, however
    // clean. Our own status counts a submodule's changes, so when it finds
    // none, forcing takes nothing that git would have kept.
    let clean_with_submodules = !force
        && Path::new(path).join(".gitmodules").is_file()
        && status(Path::new(path)).is_ok_and(|s| s.dirty_files == 0);
    if force || clean_with_submodules {
        args.push("--force");
    }
    args.push(path);
    stop_watching(Path::new(path));
    match run(repo, &args) {
        Ok(_) => {}
        // The folder is there but the repository no longer lists it (its
        // admin entry was pruned, or the repo was re-made). git answers
        // "is not a working tree" even to --force, so Force delete in the
        // dialog could never finish. With force, the leftover folder goes.
        Err(Error::Git(m)) if force && m.contains("is not a working tree") => remove_orphaned_folder(path)?,
        Err(e) => return Err(e),
    }
    let _ = run(repo, &["worktree", "prune"]);
    Ok(())
}

/// Delete a folder that was a linked worktree whose repository forgot it. Only
/// a folder whose `.git` is a link file (or absent) goes: a real `.git`
/// directory is a clone someone made, and stays.
fn remove_orphaned_folder(path: &str) -> Result<()> {
    let dir = Path::new(path);
    let meta = std::fs::symlink_metadata(dir).map_err(|e| Error::Git(format!("{path}: {e}")))?;
    if !meta.is_dir() || dir.join(".git").is_dir() {
        return Err(Error::Git(format!("{path} is not a linked worktree, so it was left alone")));
    }
    std::fs::remove_dir_all(dir).map_err(|e| Error::Git(format!("could not delete {path}: {e}")))
}
