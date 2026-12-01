//! What a running review is doing (REVW-20): its steps with their times, the
//! reviewer's last few reads and searches under the step that made them,
//! and each finding as its verifier answers. Kept in memory while the review
//! runs and never saved: the record is what stays.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};

use super::review::{changed, now_ms, Check, Tier};

/// The reviewer's actions kept per step, newest first.
const ACTIONS_KEPT: usize = 5;

/// A review in progress, for the tab and the PR status.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Progress {
    /// The step that started last, for the PR status and the tab's count.
    pub stage: String,
    pub done: u32,
    pub total: u32,
    pub started_ms: i64,
    pub steps: Vec<Step>,
    /// The findings being checked, highest tier first.
    pub checks: Vec<Checking>,
}

/// One step of a review. Not started yet while `started_ms` is none.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub name: String,
    pub started_ms: Option<i64>,
    pub finished_ms: Option<i64>,
    /// What it came to, once finished: "4 findings", "failed".
    pub note: String,
    pub actions: Vec<Action>,
}

/// One read or search the reviewer made: "Read" `src/api.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Action {
    pub verb: String,
    pub what: String,
}

/// A finding while its verifier works; `check` is none until it answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checking {
    pub tier: Tier,
    pub title: String,
    pub check: Option<Check>,
}

static RUNNING: LazyLock<parking_lot::Mutex<HashMap<String, Progress>>> = LazyLock::new(Default::default);

pub(crate) fn progress_of(task_id: &str) -> Option<Progress> {
    RUNNING.lock().get(task_id).cloned()
}

/// The tasks pushed to while their review ran. Open PRs pushed a commit and
/// started its review; the agent force-pushed the branch back 17 seconds
/// later, found that review running, and nothing reviewed the new head:
/// the PR kept the old review's finding and a pending status for 25
/// minutes. Such a push is kept here for the review's end (REVW-12).
static PUSHED: LazyLock<parking_lot::Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Mark a review running; false when one already is. `pushed`: this is for
/// a push, and if one is running, its end says so (`end`). Under the same
/// lock as `end`, so a push is never lost between the two.
pub(crate) fn begin(task_id: &str, started_ms: i64, pushed: bool) -> bool {
    let mut running = RUNNING.lock();
    if running.contains_key(task_id) {
        if pushed {
            PUSHED.lock().insert(task_id.to_string());
        }
        return false;
    }
    let p = Progress { stage: "Starting".into(), done: 0, total: 0, started_ms, steps: Vec::new(), checks: Vec::new() };
    running.insert(task_id.to_string(), p);
    true
}

/// The review of `task_id` ended; true when a push came while it ran, so
/// what it reviewed may no longer be the branch.
pub(crate) fn end(task_id: &str) -> bool {
    let mut running = RUNNING.lock();
    running.remove(task_id);
    PUSHED.lock().remove(task_id)
}

/// What a run says as it goes. Every method does nothing by default, so a
/// test's run reports to `Quiet`.
pub(crate) trait Report: Sync {
    /// The steps this run will take, in order.
    fn plan(&self, _steps: Vec<String>) {}
    fn start(&self, _step: &str) {}
    fn end(&self, _step: &str, _note: &str) {}
    fn action(&self, _step: &str, _action: Action) {}
    /// The findings about to be checked, in the order they are checked.
    fn checks(&self, _list: Vec<Checking>) {}
    /// The `n`th finding of `checks` was answered.
    fn checked(&self, _n: usize, _check: Check) {}
}

#[cfg(test)]
pub(crate) struct Quiet;
#[cfg(test)]
impl Report for Quiet {}

/// What a running review is of, which says the events it sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of {
    Task,
    /// Someone else's pull request (REV-15), by its key.
    Pull,
}

/// A real run's reports: into `RUNNING`, then to the window as
/// `review:progress`. A new step also re-reads the review (`review:changed`),
/// which carries it to the pull requests' status. Someone else's pull
/// request has `their-review:progress` and `their-review:changed`.
pub(crate) struct Live<'a> {
    pub app: &'a AppHandle,
    pub id: &'a str,
    pub of: Of,
}

impl Live<'_> {
    fn with(&self, f: impl FnOnce(&mut Progress)) {
        let snapshot = {
            let mut running = RUNNING.lock();
            let Some(p) = running.get_mut(self.id) else { return };
            f(p);
            p.clone()
        };
        // Each name spelled out, so the guard can match it to its listener.
        let _ = match self.of {
            Of::Task => self.app.emit("review:progress", (self.id, snapshot)),
            Of::Pull => self.app.emit("their-review:progress", (self.id, snapshot)),
        };
    }
}

impl Report for Live<'_> {
    fn plan(&self, steps: Vec<String>) {
        self.with(|p| plan(p, steps));
    }

    fn start(&self, name: &str) {
        self.with(|p| start(p, name, now_ms()));
        match self.of {
            Of::Task => {
                changed(self.app, self.id);
                super::review_pr::publish_later(self.app, self.id);
            }
            Of::Pull => {
                let _ = self.app.emit("their-review:changed", self.id);
            }
        }
    }

    fn end(&self, name: &str, note: &str) {
        self.with(|p| finish(p, name, note, now_ms()));
    }

    fn action(&self, name: &str, action: Action) {
        self.with(|p| act(p, name, action));
    }

    fn checks(&self, list: Vec<Checking>) {
        self.with(|p| {
            p.total = list.len() as u32;
            p.done = 0;
            p.checks = list;
        });
    }

    fn checked(&self, n: usize, check: Check) {
        self.with(|p| answer(p, n, check));
    }
}

fn step(name: String) -> Step {
    Step { name, started_ms: None, finished_ms: None, note: String::new(), actions: Vec::new() }
}

/// The steps a run will take, after any it took before it knew them (a
/// pull request is fetched first).
fn plan(p: &mut Progress, steps: Vec<String>) {
    let mut before: Vec<Step> =
        p.steps.drain(..).filter(|s| s.started_ms.is_some() && !steps.contains(&s.name)).collect();
    before.extend(steps.into_iter().map(step));
    p.steps = before;
}

fn start(p: &mut Progress, name: &str, at: i64) {
    if !p.steps.iter().any(|s| s.name == name) {
        p.steps.push(step(name.to_string()));
    }
    if let Some(s) = p.steps.iter_mut().find(|s| s.name == name) {
        s.started_ms = Some(at);
    }
    p.stage = name.to_string();
    p.done = 0;
    p.total = 0;
}

fn finish(p: &mut Progress, name: &str, note: &str, at: i64) {
    if let Some(s) = p.steps.iter_mut().find(|s| s.name == name) {
        s.finished_ms = Some(at);
        s.note = note.to_string();
        // What it read is only worth seeing while it reads.
        s.actions.clear();
    }
}

fn act(p: &mut Progress, name: &str, action: Action) {
    if let Some(s) = p.steps.iter_mut().find(|s| s.name == name) {
        s.actions.insert(0, action);
        s.actions.truncate(ACTIONS_KEPT);
    }
}

fn answer(p: &mut Progress, n: usize, check: Check) {
    if let Some(c) = p.checks.get_mut(n) {
        c.check = Some(check);
    }
    p.done = p.checks.iter().filter(|c| c.check.is_some()).count() as u32;
}

/// A tool call of the reviewer's as an action, with paths relative to the
/// copy it reads in. Claude Code reports the folder's real path, which on a
/// Mac may be `/private/var/…` for a `/var/…` it was started in.
pub(crate) fn action_of(tool: &str, input: &Value, cwd: &Path) -> Action {
    let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let real = std::fs::canonicalize(cwd).ok();
    let local = |path: &str| {
        let p = Path::new(path);
        [Some(cwd), real.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|base| p.strip_prefix(base).ok())
            .map(|rest| rest.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string())
    };
    let within = |path: &str| {
        let rest = local(path);
        if rest.is_empty() {
            String::new()
        } else {
            format!(" in {rest}/")
        }
    };
    let (verb, what) = match tool {
        "Read" => ("Read", local(text("file_path"))),
        "Grep" => ("Searched", format!("\"{}\"{}", text("pattern"), within(text("path")))),
        "Glob" => ("Listed", format!("{}{}", text("pattern"), within(text("path")))),
        other => (other, String::new()),
    };
    Action { verb: verb.to_string(), what }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn running() -> Progress {
        Progress {
            stage: String::new(),
            done: 0,
            total: 0,
            started_ms: 0,
            steps: vec![step("Reviewing api".into()), step("Checking findings".into())],
            checks: Vec::new(),
        }
    }

    #[test]
    fn a_step_keeps_the_last_five_actions_newest_first_until_it_ends() {
        let mut p = running();
        start(&mut p, "Reviewing api", 10);
        for i in 0..7 {
            act(&mut p, "Reviewing api", Action { verb: "Read".into(), what: format!("f{i}.ts") });
        }

        let whats: Vec<&str> = p.steps[0].actions.iter().map(|a| a.what.as_str()).collect();
        assert_eq!(whats, ["f6.ts", "f5.ts", "f4.ts", "f3.ts", "f2.ts"]);
        assert_eq!(p.stage, "Reviewing api");

        finish(&mut p, "Reviewing api", "4 findings", 70);
        assert_eq!(p.steps[0].finished_ms, Some(70));
        assert_eq!(p.steps[0].note, "4 findings");
        assert!(p.steps[0].actions.is_empty());
    }

    #[test]
    fn a_plan_keeps_the_steps_taken_before_it() {
        let mut p = running();
        p.steps.clear();
        start(&mut p, "Fetching the pull request", 5);
        finish(&mut p, "Fetching the pull request", "", 9);
        plan(&mut p, vec!["Copying the pull request".into(), "Checking findings".into()]);

        let names: Vec<&str> = p.steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Fetching the pull request", "Copying the pull request", "Checking findings"]);
        assert_eq!(p.steps[0].finished_ms, Some(9));
    }

    #[test]
    fn checking_counts_the_findings_answered_whatever_their_order() {
        let mut p = running();
        start(&mut p, "Checking findings", 10);
        let one = |title: &str| Checking { tier: Tier::MustFix, title: title.into(), check: None };
        p.checks = vec![one("A"), one("B"), one("C")];
        p.total = 3;

        answer(&mut p, 2, Check::Rejected);
        answer(&mut p, 0, Check::Confirmed);

        assert_eq!((p.done, p.total), (2, 3));
        assert_eq!(p.checks[1].check, None);
    }

    #[test]
    fn a_tool_call_reads_as_an_action_relative_to_the_copy() {
        let cwd = Path::new("/tmp/review/api");

        let read = action_of("Read", &json!({ "file_path": "/tmp/review/api/src/session.ts" }), cwd);
        let grep = action_of("Grep", &json!({ "pattern": "expires", "path": "/tmp/review/api/src" }), cwd);
        let glob = action_of("Glob", &json!({ "pattern": "**/*.ts", "path": "/tmp/review/api" }), cwd);

        assert_eq!(read, Action { verb: "Read".into(), what: "src/session.ts".into() });
        assert_eq!(grep, Action { verb: "Searched".into(), what: "\"expires\" in src/".into() });
        assert_eq!(glob, Action { verb: "Listed".into(), what: "**/*.ts".into() });
    }

    #[test]
    fn a_push_while_a_review_runs_is_kept_for_its_end() {
        let task = "task-pushed-during-review";
        assert!(begin(task, 0, true), "nothing runs: the push's review starts");
        assert!(!begin(task, 0, true), "one runs: the push waits for it");
        assert!(end(task), "its end says a push came");
        assert!(begin(task, 0, true));
        assert!(!end(task), "and says it once");
    }

    #[test]
    fn only_a_push_is_kept_for_a_running_reviews_end() {
        let task = "task-asked-during-review";
        assert!(begin(task, 0, false));
        assert!(!begin(task, 0, false), "Review or request_review while one runs");
        assert!(!end(task), "is answered at once, not kept");
    }
}
