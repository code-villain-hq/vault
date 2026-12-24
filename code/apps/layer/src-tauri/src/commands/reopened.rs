//! Agents Layer opens by itself (HAND-7): closed ones, to ask what they need
//! or to give them news, a few at a time, and closed again once they have
//! said. A launch puts back twelve panes (PANE-7), and the rest heard of
//! nothing until the user opened each.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use code_villain_time::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::agents;
use crate::config::{ConfigStore, SavedPane, Task};
use crate::error::{Error, Result};
use crate::hand_back::HandState;
use crate::pty::{Activity, PaneInfo, PtyManager};

use super::panes::CHAT_TASK_ID;
use super::{whats_next, AppState};

const LOOK: Duration = Duration::from_secs(5);
/// Open at the same time at most, of those Layer opened: each is a process
/// with its conversation in memory, and a turn.
const AT_ONCE: usize = 3;
/// Left open for the user at most, before another is opened: each is a
/// process too, and dozens at once froze the Mac (PANE-7).
const LEFT_OPEN: usize = 6;
/// Between two, so they don't start together.
const APART: SignedDuration = SignedDuration::from_secs(10);
/// After it handed back, for the user to look or a next piece of news.
const CLOSES_AFTER: SignedDuration = SignedDuration::from_mins(2);
/// One that ended without a word is asked why after two minutes (HAND-2).
const SPEAKS_WITHIN: SignedDuration = SignedDuration::from_mins(5);
/// Opened, and in the end nothing was sent to it.
const NOTHING_CAME: SignedDuration = SignedDuration::from_mins(10);
const TRY_AGAIN: SignedDuration = SignedDuration::from_hours(1);

const BUSY: &str = "waiting for those already open";
const MEMORY: &str = "waiting: this Mac is short of memory";
const FULL: &str = "waiting: too many terminals are open";
const YOURS: &str = "waiting for you to answer those that need you";
/// A key or a message reads as work a moment after it was sent.
const JUST_SENT: Duration = Duration::from_secs(10);

/// One Layer opened.
#[derive(Clone, Copy)]
struct Kept {
    at: Timestamp,
    /// It stays open for the user to answer there.
    waits: bool,
}

#[derive(Default)]
struct Opened {
    /// The panes Layer opened and has not let go of.
    panes: HashMap<String, Kept>,
    last: Option<Timestamp>,
    /// Closed ones that did not open, by their saved id.
    failed: HashMap<String, Timestamp>,
    /// Closed ones with no conversation left to pick up.
    empty: HashSet<String>,
    /// "Ask what's next": the closed ones still to open, while it runs.
    asking: Option<VecDeque<String>>,
    why: Option<&'static str>,
}

static OPENED: Mutex<Option<Opened>> = Mutex::new(None);
/// One at a time, whoever asks: news and "Ask what's next" run apart.
static OPENING: Mutex<()> = Mutex::new(());

fn with<T>(f: impl FnOnce(&mut Opened) -> T) -> T {
    f(OPENED.lock().get_or_insert_with(Opened::default))
}

pub(super) enum Opening {
    /// Open, as this pane.
    Now(String),
    /// Not yet, and why.
    Later(&'static str),
}

/// The agents in tasks that are closed and can be opened, oldest first. Not
/// one on a loop, which would go on working, nor one whose conversation
/// another continues.
pub(super) fn closed(state: &AppState) -> Vec<SavedPane> {
    let open = super::panes_restore::open_agents(state);
    let now = Timestamp::now();
    let failed: HashSet<String> = with(|o| {
        o.failed.retain(|_, at| now - *at < TRY_AGAIN);
        o.failed.keys().chain(&o.empty).cloned().collect()
    });
    let (saved, tasks): (Vec<SavedPane>, HashSet<String>) = state.config.with(|c| {
        let agents = c.saved_panes.iter().filter(|p| p.waiting && p.kind == "agent");
        (agents.cloned().collect(), c.tasks.iter().map(|t| t.id.clone()).collect())
    });
    one_each(saved)
        .into_iter()
        .filter(|p| p.task_id != CHAT_TASK_ID && tasks.contains(&p.task_id) && p.on_loop.is_none())
        .filter(|p| !failed.contains(&p.id) && !super::panes_restore::continued_by_an_open_agent(p, &open))
        .collect()
}

/// Without its conversation's id an agent resumes the newest in its folder:
/// of several there only the last is that one, and opening it forgets the
/// others. None is opened while another has a question, a wait or a loop to
/// lose by that.
fn one_each(saved: Vec<SavedPane>) -> Vec<SavedPane> {
    let same = |a: &SavedPane, b: &SavedPane| !b.acp && a.agent_id == b.agent_id && a.cwd == b.cwd;
    let loses = |p: &SavedPane| p.on_loop.is_some() || p.hand_back.as_ref().is_some_and(|h| h.state != HandState::Done);
    let last = |i: usize, p: &SavedPane| {
        !saved[i + 1..].iter().any(|q| same(p, q)) && !saved[..i].iter().any(|q| same(p, q) && loses(q))
    };
    saved.iter().enumerate().filter(|(i, p)| p.acp || last(*i, p)).map(|(_, p)| p.clone()).collect()
}

/// The closed agent of a task that news of these checkouts is for: as for
/// open ones, one that worked there before any other.
pub(super) fn of_task(state: &AppState, task_id: &str, checkouts: &HashSet<&str>) -> Option<SavedPane> {
    let mine: Vec<SavedPane> = closed(state).into_iter().filter(|p| p.task_id == task_id).collect();
    let there = |p: &&SavedPane| p.checkout_id.as_deref().is_some_and(|c| checkouts.contains(c));
    mine.iter().rfind(there).or(mine.last()).cloned()
}

fn room(
    o: &Opened,
    now: Timestamp,
    short: bool,
    running: usize,
    limit: usize,
) -> std::result::Result<(), &'static str> {
    let waits = o.panes.values().filter(|k| k.waits).count();
    if waits >= LEFT_OPEN {
        return Err(YOURS);
    }
    if o.panes.len() - waits >= AT_ONCE || o.last.is_some_and(|at| now - at < APART) {
        return Err(BUSY);
    }
    if short {
        return Err(MEMORY);
    }
    // The last places are the user's.
    if running + AT_ONCE >= limit {
        return Err(FULL);
    }
    Ok(())
}

/// The folder of the conversation a task's agent would pick up, if there is
/// one.
pub(super) fn conversation_dir(state: &AppState, task: &Task, pane: &SavedPane, agent_id: &str) -> Option<String> {
    let (cwd, _, _) = super::panes::resolve_scope(state, task, pane.checkout_id.as_deref()).ok()?;
    // Where the agent will actually start. One pinned to a repo runs there,
    // not wherever `resume_dir` would pick — so looking across the whole task
    // found conversations it would then not be started beside, and
    // `--continue` in its own folder had none.
    let (dir, sessions) = if pane.checkout_id.is_some() {
        (cwd.clone(), agents::resumable(&cwd))
    } else {
        (super::panes::resume_dir(state, task, agent_id, &cwd), super::panes::resumable_for(state, task, &cwd))
    };
    (agents::resumes_unseen(agent_id) || sessions.iter().any(|r| r.agent_id == agent_id)).then_some(dir)
}

/// Whether a task's agent, put back, goes on with what it was at.
fn has_conversation(state: &AppState, pane: &SavedPane) -> bool {
    if pane.acp {
        return pane.session.is_some();
    }
    let task = state.config.task(&pane.task_id).ok();
    let found = task.zip(pane.agent_id.as_deref()).and_then(|(t, agent)| conversation_dir(state, &t, pane, agent));
    found.is_some()
}

/// Open a closed agent, when there is room. One that fails is left for an
/// hour.
pub(super) fn open(app: &AppHandle, state: &AppState, id: &str) -> Result<Opening> {
    let _one = OPENING.lock();
    let running = state.ptys.list(None).iter().filter(|p| p.running).count();
    let short = crate::pty::short_of_memory();
    let now = Timestamp::now();
    if let Err(why) = with(|o| room(o, now, short, running, state.ptys.limit())) {
        return Ok(Opening::Later(why));
    }
    // Put back without one it would begin a new conversation, and take the
    // question for its task.
    let saved = state.config.with(|c| c.saved_panes.iter().find(|p| p.id == id).cloned());
    if saved.is_some_and(|p| !has_conversation(state, &p)) {
        with(|o| o.empty.insert(id.to_string()));
        return Err(Error::NotFound("its conversation is gone".into()));
    }
    match super::panes_restore::reopen_waiting_pane_inner(app, state, id) {
        Ok(pane) => {
            // After it started, which counts as a look.
            let at = Timestamp::now();
            with(|o| {
                o.panes.insert(pane.id.clone(), Kept { at, waits: false });
                o.last = Some(at);
            });
            Ok(Opening::Now(pane.id))
        }
        Err(e) => {
            with(|o| o.failed.insert(id.to_string(), now));
            Err(e)
        }
    }
}

/// What becomes of one Layer opened.
#[derive(Debug, PartialEq, Eq)]
enum Fate {
    Stay,
    /// Open until the user has answered it there.
    Waits,
    Close,
    /// The user has been there: no longer Layer's.
    Theirs,
}

fn fate(p: &PaneInfo, touched: bool, wanted: bool, turns: u64, opened: Timestamp, now: Timestamp) -> Fate {
    let still = now - p.activity_since;
    match (&p.hand_back, p.activity) {
        _ if !p.running || touched => Fate::Theirs,
        _ if p.notice.is_some() => Fate::Waits,
        (_, Activity::Working) => Fate::Stay,
        (_, Activity::Asking) => Fate::Waits,
        // A closed terminal's question cannot be answered (HAND-5).
        (Some(h), _) if h.state == HandState::Decision && !p.acp => Fate::Waits,
        (_, Activity::Idle) if turns == 0 && (wanted || now - opened < NOTHING_CAME) => Fate::Stay,
        (_, Activity::Idle) if turns == 0 => Fate::Close,
        (Some(_), _) if still >= CLOSES_AFTER => Fate::Close,
        (None, _) if still >= SPEAKS_WITHIN => Fate::Waits,
        _ => Fate::Stay,
    }
}

/// Close those that have said what they need.
fn tidy(app: &AppHandle, state: &AppState) {
    let open: Vec<(String, Timestamp)> = with(|o| o.panes.iter().map(|(id, k)| (id.clone(), k.at)).collect());
    for (id, at) in open {
        let ptys = &state.ptys;
        let now = Timestamp::now();
        let touched = || ptys.looked_at_since(&id, at).unwrap_or(true) || ptys.typed_at(&id).unwrap_or(true);
        let turns = ptys.turns(&id).map(|t| *t.borrow()).unwrap_or_default();
        let fate = ptys.info(&id).map_or(Fate::Theirs, |p| fate(&p, touched(), whats_next::wants(&id), turns, at, now));
        match fate {
            Fate::Stay | Fate::Waits => with(|o| {
                if let Some(k) = o.panes.get_mut(&id) {
                    k.waits = fate == Fate::Waits;
                }
            }),
            Fate::Theirs => with(|o| {
                o.panes.remove(&id);
            }),
            // Something was sent to it, and it has not said so yet.
            Fate::Close if ptys.sent_within(&id, JUST_SENT).unwrap_or(false) => {}
            Fate::Close => {
                with(|o| {
                    o.panes.remove(&id);
                    // Nothing came of opening it: not again at once.
                    if turns == 0 {
                        o.failed.insert(id.clone(), now);
                    }
                });
                if let Err(e) = park(ptys, &state.config, &id) {
                    eprintln!("villain-layer: an agent Layer opened could not be closed: {e}");
                }
                let _ = app.emit("pty:activity", &id);
                let _ = app.emit("panes:waiting", ());
            }
        }
    }
}

/// Stop an agent and keep it to be put back: its conversation, and what it
/// handed back.
pub(crate) fn park(ptys: &PtyManager, config: &ConfigStore, pane: &str) -> Result<()> {
    let session = ptys.session(pane)?;
    // Signalled, then killed if it will not go (PtyManager::stop): it is
    // marked as stopped on purpose, so its exit is no news.
    ptys.close(pane)?;
    // Waiting, not saved as open: it does not come back at launch.
    config.update(|c| {
        for p in c.saved_panes.iter_mut().filter(|p| p.id == pane) {
            p.waiting = true;
            p.session = session.clone().or(p.session.take());
        }
    })
}

/// "Ask what's next" for every agent that stopped without saying why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AskAll {
    /// Those it would ask: open, and closed.
    open: usize,
    closed: usize,
    running: bool,
    /// Still to be asked, while it runs.
    left: usize,
    /// Why the next one is not opened yet.
    why: Option<&'static str>,
}

fn silent(state: &AppState) -> Vec<String> {
    let panes = state.ptys.list(None);
    let skip = whats_next::left_out(state, &panes.iter().collect::<Vec<_>>());
    let epics: HashSet<String> =
        state.config.with(|c| c.tasks.iter().filter(|t| t.epic).map(|t| t.id.clone()).collect());
    closed(state)
        .into_iter()
        .filter(|p| p.hand_back.is_none() && !skip.contains(&p.task_id) && !epics.contains(&p.task_id))
        .map(|p| p.id)
        .collect()
}

fn status(state: &AppState) -> AskAll {
    let closed = silent(state).len();
    let (open, wanted) = whats_next::askable();
    with(|o| {
        let queued = o.asking.as_ref().map_or(0, VecDeque::len);
        let running = o.asking.is_some();
        AskAll { open, closed, running, left: queued + wanted, why: o.why.filter(|_| queued > 0) }
    })
}

#[tauri::command]
pub async fn ask_all_status(app: AppHandle) -> Result<AskAll> {
    super::blocking(app, |state| Ok(status(state))).await
}

#[tauri::command]
pub async fn ask_all(app: AppHandle) -> Result<AskAll> {
    super::blocking(app, |state| {
        let queue: VecDeque<String> = silent(state).into();
        with(|o| (o.asking, o.why) = (Some(queue), None));
        whats_next::ask_everyone();
        Ok(status(state))
    })
    .await
}

/// Those already asked still answer.
#[tauri::command]
pub async fn ask_all_stop(app: AppHandle) -> Result<AskAll> {
    super::blocking(app, |state| {
        with(|o| o.asking = None);
        whats_next::ask_nobody();
        Ok(status(state))
    })
    .await
}

/// Open the next one to ask.
fn step(app: &AppHandle, state: &AppState) {
    let Some(next) = with(|o| o.asking.as_ref().map(|q| q.front().cloned())) else { return };
    let Some(id) = next else {
        if whats_next::askable().1 == 0 {
            with(|o| o.asking = None);
        }
        return;
    };
    // Opened, forgotten or finished meanwhile.
    let opened = if silent(state).contains(&id) { Some(open(app, state, &id)) } else { None };
    let why = match opened {
        Some(Ok(Opening::Later(why))) => return with(|o| o.why = Some(why)),
        Some(Ok(Opening::Now(pane))) => {
            // Stop may have come while it started.
            if with(|o| o.asking.is_some()) {
                whats_next::ask(pane);
            }
            None
        }
        Some(Err(e)) => Some(e),
        None => None,
    };
    if let Some(e) = why {
        eprintln!("villain-layer: a closed agent could not be opened to ask it: {e}");
    }
    with(|o| {
        o.why = None;
        if let Some(q) = o.asking.as_mut() {
            q.retain(|p| *p != id);
        }
    });
}

pub fn spawn_reopened(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut shown = None;
        loop {
            tokio::time::sleep(LOOK).await;
            let handle = app.clone();
            let done = super::blocking(app.clone(), move |state| {
                tidy(&handle, state);
                step(&handle, state);
                Ok(Some(status(state)))
            });
            match done.await {
                Ok(now) if now != shown => {
                    let _ = app.emit("ask-all", &now);
                    shown = now;
                }
                Ok(_) => {}
                Err(e) => eprintln!("villain-layer: the agents Layer opened could not be looked at: {e}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::whats_next::tests::pane;
    use crate::hand_back::HandBack;

    fn at(secs: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_secs(1_000_000 + secs)
    }

    fn said(state: &str, acp: bool) -> PaneInfo {
        let args = serde_json::json!({ "state": state, "text": "It is." });
        PaneInfo { hand_back: HandBack::from_args(&args, at(0)).ok(), acp, ..pane("a", Activity::Done, 100) }
    }

    #[test]
    fn one_that_said_what_it_needs_is_closed_two_minutes_later() {
        for p in [said("done", false), said("waiting", false), said("decision", true)] {
            assert_eq!(fate(&p, false, false, 1, at(0), at(219)), Fate::Stay, "{p:?}");
            assert_eq!(fate(&p, false, false, 1, at(0), at(220)), Fate::Close, "{p:?}");
        }
    }

    #[test]
    fn one_the_user_was_at_is_theirs_and_one_to_answer_there_waits() {
        let fate = |p: &PaneInfo, touched, turns, now| super::fate(p, touched, false, turns, at(0), at(now));
        assert_eq!(fate(&said("done", false), true, 1, 9000), Fate::Theirs);
        assert_eq!(fate(&said("decision", false), false, 1, 9000), Fate::Waits);
        // Asked by Layer, about a stranger's reply (SLK-5).
        assert_eq!(fate(&said("decision", false), false, 0, 9000), Fate::Waits);
        assert_eq!(fate(&pane("a", Activity::Asking, 0), false, 1, 9000), Fate::Waits);
        // Asked twice and still not a word: it is read there.
        assert_eq!(fate(&pane("a", Activity::Done, 0), false, 2, 200), Fate::Stay);
        assert_eq!(fate(&pane("a", Activity::Done, 0), false, 2, 300), Fate::Waits);
        // The same of a CLI that reports no turns.
        assert_eq!(fate(&pane("a", Activity::Done, 0), false, 0, 9000), Fate::Waits);
    }

    #[test]
    fn one_at_work_or_still_to_be_asked_stays_and_one_nothing_was_sent_to_is_closed() {
        assert_eq!(fate(&pane("a", Activity::Working, 0), false, false, 0, at(0), at(9000)), Fate::Stay);
        let waits = PaneInfo { activity: Activity::Idle, ..said("waiting", false) };
        assert_eq!(fate(&waits, false, false, 0, at(0), at(599)), Fate::Stay);
        assert_eq!(fate(&waits, false, false, 0, at(0), at(600)), Fate::Close);
        assert_eq!(fate(&pane("a", Activity::Idle, 0), false, true, 0, at(0), at(9000)), Fate::Stay);
    }

    #[test]
    fn a_few_at_a_time_apart_and_not_when_the_mac_or_the_list_is_full() {
        let mut o = Opened::default();
        assert_eq!(room(&o, at(0), false, 10, 32), Ok(()));
        assert_eq!(room(&o, at(0), true, 10, 32), Err(MEMORY));
        assert_eq!(room(&o, at(0), false, 29, 32), Err(FULL));
        o.last = Some(at(0));
        assert_eq!(room(&o, at(9), false, 10, 32), Err(BUSY));
        assert_eq!(room(&o, at(10), false, 10, 32), Ok(()));
        let some = |n: usize, waits| (0..n).map(move |i| (format!("{waits}{i}"), Kept { at: at(0), waits }));
        o.panes = some(AT_ONCE, false).collect();
        assert_eq!(room(&o, at(99), false, 10, 32), Err(BUSY));
        // Those that wait for the user free their place, up to a number.
        o.panes = some(LEFT_OPEN - 1, true).collect();
        assert_eq!(room(&o, at(99), false, 10, 32), Ok(()));
        o.panes = some(LEFT_OPEN, true).collect();
        assert_eq!(room(&o, at(99), false, 10, 32), Err(YOURS));
    }

    #[test]
    fn of_agents_that_would_resume_the_same_conversation_only_the_newest_is_opened() {
        let saved = |id: &str, cwd: &str, acp: bool| -> SavedPane {
            serde_json::from_value(serde_json::json!({
                "id": id, "task_id": "t1", "kind": "agent", "agent_id": "claude", "cwd": cwd, "acp": acp,
            }))
            .unwrap()
        };
        let ids = |all: &[SavedPane]| one_each(all.to_vec()).into_iter().map(|p| p.id).collect::<Vec<_>>();
        let mut all =
            vec![saved("a", "/w", false), saved("b", "/w", false), saved("c", "/x", false), saved("d", "/w", true)];
        assert_eq!(ids(&all), ["b", "c", "d"]);
        all[0].hand_back = said("done", false).hand_back;
        assert_eq!(ids(&all), ["b", "c", "d"]);
        // Opening b would forget a's question.
        all[0].hand_back = said("decision", false).hand_back;
        assert_eq!(ids(&all), ["c", "d"]);
    }
}
