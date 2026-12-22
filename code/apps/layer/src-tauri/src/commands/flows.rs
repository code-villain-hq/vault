//! Flows as the Flows view and the agents' tools see them (§33): each one
//! measured against git on read (FLOW-3). All blocking: measuring runs git.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;

use serde::Serialize;
use tauri::AppHandle;

use crate::config::{AppConfig, Project};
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

/// Each repository's default-branch tip, by repo key, read once per list.
type Tips = HashMap<String, Option<String>>;

/// The tips of every repository these flows name, read side by side.
fn tips_of(projects: &[Project], flows: &[Flow]) -> Tips {
    let keys: BTreeSet<&str> =
        flows.iter().flat_map(|f| f.services.iter().filter_map(|s| s.repo_key.as_deref())).collect();
    std::thread::scope(|scope| {
        let reads: Vec<_> = keys
            .into_iter()
            .map(|key| {
                scope.spawn(move || {
                    let tip =
                        project_of_key(projects, key).and_then(|p| git::default_tip(&p.repo(), &p.default_branch));
                    (key.to_string(), tip)
                })
            })
            .collect();
        reads.into_iter().filter_map(|r| r.join().ok()).collect()
    })
}

/// Which files changed between two commits never changes, so it is worked
/// out once for the app's life. Every open of the Flows view ran each diff
/// again, one after another: six flows were 90 git runs, seconds at launch
/// while the agents came back, and the view stood empty.
static DIFFS: LazyLock<parking_lot::Mutex<HashMap<DiffKey, Vec<String>>>> = LazyLock::new(Default::default);

/// A repository, two commits and the files between them.
type DiffKey = (PathBuf, String, String, Vec<String>);

fn changed_between(repo: PathBuf, since: &str, now: &str, files: Vec<String>) -> Option<Vec<String>> {
    let key = (repo, since.to_string(), now.to_string(), files);
    if let Some(known) = DIFFS.lock().get(&key) {
        return Some(known.clone());
    }
    let changed = git::changed_between(&key.0, since, now, &key.3).ok()?;
    DIFFS.lock().insert(key, changed.clone());
    Some(changed)
}

/// FLOW-3: one diff per service whose repository moved since the flow was
/// drawn, over the files its steps name.
pub(crate) fn measured(projects: &[Project], flow: Flow) -> MeasuredFlow {
    let tips = tips_of(projects, std::slice::from_ref(&flow));
    measured_against(projects, &tips, flow)
}

fn measured_against(projects: &[Project], tips: &Tips, flow: Flow) -> MeasuredFlow {
    let mut stale = BTreeSet::new();
    for (si, service) in flow.services.iter().enumerate() {
        let (Some(key), Some(since)) = (&service.repo_key, &service.commit) else { continue };
        let files: Vec<String> = flow.steps.iter().filter(|s| s.service == si).filter_map(|s| s.file.clone()).collect();
        if files.is_empty() {
            continue;
        }
        let Some(project) = project_of_key(projects, key) else { continue };
        let Some(Some(now)) = tips.get(key) else { continue };
        if now == since {
            continue;
        }
        let Some(changed) = changed_between(project.repo(), since, now, files) else { continue };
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
    let flows = state.flows.all();
    let tips = tips_of(&projects, &flows);
    // Side by side: each flow's diffs are its own git runs.
    std::thread::scope(|scope| {
        let measuring: Vec<_> = flows
            .into_iter()
            .map(|f| {
                let (projects, tips) = (&projects, &tips);
                let unmeasured = MeasuredFlow { flow: f.clone(), stale: Vec::new(), links: Vec::new() };
                (scope.spawn(move || measured_against(projects, tips, f)), unmeasured)
            })
            .collect();
        measuring.into_iter().map(|(m, unmeasured)| m.join().unwrap_or(unmeasured)).collect()
    })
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

/// Deleting a flow closes its chat and takes its room (FLOW-12, FLOW-13).
#[tauri::command]
pub async fn flow_delete(app: AppHandle, id: String) -> Result<()> {
    super::blocking(app, move |state| {
        let flow = state.flows.delete(&id)?;
        let Some(room) = flow.chat.filter(|r| crate::flows::is_chat_room(r)) else { return Ok(()) };
        // One chat can have drawn several flows: the others keep it.
        if state.flows.all().iter().any(|f| f.chat.as_deref() == Some(room.as_str())) {
            return Ok(());
        }
        let dir = super::panes::chat_dir(state)?.join(room);
        for pane in panes_in(state, &dir) {
            let _ = super::panes::close_pane_inner(state, &pane.id);
        }
        // One not opened since the launch has no pane to close (PANE-7).
        state.config.update(|c| forget_room(c, &dir))?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    })
    .await
}

/// Forgets the saved panes of a chat room that is being removed.
fn forget_room(c: &mut AppConfig, dir: &std::path::Path) {
    let cwd = dir.to_string_lossy();
    let gone: Vec<String> =
        c.saved_panes.iter().filter(|p| p.cwd.as_deref() == Some(cwd.as_ref())).map(|p| p.id.clone()).collect();
    for id in gone {
        super::item_details::forget_saved_pane(c, &id, true);
    }
}

/// The chat panes in a room, running or not.
fn panes_in(state: &AppState, dir: &std::path::Path) -> Vec<crate::pty::PaneInfo> {
    let cwd = dir.to_string_lossy();
    state.ptys.list(Some(super::CHAT_TASK_ID)).into_iter().filter(|p| p.cwd == cwd).collect()
}

/// Asks in a flow's own chat (FLOW-13): typed into it while it runs, else
/// a new chat in its room with the question. With no flow, `question` is
/// a new flow, empty until the new chat's `draw_flow` draws it (FLOW-9).
#[tauri::command]
pub async fn flow_chat(
    app: AppHandle,
    id: Option<String>,
    agent_id: String,
    prompt: Option<String>,
    question: Option<String>,
) -> Result<crate::pty::PaneInfo> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        let room = match &id {
            Some(id) => {
                let flow = state.flows.get(id)?;
                match flow.chat.filter(|r| crate::flows::is_chat_room(r)) {
                    Some(room) => room,
                    None => state.flows.give_chat(id, &crate::flows::new_chat_room())?.chat.unwrap_or_default(),
                }
            }
            None => {
                let room = crate::flows::new_chat_room();
                // The flow shows in the list at once, as asked, and the
                // chat's draw_flow fills it in (FLOW-9).
                if let Some(q) = question.as_deref() {
                    state.flows.start(q, &room)?;
                }
                room
            }
        };
        let dir = super::panes::chat_room(state, &room)?;
        if let Some(pane) = panes_in(state, &dir).into_iter().find(|p| p.running) {
            if let Some(text) = prompt.as_deref().filter(|t| !t.trim().is_empty()) {
                let typed =
                    if pane.acp { text.to_string() } else { super::panes::typeable(Some(&dir), "ask.md", text)? };
                state.ptys.submit(&pane.id, &typed)?;
            }
            return Ok(pane);
        }
        super::panes::open_chat(&handle, state, agent_id, prompt, Some(dir), super::panes::Resume::No, false)
    })
    .await
}

/// The flow a chat draws becomes that chat's (FLOW-13), one from the Chat
/// tab included, which is then beside its flow and no longer listed.
pub(crate) fn give_caller_chat(state: &AppState, flow: &str, caller_room: Option<&str>) {
    if let Some(room) = room_name(caller_room) {
        let _ = state.flows.give_chat(flow, &room);
    }
}

/// A calling chat's room, from its folder: none for a task's pane, the
/// Henchman or a routine.
pub(crate) fn room_name(cwd: Option<&str>) -> Option<String> {
    let dir = std::path::Path::new(cwd?);
    if dir.parent()?.file_name()? != "_chat" {
        return None;
    }
    let name = dir.file_name()?.to_str()?;
    crate::flows::is_chat_room(name).then(|| name.to_string())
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
            to: None,
            via: None,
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
            map: false,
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

    #[test]
    fn a_chat_that_draws_a_flow_is_that_flows_chat() {
        assert_eq!(room_name(Some("/w/_chat/ab12cd34")).as_deref(), Some("ab12cd34"));
        assert_eq!(room_name(Some("/w/_chat/flow-aaaaaaaa")).as_deref(), Some("flow-aaaaaaaa"));
        for other in ["/w/_chat/henchman", "/w/_chat/routines", "/w/task/ab12cd34"] {
            assert_eq!(room_name(Some(other)), None, "{other}");
        }
    }

    #[test]
    fn deleting_a_flow_forgets_its_unopened_chat_and_no_other() {
        let mut c = AppConfig::default();
        for (id, cwd) in [("1", "/w/_chat/flow-aaaaaaaa"), ("2", "/w/_chat/flow-bbbbbbbb")] {
            let saved = serde_json::json!({
                "id": id, "task_id": "chat", "kind": "agent", "cwd": cwd, "waiting": true,
            });
            c.saved_panes.push(serde_json::from_value(saved).expect("a saved pane"));
        }
        forget_room(&mut c, Path::new("/w/_chat/flow-aaaaaaaa"));
        let left: Vec<&str> = c.saved_panes.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(left, ["2"]);
    }
}
