//! Recheck default branch (REPO-11): ask origin which branch is its default
//! now, and save it, without the rest of a Sync.

use std::path::Path;

use tauri::AppHandle;

use crate::config::Project;
use crate::error::{Error, Result};
use crate::git;

use super::projects::ensure_store;
use super::repos::{canon, Synced};
use super::AppState;

/// Off the command thread: a fetch and a question to origin, over the network.
#[tauri::command]
pub async fn recheck_default_branch(app: AppHandle, project_id: String) -> Result<Synced> {
    super::blocking(app, move |state| {
        let project = state.config.project(&project_id)?;
        let (ok, detail) = match recheck(state, &project) {
            Ok(d) => (true, d),
            Err(e) => (false, e.to_string()),
        };
        Ok(Synced { project_id: project.id.clone(), repo: project.name.clone(), ok, detail })
    })
    .await
}

fn recheck(state: &AppState, project: &Project) -> Result<String> {
    let store = ensure_store(state, &project.id)?;
    let was = &project.default_branch;
    // A copy that fetches from the clone would only name the branch checked
    // out there, which is not a default anyone chose.
    let from_clone = git::origin_url(&store).is_some_and(|url| canon(&url) == canon(Path::new(&project.path)));
    if from_clone {
        return Err(Error::Other(format!("{} has no remote to ask, so its default branch stays {was}.", project.name)));
    }
    // First, or a branch origin made since the last fetch is not in the copy.
    git::fetch_store(&store)?;
    let now = git::origin_default(&store)
        .ok_or_else(|| Error::Other(format!("origin names no default branch, so it stays {was}.")))?;
    if now == *was {
        return Ok(format!("The default branch is still {was}."));
    }
    state.config.update(|c| {
        if let Some(p) = c.projects.iter_mut().find(|p| p.id == project.id) {
            p.default_branch = now.clone();
        }
    })?;
    Ok(format!("The default branch is {now} now, not {was}."))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::commands::repos::tests::{git, setup, state};

    #[test]
    fn a_recheck_takes_origins_new_default_and_leaves_the_clone_alone() {
        let (root, cfg) = setup();
        let clone = PathBuf::from(&cfg.projects[0].path);
        let state = state(&root, cfg);
        let project = state.config.project("api").unwrap();
        assert_eq!(recheck(&state, &project).unwrap(), "The default branch is still main.");

        git(&clone, &["push", "-q", "origin", "main:trunk"]);
        git(&root.join("remote.git"), &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
        let before = git(&clone, &["for-each-ref"]);
        let project = state.config.project("api").unwrap();
        assert_eq!(recheck(&state, &project).unwrap(), "The default branch is trunk now, not main.");
        assert_eq!(state.config.project("api").unwrap().default_branch, "trunk");
        assert_eq!(git(&clone, &["for-each-ref"]), before);
        std::fs::remove_dir_all(&root).ok();
    }
}
