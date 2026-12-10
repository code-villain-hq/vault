//! A task's repositories, whatever kind of task it is.
//!
//! Only a ticket's task has checkouts (TASK-22). An epic names its
//! repositories (`Task.repos`, EPIC-1) and is read in the user's clones:
//! each epic used to cut a worktree of every repository for its spec, on a
//! branch nothing ever pushed, and those worktrees fell hundreds of commits
//! behind, held stray edits nobody could place, and were taken for work.

use std::path::{Path, PathBuf};

use crate::config::{AppConfig, Checkout, Project, Task};

use super::AppState;

/// One repository of a task, and what names it in a step file.
pub(crate) struct Repo {
    /// The ticket's worktree; none for an epic.
    pub checkout: Option<Checkout>,
    pub project: Project,
    pub folder: String,
    /// Where its code is read: the checkout, or, for an epic, the user's
    /// clone, which is only ever read.
    pub path: PathBuf,
}

pub(crate) fn repositories(state: &AppState, task: &Task) -> Vec<Repo> {
    state.config.with(|c| of(c, task))
}

/// `repositories`, from a config already read.
pub(crate) fn of(cfg: &AppConfig, task: &Task) -> Vec<Repo> {
    if task.epic {
        let mut taken: Vec<String> = Vec::new();
        return task
            .repos
            .iter()
            .filter_map(|id| cfg.projects.iter().find(|p| &p.id == id).cloned())
            .map(|project| {
                let folder = super::tasks::checkout_path(Path::new(""), &project, &taken).to_string_lossy().to_string();
                taken.push(folder.clone());
                Repo { checkout: None, path: PathBuf::from(&project.path), project, folder }
            })
            .collect();
    }
    cfg.checkouts
        .iter()
        .filter(|c| c.task_id == task.id)
        .filter_map(|checkout| {
            let project = cfg.projects.iter().find(|p| p.id == checkout.project_id)?.clone();
            let folder = Path::new(&checkout.path).file_name()?.to_string_lossy().to_string();
            Some(Repo { path: PathBuf::from(&checkout.path), checkout: Some(checkout.clone()), project, folder })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::spec_world::world;

    #[test]
    fn an_epics_repositories_are_read_in_the_users_clones_and_have_no_checkout() {
        let (root, state, mut task) = world(&["api", "web"]);
        let ids: Vec<String> = state.config.checkouts_of(&task.id).iter().map(|c| c.project_id.clone()).collect();
        state.config.update(|c| c.checkouts.retain(|ch| ch.task_id != task.id)).unwrap();
        task.epic = true;
        task.repos = ids;

        let repos = repositories(&state, &task);

        assert_eq!(repos.iter().map(|r| r.folder.as_str()).collect::<Vec<_>>(), ["api", "web"]);
        assert!(repos.iter().all(|r| r.checkout.is_none()));
        for r in &repos {
            assert_eq!(r.path, PathBuf::from(&r.project.path), "the clone, not a worktree");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_tickets_repositories_are_its_checkouts() {
        let (root, state, task) = world(&["api", "web"]);

        let repos = repositories(&state, &task);

        assert_eq!(repos.len(), 2);
        assert!(repos.iter().all(|r| r.checkout.as_ref().is_some_and(|c| Path::new(&c.path) == r.path)));
        std::fs::remove_dir_all(&root).ok();
    }
}
