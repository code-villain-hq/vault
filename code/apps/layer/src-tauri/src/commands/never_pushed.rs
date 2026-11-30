//! Tasks whose branch is never pushed: an epic (EPIC-1), and a review left
//! from an earlier version (`pr_task::not_a_review`).

use crate::config::Task;
use crate::error::{Error, Result};
use crate::{git, shellenv};

/// Refuse what would publish `task`'s branch: Layer's own Push and Open
/// pull request, for the window and for agents' tools alike.
pub(crate) fn refuse(task: &Task, what: &str) -> Result<()> {
    super::pr_task::not_a_review(task, what)?;
    if task.epic {
        return Err(Error::Other(format!(
            "{} is an epic; its branch is never {what}. Its sub-tasks do the work, each in a task of its own.",
            task.name
        )));
    }
    Ok(())
}

/// What an agent started in `task` adds to its environment: for an epic,
/// git configuration under which every push it makes fails, saying why
/// (`git::refusing_pushes`). Telling its chat was not enough.
pub(crate) fn agent_env(task: &Task) -> Vec<(String, String)> {
    if !task.epic {
        return Vec::new();
    }
    let name = task.issue_key.as_deref().unwrap_or(&task.name);
    let why = format!("{name} is an epic - its sub-tasks do the work");
    git::refusing_pushes(&why, shellenv::user_env().get("GIT_CONFIG_COUNT").map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(epic: bool) -> Task {
        serde_json::from_value(serde_json::json!({
            "id": "t1", "name": "ACME-7 Checkout revamp", "root": "/w/ACME-7", "branch": "ACME-7",
            "created_at": "2026-11-30T10:00:00Z", "issue_key": "ACME-7", "epic": epic
        }))
        .unwrap()
    }

    #[test]
    fn an_epic_is_never_pushed_by_layer_or_by_its_agents() {
        let err = refuse(&task(true), "pushed").unwrap_err().to_string();
        assert!(err.contains("ACME-7 Checkout revamp is an epic; its branch is never pushed"), "{err}");
        let env = agent_env(&task(true));
        assert!(env.iter().any(|(_, v)| v.starts_with("ACME-7 is an epic - its sub-tasks do the work")), "{env:?}");
    }

    #[test]
    fn any_other_task_pushes_as_before() {
        assert!(refuse(&task(false), "pushed").is_ok());
        assert!(agent_env(&task(false)).is_empty());
    }
}
