//! Rebase onto origin (REPO-10): the one fix for a clone's default branch
//! that Sync cannot bring level, asked for from its row in Repos.

use std::path::Path;

use tauri::AppHandle;

use crate::config::Project;
use crate::error::{Error, Result};
use crate::git::{self, Rebased};

use super::projects::ensure_store;
use super::repos::{plural, Synced};
use super::AppState;

/// Rebase a repo's default branch in the user's clone onto origin's
/// (REPO-10), after fetching, so its own commits sit on what the team has.
/// Off the command thread: a fetch over the network, then git.
#[tauri::command]
pub async fn rebase_repo(app: AppHandle, project_id: String) -> Result<Synced> {
    super::blocking(app, move |state| {
        let project = state
            .config
            .read()
            .projects
            .into_iter()
            .find(|p| p.id == project_id)
            .ok_or_else(|| Error::NotFound(format!("project {project_id}")))?;
        let (ok, detail) = match rebase(state, &project) {
            Ok(d) => (true, d),
            Err(e) => (false, e.to_string()),
        };
        Ok(Synced { project_id: project.id.clone(), repo: project.name.clone(), ok, detail })
    })
    .await
}

fn rebase(state: &AppState, project: &Project) -> Result<String> {
    let store = ensure_store(state, &project.id)?;
    git::fetch_store(&store)?;
    let clone = Path::new(&project.path);
    if !git::is_store_of(&store, clone) {
        return Err(Error::Other(format!(
            "{} is not the repository the app fetches for, so it was left alone.",
            project.path
        )));
    }
    let branch = &project.default_branch;
    Ok(match git::rebase_onto_origin(clone, &store, branch)? {
        Rebased::Done { own, brought } => format!(
            "Rebased. {branch} has origin's {brought} commit{} and its own {own} on top, ready to push.",
            plural(brought),
        ),
        Rebased::NothingOwn => format!("{branch} has no commits of its own: Sync brings it level."),
        Rebased::Busy => {
            format!("{branch} is checked out with uncommitted changes. Commit or stash them, then rebase.")
        }
        Rebased::Conflict(files) => {
            format!("Not rebased: your commits conflict with origin's in {}. {branch} is as it was.", files.join(", "))
        }
        Rebased::NoBranch => format!("The clone has no {branch} of its own."),
    })
}
