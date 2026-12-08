//! The Henchman's standing orders, and the tasks and chats it leaves alone
//! (HEN-7, HEN-8): kept in the config, changed by its tools on the user's
//! word and removed from the lair. Each change is told to the window as
//! `henchman:orders`.

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use crate::config::{AppConfig, StandingOrder};
use crate::error::{Error, Result};
use crate::pty::PaneInfo;

use super::approvals::Kind;
use super::henchman::is_caller;
use super::panes::CHAT_TASK_ID;
use super::AppState;

/// More than this is a list nobody reads, the Henchman included: each one
/// goes into every message it is sent.
const MAX_ORDERS: usize = 40;
/// An order is a sentence or two, not a document.
const MAX_ORDER: usize = 500;

/// What the lair shows of them.
#[derive(Debug, Clone, Serialize)]
pub struct Orders {
    pub orders: Vec<StandingOrder>,
    pub left_alone: Vec<LeftAlone>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LeftAlone {
    /// The task's id, or the chat's room.
    pub key: String,
    /// Its ticket key or name; the chat's name.
    pub name: String,
}

#[tauri::command]
pub fn henchman_orders(state: State<AppState>) -> Orders {
    orders(&state)
}

/// One the user writes in the lair, rather than tells the Henchman.
#[tauri::command]
pub async fn henchman_order_add(app: AppHandle, text: String) -> Result<Orders> {
    // Off the command thread: saving writes and syncs the whole config file.
    let handle = app.clone();
    super::blocking(app, move |state| {
        add(&handle, state, &text)?;
        Ok(orders(state))
    })
    .await
}

#[tauri::command]
pub async fn henchman_order_remove(app: AppHandle, id: String) -> Result<Orders> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        remove(&handle, state, &id)?;
        Ok(orders(state))
    })
    .await
}

/// Leave a task or chat alone, or hand it back (HEN-8). By the key the
/// lair lists, so a chat that is closed can be handed back too.
#[tauri::command]
pub async fn henchman_leave_alone(app: AppHandle, key: String, alone: bool) -> Result<Orders> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        state.config.update(|c| set_alone(c, &key, alone))?;
        changed(&handle);
        Ok(orders(state))
    })
    .await
}

pub(crate) fn orders(state: &AppState) -> Orders {
    let panes = state.ptys.list(Some(CHAT_TASK_ID));
    state.config.with(|c| Orders {
        orders: c.henchman.orders.clone(),
        left_alone: c
            .henchman
            .left_alone
            .iter()
            .map(|k| LeftAlone { key: k.clone(), name: name_of(c, &panes, k) })
            .collect(),
    })
}

/// What a pane is left alone by: its task, or for a chat its room, which
/// outlives the pane across restarts.
pub(crate) fn key_of(p: &PaneInfo) -> &str {
    if p.task_id == CHAT_TASK_ID {
        &p.cwd
    } else {
        &p.task_id
    }
}

/// The tasks an epic's running chat drives (EPIC-11): the epic and each of
/// its sub-tasks. The Henchman leaves them alone while it runs (HEN-8): the
/// chat brings their questions to the user, and the Henchman answering them
/// first took the user's calls away from the chat they were steering.
pub(crate) fn driven_by_epic_chats(tasks: &[crate::config::Task], panes: &[&PaneInfo]) -> Vec<String> {
    let chatting: std::collections::HashSet<&str> = panes
        .iter()
        .filter(|p| p.running && p.kind == crate::pty::PaneKind::Agent)
        .map(|p| p.task_id.as_str())
        .collect();
    tasks
        .iter()
        .filter(|t| {
            (t.epic && chatting.contains(t.id.as_str()))
                || t.sub_task.as_ref().is_some_and(|s| chatting.contains(s.epic.as_str()) && is_epic(tasks, &s.epic))
        })
        .map(|t| t.id.clone())
        .collect()
}

fn is_epic(tasks: &[crate::config::Task], id: &str) -> bool {
    tasks.iter().any(|t| t.id == id && t.epic)
}

pub(crate) fn add(app: &AppHandle, state: &AppState, text: &str) -> Result<StandingOrder> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Other("an order needs words".into()));
    }
    if text.chars().count() > MAX_ORDER {
        return Err(Error::Other(format!("an order is at most {MAX_ORDER} characters: say it shorter")));
    }
    let order = StandingOrder { id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(), text: text.into() };
    let kept = order.clone();
    state.config.update(|c| push(c, kept))??;
    changed(app);
    Ok(order)
}

pub(crate) fn remove(app: &AppHandle, state: &AppState, id: &str) -> Result<()> {
    let found = state.config.update(|c| {
        let before = c.henchman.orders.len();
        c.henchman.orders.retain(|o| o.id != id);
        c.henchman.orders.len() != before
    })?;
    if !found {
        return Err(Error::NotFound(format!("standing order {id}")));
    }
    changed(app);
    Ok(())
}

/// Leave the task or chat a pane belongs to alone, or hand it back.
pub(crate) fn leave_pane_alone(app: &AppHandle, state: &AppState, pane: &PaneInfo, alone: bool) -> Result<()> {
    let key = key_of(pane).to_string();
    state.config.update(|c| set_alone(c, &key, alone))?;
    changed(app);
    Ok(())
}

/// Whether a gated call (MCP-10) is the Henchman's own, carrying out the
/// standing order it names in `order`: then the order is the user's yes.
/// An order the user didn't keep is refused, not asked about.
pub(crate) fn on_order(state: &AppState, caller: Option<&str>, args: &Value) -> Result<bool> {
    let Some(id) = args.get("order").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    if !is_caller(state, caller) {
        return Ok(false);
    }
    state.config.with(|c| kept(c, id))?;
    Ok(true)
}

/// The kinds of change a message from the Henchman lets the agent it tells
/// make without the user being asked (MCP-10): those `allow` names, on the
/// standing order `order` names (HEN-7). None when it carries no order.
fn carried(state: &AppState, args: &Value) -> Result<Option<Vec<Kind>>> {
    let order = args.get("order").and_then(Value::as_str).filter(|id| !id.is_empty());
    let allow: Vec<&str> = args
        .get("allow")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    state.config.with(|c| allowed(c, order, &allow))
}

/// Allow for `scope` what a message carries, if it carries an order.
pub(crate) fn pass_on(state: &AppState, args: &Value, scope: impl FnOnce() -> Result<String>) -> Result<()> {
    if let Some(kinds) = carried(state, args)? {
        super::approvals::approvals().grant(&scope()?, &kinds);
    }
    Ok(())
}

/// The `order` and `allow` a message from the Henchman takes.
pub(crate) fn order_prop() -> Value {
    crate::mcp::str_prop("The id of the standing order this carries out, when it lets the agent make an outward change")
}

pub(crate) fn allow_prop() -> Value {
    serde_json::json!({
        "type": "array",
        "items": { "type": "string", "enum": Kind::ALL.map(Kind::id) },
        "description": "What that order lets the agent do without being asked, and nothing more: \
                        push and open or merge pull requests, change tickets, write in Slack, finish the task",
    })
}

fn allowed(c: &AppConfig, order: Option<&str>, allow: &[&str]) -> Result<Option<Vec<Kind>>> {
    let Some(order) = order else {
        if allow.is_empty() {
            return Ok(None);
        }
        return Err(Error::Other(
            "allow needs the standing order that says so, as order: without one, the agent asks the user".into(),
        ));
    };
    kept(c, order)?;
    if allow.is_empty() {
        return Err(Error::Other(format!(
            "say in allow what order {order} lets the agent do: {}",
            Kind::ALL.map(Kind::id).join(", ")
        )));
    }
    allow
        .iter()
        .map(|id| {
            Kind::from_id(id)
                .ok_or_else(|| Error::Other(format!("no kind {id} to allow: {}", Kind::ALL.map(Kind::id).join(", "))))
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

fn kept(c: &AppConfig, id: &str) -> Result<()> {
    if c.henchman.orders.iter().any(|o| o.id == id) {
        return Ok(());
    }
    Err(Error::Other(format!(
        "no standing order {id}: only an order the user gave lets this through unasked. Ask them with need_you"
    )))
}

fn push(c: &mut AppConfig, order: StandingOrder) -> Result<()> {
    if c.henchman.orders.len() >= MAX_ORDERS {
        return Err(Error::Other(format!(
            "there are {MAX_ORDERS} standing orders already: remove one first, or fold two into one"
        )));
    }
    if !c.henchman.orders.iter().any(|o| o.text == order.text) {
        c.henchman.orders.push(order);
    }
    Ok(())
}

fn set_alone(c: &mut AppConfig, key: &str, alone: bool) {
    c.henchman.left_alone.retain(|k| k != key);
    if alone {
        c.henchman.left_alone.push(key.to_string());
    }
}

fn name_of(c: &AppConfig, chats: &[PaneInfo], key: &str) -> String {
    if let Some(t) = c.tasks.iter().find(|t| t.id == key) {
        return t.issue_key.clone().unwrap_or_else(|| t.name.clone());
    }
    match chats.iter().find(|p| p.cwd == key) {
        Some(p) => format!("Chat · {}", p.topic.clone().unwrap_or_else(|| p.title.clone())),
        None if key.contains("/_chat/") => "A closed chat".into(),
        None => "A task since deleted".into(),
    }
}

fn changed(app: &AppHandle) {
    let _ = app.emit("henchman:orders", ());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(text: &str) -> StandingOrder {
        StandingOrder { id: text.into(), text: text.into() }
    }

    #[test]
    fn an_order_said_twice_is_kept_once() {
        let mut c = AppConfig::default();
        push(&mut c, order("yes to running the tests")).unwrap();
        push(&mut c, StandingOrder { id: "other".into(), ..order("yes to running the tests") }).unwrap();
        assert_eq!(c.henchman.orders.len(), 1);
    }

    #[test]
    fn past_the_limit_an_order_is_refused_and_says_what_to_do() {
        let mut c = AppConfig::default();
        for i in 0..MAX_ORDERS {
            push(&mut c, order(&i.to_string())).unwrap();
        }
        let err = push(&mut c, order("one more")).unwrap_err().to_string();
        assert!(err.contains("remove one first"), "{err}");
    }

    #[test]
    fn a_message_lets_through_only_what_a_kept_order_allows() {
        let mut c = AppConfig::default();
        push(&mut c, order("merge green PRs")).unwrap();
        assert!(allowed(&c, None, &[]).unwrap().is_none(), "a plain message carries nothing");
        assert_eq!(allowed(&c, Some("merge green PRs"), &["pull_requests"]).unwrap(), Some(vec![Kind::PullRequests]));
        let err = allowed(&c, Some("an order nobody gave"), &["slack"]).unwrap_err().to_string();
        assert!(err.contains("need_you"), "{err}");
        assert!(allowed(&c, None, &["slack"]).is_err(), "no order, no yes");
        assert!(allowed(&c, Some("merge green PRs"), &[]).is_err(), "an order says what it allows");
        assert!(allowed(&c, Some("merge green PRs"), &["everything"]).is_err());
    }

    #[test]
    fn left_alone_is_kept_once_and_handed_back_by_its_key() {
        let mut c = AppConfig::default();
        set_alone(&mut c, "task-1", true);
        set_alone(&mut c, "task-1", true);
        assert_eq!(c.henchman.left_alone, ["task-1"]);
        set_alone(&mut c, "task-1", false);
        assert!(c.henchman.left_alone.is_empty());
    }

    #[test]
    fn a_config_from_before_the_henchman_had_orders_still_reads() {
        let c: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(c.henchman.orders.is_empty());
        let c: AppConfig = serde_json::from_str(r#"{"henchman":{}}"#).unwrap();
        assert!(c.henchman.left_alone.is_empty());
    }

    fn task(id: &str, epic: bool, of: Option<&str>) -> crate::config::Task {
        let sub_task = of.map(|e| serde_json::json!({ "epic": e, "title": id }));
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "root": "/tmp", "branch": id, "created_at": chrono::Utc::now(),
            "epic": epic, "sub_task": sub_task,
        }))
        .unwrap()
    }

    fn agent(task_id: &str, running: bool) -> PaneInfo {
        let now = chrono::Utc::now();
        PaneInfo {
            id: format!("pane-{task_id}"),
            task_id: task_id.into(),
            checkout_id: None,
            kind: crate::pty::PaneKind::Agent,
            title: "Claude Code".into(),
            agent_id: Some("claude".into()),
            cwd: "/tmp".into(),
            running,
            exit_code: None,
            started_at: now,
            last_output_at: now,
            notice: None,
            activity: crate::pty::Activity::Done,
            activity_since: now,
            topic: None,
            acp: true,
            loop_said: None,
        }
    }

    #[test]
    fn an_epics_running_chat_keeps_the_henchman_off_the_epic_and_its_sub_tasks() {
        let tasks = [
            task("epic", true, None),
            task("sub-1", false, Some("epic")),
            task("sub-2", false, Some("epic")),
            task("other-epic", true, None),
            task("other-sub", false, Some("other-epic")),
            task("plain", false, None),
        ];
        let chat = agent("epic", true);
        let sub_agent = agent("sub-1", true);
        let mut driven = driven_by_epic_chats(&tasks, &[&chat, &sub_agent]);
        driven.sort();
        assert_eq!(driven, ["epic", "sub-1", "sub-2"]);

        let closed = agent("epic", false);
        assert!(driven_by_epic_chats(&tasks, &[&closed, &sub_agent]).is_empty(), "a closed chat drives nothing");
        let on_plain = agent("plain", true);
        assert!(driven_by_epic_chats(&tasks, &[&on_plain]).is_empty(), "only an epic's chat counts");
    }
}
