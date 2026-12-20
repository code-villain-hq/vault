//! The person's yes for what an agent does outside this Mac (MCP-10).
//!
//! An agent that reads tickets, pull request comments and web pages can be
//! told what to do by their authors, and `confirm: true` is a word the agent
//! types itself. So the yes for a tool that changes Jira, GitHub or Slack, or
//! pushes, comes from the person: Layer asks, once per task and kind of
//! change, and the tool call waits for the answer.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use super::routine_limits::Standing;
use super::AppState;
use crate::error::{Error, Result};
use crate::pty::PaneInfo;

/// A kind of change, as the person is asked about it. Few and plain: each
/// one is a question they should be able to answer without reading a tool's
/// name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    PullRequests,
    Tickets,
    Slack,
    Finish,
}

impl Kind {
    /// What the person reads after "wants to".
    fn what(self) -> &'static str {
        match self {
            Kind::PullRequests => "push and open pull requests",
            Kind::Tickets => "file, comment on or move tickets in Jira or GitHub",
            Kind::Slack => "post to or delete from Slack",
            Kind::Finish => "finish this task: stop its agents, remove its worktrees and move its ticket",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Kind::PullRequests => "pull_requests",
            Kind::Tickets => "tickets",
            Kind::Slack => "slack",
            Kind::Finish => "finish",
        }
    }

    pub(crate) const ALL: [Kind; 4] = [Kind::PullRequests, Kind::Tickets, Kind::Slack, Kind::Finish];

    pub(crate) fn from_id(id: &str) -> Option<Kind> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }
}

/// Which kind a tool call is, if it is one the person answers for. Reads,
/// and what stays on this Mac, are not.
pub(crate) fn kind_of(tool: &str, args: &Value) -> Option<Kind> {
    match tool {
        "open_prs" => Some(Kind::PullRequests),
        // Listing the transitions only reads.
        "jira_transition" => {
            args.get("transition").and_then(Value::as_str).filter(|t| !t.is_empty()).map(|_| Kind::Tickets)
        }
        "jira_create_issue"
        | "jira_comment"
        | "jira_assign"
        | "github_create_issue"
        | "github_comment"
        | "github_close_issue"
        | "subtasks_file"
        | "subtask_start" => Some(Kind::Tickets),
        "slack_post" | "slack_delete" => Some(Kind::Slack),
        "slack_cleanup" => (!args.get("dry_run").and_then(Value::as_bool).unwrap_or(false)).then_some(Kind::Slack),
        "finish_task" => Some(Kind::Finish),
        _ => None,
    }
}

/// A question waiting for the person, as the window shows it.
#[derive(Clone, Debug, Serialize)]
pub struct Ask {
    pub id: u64,
    pub kind: String,
    /// Who: the agent's name.
    pub who: String,
    /// Where: the task, or the chat.
    pub place: String,
    /// What, after "wants to".
    pub what: String,
    /// The call itself, so a request can be told from what the agent said.
    pub detail: String,
    /// Allow answers for this one call only: nothing says whose task it is.
    pub once: bool,
    pub at: i64,
}

struct Pending {
    ask: Ask,
    scope: Option<String>,
    kind: Kind,
    answer: tokio::sync::watch::Sender<Option<bool>>,
}

#[derive(Default)]
struct Inner {
    /// What each task has been allowed, in memory only: a restart asks again.
    granted: HashMap<String, HashSet<Kind>>,
    pending: Vec<Pending>,
    next: u64,
}

#[derive(Default)]
pub struct Approvals {
    inner: Mutex<Inner>,
}

/// How a call stands, before anyone is asked.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Ask,
    Refuse(String),
}

/// How long the call waits on the person before it counts as a refusal.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);

static APPROVALS: LazyLock<Approvals> = LazyLock::new(Approvals::default);

pub fn approvals() -> &'static Approvals {
    &APPROVALS
}

impl Approvals {
    /// Whether a call passes, needs the person, or is refused outright.
    /// `scope` is the task (or chat) the verified calling pane belongs to;
    /// None is a caller no pane owns, which is asked every time.
    pub fn decide(&self, scope: Option<&str>, kind: Kind, tool: &str, standing: &Standing) -> Verdict {
        if matches!(standing, Standing::Routine { within_limits: true } | Standing::Order) {
            return Verdict::Pass;
        }
        if scope.is_some_and(|s| self.inner.lock().granted.get(s).is_some_and(|k| k.contains(&kind))) {
            return Verdict::Pass;
        }
        match standing {
            // A run nobody watches would hang on a question nobody sees.
            Standing::Routine { .. } => Verdict::Refuse(format!(
                "{tool} was refused: this is a run of a routine, which changes {} only within the limits \
                 its routine sets, and nobody is there to ask. Tell the user with routine_needs_you what \
                 you wanted to do and why.",
                short(kind)
            )),
            Standing::Person | Standing::Order => Verdict::Ask,
        }
    }

    /// Forget the tasks that are gone: finishing or removing a task drops
    /// what it was allowed. Checked when the next call comes, so no removal
    /// path has to remember it.
    pub fn prune(&self, live: impl Fn(&str) -> bool) {
        self.inner.lock().granted.retain(|scope, _| scope.starts_with("chat:") || live(scope));
    }

    /// The question for `kind` in `scope`, and the answer to wait on. The
    /// same question again from the same task waits on the one asked, so an
    /// agent's second pane, or a retry, is not a second dialog.
    fn ask(
        &self,
        scope: Option<&str>,
        kind: Kind,
        make: impl FnOnce(u64) -> Ask,
    ) -> (Ask, tokio::sync::watch::Receiver<Option<bool>>, bool) {
        let mut inner = self.inner.lock();
        if let Some(s) = scope {
            if let Some(p) = inner.pending.iter().find(|p| p.kind == kind && p.scope.as_deref() == Some(s)) {
                return (p.ask.clone(), p.answer.subscribe(), false);
            }
        }
        inner.next += 1;
        let ask = make(inner.next);
        let (answer, waiting) = tokio::sync::watch::channel(None);
        inner.pending.push(Pending { ask: ask.clone(), scope: scope.map(str::to_string), kind, answer });
        (ask, waiting, true)
    }

    /// The person's answer. Allowed, the kind is remembered for the task
    /// before the call hears, so the agent's next call passes. False when
    /// the question was gone already.
    pub fn answer(&self, id: u64, allow: bool) -> bool {
        let mut inner = self.inner.lock();
        let Some(at) = inner.pending.iter().position(|p| p.ask.id == id) else { return false };
        let asked = inner.pending.remove(at);
        if allow {
            if let Some(scope) = &asked.scope {
                inner.granted.entry(scope.clone()).or_default().insert(asked.kind);
            }
        }
        drop(inner);
        let _ = asked.answer.send(Some(allow));
        true
    }

    /// Allow `kinds` for the rest of the task, as the person's Allow does:
    /// the Henchman passing on a standing order (HEN-7). A question already
    /// waiting for one of them is answered with it.
    pub fn grant(&self, scope: &str, kinds: &[Kind]) {
        let mut inner = self.inner.lock();
        inner.granted.entry(scope.to_string()).or_default().extend(kinds.iter().copied());
        let (answered, kept) = std::mem::take(&mut inner.pending)
            .into_iter()
            .partition::<Vec<_>, _>(|p| p.scope.as_deref() == Some(scope) && kinds.contains(&p.kind));
        inner.pending = kept;
        drop(inner);
        for p in answered {
            let _ = p.answer.send(Some(true));
        }
    }

    /// A question nobody answered in time, taken back.
    fn withdraw(&self, id: u64) {
        self.inner.lock().pending.retain(|p| p.ask.id != id);
    }

    pub fn pending(&self) -> Vec<Ask> {
        self.inner.lock().pending.iter().map(|p| p.ask.clone()).collect()
    }
}

fn short(kind: Kind) -> &'static str {
    match kind {
        Kind::PullRequests => "pull requests",
        Kind::Tickets => "tickets",
        Kind::Slack => "Slack",
        Kind::Finish => "tasks",
    }
}

/// Where a pane's calls are remembered: its task, or for a chat its room,
/// which outlives the chat's panes.
pub(crate) fn scope_of(info: &PaneInfo) -> String {
    if info.task_id == super::CHAT_TASK_ID {
        format!("chat:{}", info.cwd)
    } else {
        info.task_id.clone()
    }
}

/// The tool's own words, cut: the first thing in it a person can check.
fn detail_of(tool: &str, args: &Value) -> String {
    let said = ["title", "key", "text", "task_id", "links", "summary", "sub_task", "sub_tasks"]
        .iter()
        .find_map(|k| args.get(*k).filter(|v| !v.is_null()))
        .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
        .unwrap_or_default();
    let said: String = said.chars().take(160).collect();
    if said.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}: {said}")
    }
}

/// Hold a gated call until the person has said yes, or refuse it. Passes at
/// once for a kind already allowed in the task, and for a routine's run
/// within its limits.
pub(crate) async fn gate(
    app: &AppHandle,
    kind: Kind,
    tool: &str,
    args: &Value,
    caller: Option<&str>,
    standing: &Standing,
) -> Result<()> {
    let state = app.state::<AppState>();
    let info = caller.and_then(|p| state.ptys.info(p).ok());
    let scope = info.as_ref().map(scope_of);
    let book = approvals();
    book.prune(|task| state.config.task(task).is_ok());
    match book.decide(scope.as_deref(), kind, tool, standing) {
        Verdict::Pass => return Ok(()),
        Verdict::Refuse(why) => return Err(Error::Other(why)),
        Verdict::Ask => {}
    }

    let who = match &info {
        None => "A program outside Layer".to_string(),
        Some(i) => i.agent_id.as_deref().and_then(crate::agents::find).map_or("An agent", |a| a.name).to_string(),
    };
    let place = match &info {
        Some(i) if i.task_id == super::CHAT_TASK_ID => "a chat".to_string(),
        Some(i) => state
            .config
            .task(&i.task_id)
            .map_or_else(|_| "a task".to_string(), |t| t.issue_key.clone().filter(|k| !k.is_empty()).unwrap_or(t.name)),
        None => "no task".to_string(),
    };
    let (ask, mut answer, new) = book.ask(scope.as_deref(), kind, |id| Ask {
        id,
        kind: kind.id().into(),
        who,
        place,
        what: kind.what().into(),
        detail: detail_of(tool, args),
        once: scope.is_none(),
        at: code_villain_time::Timestamp::now().as_millisecond(),
    });
    if new {
        let _ = app.emit("approvals:changed", book.pending());
        tell_user(app, &state, &ask, info.as_ref());
    }

    let said = tokio::time::timeout(ANSWER_WAIT, answer.wait_for(Option::is_some)).await;
    let said = said.ok().and_then(|r| r.ok().and_then(|a| *a));
    if said.is_none() && new {
        book.withdraw(ask.id);
    }
    if new {
        state.slack_bot.settle_ask(ask.id, said);
    }
    let _ = app.emit("approvals:changed", book.pending());
    match said {
        Some(true) => Ok(()),
        Some(false) => Err(Error::Other(format!(
            "{tool} was refused: the person declined to let you {}. Nothing was changed. Do not try \
             another way round it; say what you wanted to do and why, and let them decide.",
            kind.what()
        ))),
        None => Err(Error::Other(format!(
            "{tool} was refused: the person did not answer within ten minutes. Nothing was changed. \
             Tell them what you wanted to do, and carry on with something else."
        ))),
    }
}

/// The question goes to the message center, and to a banner while the
/// window is away: the agent is waiting on the person, like one at a prompt.
fn tell_user(app: &AppHandle, state: &AppState, a: &Ask, info: Option<&PaneInfo>) {
    let target =
        info.filter(|i| i.task_id != super::CHAT_TASK_ID).map(|i| crate::target::Target::task(&i.task_id).to_string());
    let title = if a.once {
        format!("{} wants to {}", a.who, a.what)
    } else {
        format!("{} in {} wants to {}", a.who, a.place, a.what)
    };
    crate::messages::record_all(
        app,
        vec![crate::messages::New {
            kind: crate::messages::Kind::Agent,
            level: crate::messages::Level::Info,
            title: title.clone(),
            body: a.detail.clone(),
            target: target.clone(),
        }],
    );
    let away = !app.get_webview_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false);
    if away {
        // The person may be nowhere near the Mac (BOT-19).
        state.slack_bot.ask_owner(a.clone());
    }
    if away && state.config.read().ui.notify_waiting_agents {
        let _ = super::banner(app, title, a.detail.clone(), target.unwrap_or_default());
    }
}

/// What agents are waiting to do, for a window that opened late.
#[tauri::command]
pub fn approvals_list() -> Vec<Ask> {
    approvals().pending()
}

/// The person's answer to an agent's question (MCP-10). The call waiting on
/// it hears at once.
#[tauri::command]
pub fn approvals_answer(app: AppHandle, id: u64, allow: bool) -> Result<()> {
    if !approvals().answer(id, allow) {
        return Err(Error::NotFound("that question was already answered".into()));
    }
    let _ = app.emit("approvals:changed", approvals().pending());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn person() -> Standing {
        Standing::Person
    }

    fn asked(book: &Approvals, scope: Option<&str>, kind: Kind) -> (u64, tokio::sync::watch::Receiver<Option<bool>>) {
        let (ask, rx, _) = book.ask(scope, kind, |id| Ask {
            id,
            kind: kind.id().into(),
            who: "Claude Code".into(),
            place: "ACME-1".into(),
            what: kind.what().into(),
            detail: String::new(),
            once: scope.is_none(),
            at: 0,
        });
        (ask.id, rx)
    }

    #[test]
    fn only_what_changes_shared_state_is_a_kind() {
        assert_eq!(kind_of("open_prs", &json!({})), Some(Kind::PullRequests));
        assert_eq!(kind_of("slack_post", &json!({})), Some(Kind::Slack));
        assert_eq!(kind_of("jira_comment", &json!({})), Some(Kind::Tickets));
        assert_eq!(kind_of("jira_assign", &json!({ "key": "A-1", "assignee": "" })), Some(Kind::Tickets));
        assert_eq!(kind_of("finish_task", &json!({})), Some(Kind::Finish));
        assert_eq!(kind_of("jira_transition", &json!({ "key": "A-1" })), None);
        assert_eq!(kind_of("jira_transition", &json!({ "transition": "Done" })), Some(Kind::Tickets));
        assert_eq!(kind_of("slack_cleanup", &json!({ "dry_run": true })), None);
        assert_eq!(kind_of("slack_cleanup", &json!({})), Some(Kind::Slack));
        for local in ["list_tasks", "jira_search", "spec_write", "remember", "start_work", "create_task"] {
            assert_eq!(kind_of(local, &json!({})), None, "{local} stays on this Mac");
        }
    }

    #[test]
    fn a_kind_the_task_was_allowed_passes_and_another_kind_asks() {
        let book = Approvals::default();
        let (id, _rx) = asked(&book, Some("t1"), Kind::PullRequests);
        assert_eq!(book.decide(Some("t1"), Kind::PullRequests, "open_prs", &person()), Verdict::Ask);
        assert!(book.answer(id, true));
        assert_eq!(book.decide(Some("t1"), Kind::PullRequests, "open_prs", &person()), Verdict::Pass);
        assert_eq!(book.decide(Some("t1"), Kind::Slack, "slack_post", &person()), Verdict::Ask);
        assert_eq!(book.decide(Some("t2"), Kind::PullRequests, "open_prs", &person()), Verdict::Ask);
    }

    #[test]
    fn a_denial_refuses_the_call_and_the_next_one_asks_again() {
        let book = Approvals::default();
        let (id, rx) = asked(&book, Some("t1"), Kind::Slack);
        assert!(book.answer(id, false));
        assert_eq!(*rx.borrow(), Some(false));
        assert_eq!(book.decide(Some("t1"), Kind::Slack, "slack_post", &person()), Verdict::Ask);
        assert!(!book.answer(id, true), "a question is answered once");
    }

    #[test]
    fn a_caller_no_pane_owns_is_asked_every_time_and_never_remembered() {
        let book = Approvals::default();
        let (id, rx) = asked(&book, None, Kind::Tickets);
        assert!(book.answer(id, true));
        assert_eq!(*rx.borrow(), Some(true));
        assert_eq!(book.decide(None, Kind::Tickets, "jira_comment", &person()), Verdict::Ask);
        let (_, _a) = asked(&book, None, Kind::Tickets);
        let (_, _b) = asked(&book, None, Kind::Tickets);
        assert_eq!(book.pending().len(), 2, "two such calls are two questions");
    }

    #[test]
    fn the_same_question_from_one_task_is_asked_once() {
        let book = Approvals::default();
        let (first, _a) = asked(&book, Some("t1"), Kind::Tickets);
        let (second, _b) = asked(&book, Some("t1"), Kind::Tickets);
        assert_eq!(first, second);
        assert_eq!(book.pending().len(), 1);
    }

    #[test]
    fn finishing_a_task_drops_what_it_was_allowed() {
        let book = Approvals::default();
        let (id, _rx) = asked(&book, Some("t1"), Kind::Finish);
        book.answer(id, true);
        let (id, _rx2) = asked(&book, Some("chat:/room"), Kind::Slack);
        book.answer(id, true);
        book.prune(|task| task != "t1");
        assert_eq!(book.decide(Some("t1"), Kind::Finish, "finish_task", &person()), Verdict::Ask);
        assert_eq!(book.decide(Some("chat:/room"), Kind::Slack, "slack_post", &person()), Verdict::Pass);
    }

    #[test]
    fn a_routine_run_never_waits_for_a_question() {
        let book = Approvals::default();
        let out = |within| {
            book.decide(Some("t1"), Kind::Tickets, "jira_comment", &Standing::Routine { within_limits: within })
        };
        assert_eq!(out(true), Verdict::Pass, "its own limits are its yes");
        let Verdict::Refuse(why) = out(false) else { panic!("a routine run must be refused, not asked") };
        assert!(why.contains("routine_needs_you"), "{why}");
        let (id, _rx) = asked(&book, Some("t1"), Kind::Tickets);
        book.answer(id, true);
        assert_eq!(out(false), Verdict::Pass, "what the person allowed in the task still holds");
        assert!(book.pending().is_empty());
    }

    #[test]
    fn a_standing_order_passes_and_what_it_carries_is_allowed_for_the_task() {
        let book = Approvals::default();
        assert_eq!(book.decide(Some("chat:/room"), Kind::Slack, "slack_post", &Standing::Order), Verdict::Pass);
        let (_, rx) = asked(&book, Some("t1"), Kind::PullRequests);
        book.grant("t1", &[Kind::PullRequests, Kind::Tickets]);
        assert_eq!(*rx.borrow(), Some(true), "the agent waiting on it goes on");
        assert!(book.pending().is_empty());
        assert_eq!(book.decide(Some("t1"), Kind::Tickets, "jira_comment", &person()), Verdict::Pass);
        assert_eq!(book.decide(Some("t1"), Kind::Slack, "slack_post", &person()), Verdict::Ask);
        assert_eq!(book.decide(Some("t2"), Kind::Tickets, "jira_comment", &person()), Verdict::Ask);
    }

    #[test]
    fn the_question_says_what_the_call_is() {
        assert_eq!(detail_of("open_prs", &json!({ "task_id": "t1", "title": "Fix login" })), "open_prs: Fix login");
        assert_eq!(detail_of("slack_cleanup", &json!({})), "slack_cleanup");
        assert_eq!(
            detail_of("subtasks_file", &json!({ "sub_tasks": ["DT-22125", "DT-22114"] })),
            r#"subtasks_file: ["DT-22125","DT-22114"]"#,
            "the person sees which sub-tasks, not every one in the plan"
        );
        assert!(detail_of("slack_post", &json!({ "text": "x".repeat(500) })).len() < 200);
    }
}
