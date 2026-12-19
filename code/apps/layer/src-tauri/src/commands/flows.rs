//! Flows as the Flows view and the agents' tools see them (§33): each one
//! measured against git on read (FLOW-3). All blocking: measuring runs git.

use std::collections::BTreeSet;

use serde::Serialize;
use tauri::AppHandle;

use crate::config::Project;
use crate::error::Result;
use crate::flows::Flow;
use crate::git;

use super::AppState;

/// A flow, and which of its steps may be out of date.
#[derive(Debug, Clone, Serialize)]
pub struct MeasuredFlow {
    #[serde(flatten)]
    pub flow: Flow,
    /// Steps whose file changed on the default branch since it was drawn.
    pub stale: Vec<usize>,
    /// Each step's line on its host, when that is GitHub (FLOW-7).
    pub links: Vec<Option<String>>,
}

fn project_of_key(projects: &[Project], key: &str) -> Option<Project> {
    projects.iter().find(|p| super::repo_key(p) == key).cloned()
}

/// `https://github.com/org/api/blob/<commit>/<file>#L<line>`: GitHub's and
/// GitHub Enterprise's spelling. Other hosts spell it otherwise, so none.
fn link(key: &str, commit: Option<&str>, file: &str, line: Option<u32>) -> Option<String> {
    let host = key.split('/').next()?;
    if !host.contains("github") || key.starts_with('/') || key.split('/').count() < 3 {
        return None;
    }
    let at = commit.unwrap_or("HEAD");
    let anchor = line.map(|l| format!("#L{l}")).unwrap_or_default();
    Some(format!("https://{key}/blob/{at}/{file}{anchor}"))
}

/// FLOW-3: one diff per service whose repository moved since the flow was
/// drawn, over the files its steps name.
pub(crate) fn measured(projects: &[Project], flow: Flow) -> MeasuredFlow {
    let mut stale = BTreeSet::new();
    for (si, service) in flow.services.iter().enumerate() {
        let (Some(key), Some(since)) = (&service.repo_key, &service.commit) else { continue };
        let files: Vec<String> = flow.steps.iter().filter(|s| s.service == si).filter_map(|s| s.file.clone()).collect();
        if files.is_empty() {
            continue;
        }
        let Some(project) = project_of_key(projects, key) else { continue };
        let Some(now) = git::default_tip(&project.repo(), &project.default_branch) else { continue };
        if &now == since {
            continue;
        }
        let Ok(changed) = git::changed_between(&project.repo(), since, &now, &files) else { continue };
        for (i, s) in flow.steps.iter().enumerate() {
            if s.service == si && s.file.as_ref().is_some_and(|f| changed.contains(f)) {
                stale.insert(i);
            }
        }
    }
    let links = flow
        .steps
        .iter()
        .map(|s| {
            let service = flow.services.get(s.service)?;
            link(service.repo_key.as_deref()?, service.commit.as_deref(), s.file.as_deref()?, s.line)
        })
        .collect();
    MeasuredFlow { flow, stale: stale.into_iter().collect(), links }
}

pub(crate) fn measured_all(state: &AppState) -> Vec<MeasuredFlow> {
    let projects = state.config.read().projects;
    state.flows.all().into_iter().map(|f| measured(&projects, f)).collect()
}

pub(crate) fn measured_one(state: &AppState, id: &str) -> Result<MeasuredFlow> {
    let projects = state.config.read().projects;
    Ok(measured(&projects, state.flows.get(id)?))
}

/// Every flow, newest first, each measured (FLOW-4).
#[tauri::command]
pub async fn flows_list(app: AppHandle) -> Result<Vec<MeasuredFlow>> {
    super::blocking(app, |state| Ok(measured_all(state))).await
}

#[tauri::command]
pub async fn flow_delete(app: AppHandle, id: String) -> Result<()> {
    super::blocking(app, move |state| state.flows.delete(&id).map(|_| ())).await
}

/// A note on a step, written by hand (FLOW-8).
#[tauri::command]
pub async fn flow_note_add(app: AppHandle, id: String, step: usize, text: String) -> Result<MeasuredFlow> {
    super::blocking(app, move |state| {
        state.flows.note(&id, step, &text, "you")?;
        measured_one(state, &id)
    })
    .await
}

#[tauri::command]
pub async fn flow_note_delete(app: AppHandle, id: String, note: String) -> Result<MeasuredFlow> {
    super::blocking(app, move |state| {
        state.flows.unnote(&id, &note)?;
        measured_one(state, &id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::AppConfig;
    use crate::flows::{Drawing, Service, Step};

    fn git(dir: &Path, args: &[&str]) -> String {
        crate::git::run_for_tests(dir, args).expect("git")
    }

    fn push_change(clone: &Path, file: &str) {
        std::fs::write(clone.join(file), uuid::Uuid::new_v4().to_string()).expect("written");
        git(clone, &["add", "-A"]);
        git(clone, &["commit", "-qm", "change"]);
        git(clone, &["push", "-q", "origin", "main"]);
    }

    #[test]
    fn a_step_whose_file_changed_since_the_flow_was_drawn_is_marked() {
        let root = std::env::temp_dir().join(format!("vl-flows-cmd-{}", uuid::Uuid::new_v4()));
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).expect("dir");
        git(&remote, &["init", "-q", "-b", "main", "--bare"]);
        let clone = root.join("api");
        git(&root, &["clone", "-q", remote.to_str().expect("utf-8"), clone.to_str().expect("utf-8")]);
        git(&clone, &["config", "user.email", "test@villain.local"]);
        git(&clone, &["config", "user.name", "Test"]);
        std::fs::write(clone.join("auth.ts"), "a").expect("written");
        std::fs::write(clone.join("page.ts"), "a").expect("written");
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "-qm", "init"]);
        git(&clone, &["push", "-q", "-u", "origin", "main"]);
        let mut cfg = AppConfig::default();
        cfg.projects.push(Project {
            id: "p1".into(),
            name: "api".into(),
            path: clone.to_string_lossy().to_string(),
            default_branch: "main".into(),
            group: None,
            store: None,
            update_by: None,
            check: None,
            check_approved: None,
            spec_folder: None,
            spec_toolset: None,
            spec_commit: Default::default(),
            remote: None,
            repository_id: None,
            signals: Vec::new(),
        });
        let state = super::super::repos::tests::state(&root, cfg);
        let project = state.config.read().projects[0].clone();

        let step = |file: &str| Step {
            service: 0,
            title: file.into(),
            what: "w".into(),
            data: vec![],
            file: Some(file.into()),
            line: None,
            routes: vec![],
            ms: None,
            branch: None,
            end: None,
        };
        let drawing = Drawing {
            title: "Sign-in".into(),
            question: String::new(),
            services: vec![Service {
                name: "API".into(),
                kind: "service".into(),
                repo: Some("api".into()),
                repo_key: Some(super::super::repo_key(&project)),
                commit: git::default_tip(&project.repo(), "main"),
            }],
            steps: vec![step("page.ts"), step("auth.ts")],
            routes: vec![],
            source: "you".into(),
        };
        let flow = state.flows.draw(drawing, None).expect("drawn");
        assert!(measured_one(&state, &flow.id).expect("measured").stale.is_empty());

        push_change(&clone, "auth.ts");
        assert_eq!(measured_one(&state, &flow.id).expect("measured").stale, vec![1]);
    }

    #[test]
    fn a_step_links_to_its_line_on_github_at_the_commit_it_was_drawn_from() {
        assert_eq!(
            link("github.com/acme/api", Some("abc"), "src/auth.ts", Some(12)).as_deref(),
            Some("https://github.com/acme/api/blob/abc/src/auth.ts#L12")
        );
        assert_eq!(link("git.example.eu/acme/api", Some("abc"), "a.rs", None), None, "not GitHub");
        assert_eq!(link("/Users/me/api", None, "a.rs", None), None, "a path on disk");
    }
}
