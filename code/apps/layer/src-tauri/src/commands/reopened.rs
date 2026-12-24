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

use crate::config::{ConfigStore, SavedPane};
use crate::error::Result;
use crate::hand_back::HandState;
use crate::pty::{Activity, PaneInfo, PtyManager};

use super::panes::CHAT_TASK_ID;
use super::{whats_next, AppState};

const LOOK: Duration = Duration::from_secs(5);
/// Open at the same time at most, of those Layer opened: each is a process
/// with its conversation in memory, and a turn.
const AT_ONCE: usize = 3;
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

#[derive(Default)]
struct Opened {
    /// The panes Layer opened and has not let go of, and since when.
    panes: HashMap<String, Timestamp>,
    last: Option<Timestamp>,
    /// Closed ones that did not open, by their saved id.
    failed: HashMap<String, Timestamp>,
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
        o.failed.keys().cloned().collect()
    });
    let saved: Vec<SavedPane> = state.config.with(|c| {
        let task = |p: &&SavedPane| p.task_id != CHAT_TASK_ID && c.tasks.iter().any(|t| t.id == p.task_id);
        c.saved_panes
            .iter()
            .filter(|p| p.waiting && p.kind == "agent" && p.on_loop.is_none())
            .filter(task)
            .cloned()
            .collect()
    });
    let left = saved
        .into_iter()
        .filter(|p| !failed.contains(&p.id) && !super::panes_restore::continued_by_an_open_agent(p, &open))
        .collect();
    one_each(left)
}

/// Without its conversation's id an agent resumes the newest in its folder:
/// of several there, only the last is that one.
fn one_each(saved: Vec<SavedPane>) -> Vec<SavedPane> {
    let mut seen = HashSet::new();
    let mut out: Vec<SavedPane> =
        saved.into_iter().rev().filter(|p| p.acp || seen.insert((p.agent_id.clone(), p.cwd.clone()))).collect();
    out.reverse();
    out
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
    if o.panes.len() >= AT_ONCE || o.last.is_some_and(|at| now - at < APART) {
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
    match super::panes_restore::reopen_waiting_pane_inner(app, state, id) {
        Ok(pane) => {
            // After it started, which counts as a look.
            let at = Timestamp::now();
            with(|o| {
                o.panes.insert(pane.id.clone(), at);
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
    Close,
    /// Left open, and no longer Layer's: it needs the user there, or they
    /// have been.
    Theirs,
}

fn fate(p: &PaneInfo, touched: bool, turns: u64, opened: Timestamp, now: Timestamp) -> Fate {
    let still = now - p.activity_since;
    match (&p.hand_back, p.activity) {
        _ if !p.running || touched || p.notice.is_some() => Fate::Theirs,
        (_, Activity::Working) => Fate::Stay,
        (_, Activity::Asking) => Fate::Theirs,
        // A closed terminal's question cannot be answered (HAND-5).
        (Some(h), _) if h.state == HandState::Decision && !p.acp => Fate::Theirs,
        _ if turns == 0 && now - opened < NOTHING_CAME => Fate::Stay,
        _ if turns == 0 => Fate::Close,
        // Finished, and read as looked at.
        (_, Activity::Idle) => Fate::Theirs,
        (Some(_), _) if still >= CLOSES_AFTER => Fate::Close,
        (None, _) if still >= SPEAKS_WITHIN => Fate::Theirs,
        _ => Fate::Stay,
    }
}

/// Close those that have said what they need.
fn tidy(app: &AppHandle, state: &AppState) {
    let now = Timestamp::now();
    let open: Vec<(String, Timestamp)> = with(|o| o.panes.iter().map(|(id, at)| (id.clone(), *at)).collect());
    for (id, at) in open {
        let ptys = &state.ptys;
        let touched = || ptys.looked_at_since(&id, at).unwrap_or(true) || ptys.typed_at(&id).unwrap_or(true);
        let turns = || ptys.turns(&id).map(|t| *t.borrow()).unwrap_or_default();
        let fate = ptys.info(&id).map_or(Fate::Theirs, |p| fate(&p, touched(), turns(), at, now));
        if fate == Fate::Stay {
            continue;
        }
        with(|o| o.panes.remove(&id));
        if fate == Fate::Close {
            if let Err(e) = park(ptys, &state.config, &id) {
                eprintln!("villain-layer: an agent Layer opened could not be closed: {e}");
            }
            let _ = app.emit("pty:activity", &id);
            let _ = app.emit("panes:waiting", ());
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
            assert_eq!(fate(&p, false, 1, at(0), at(219)), Fate::Stay, "{p:?}");
            assert_eq!(fate(&p, false, 1, at(0), at(220)), Fate::Close, "{p:?}");
        }
    }

    #[test]
    fn one_the_user_was_at_or_must_answer_there_is_left_open() {
        let late = at(9000);
        assert_eq!(fate(&said("done", false), true, 1, at(0), late), Fate::Theirs);
        assert_eq!(fate(&said("decision", false), false, 1, at(0), late), Fate::Theirs);
        // Asked by Layer, about a stranger's reply (SLK-5).
        assert_eq!(fate(&said("decision", false), false, 0, at(0), late), Fate::Theirs);
        assert_eq!(fate(&pane("a", Activity::Asking, 0), false, 1, at(0), late), Fate::Theirs);
        assert_eq!(fate(&pane("a", Activity::Idle, 0), false, 1, at(0), late), Fate::Theirs);
        // Asked twice and still not a word: it is read there.
        assert_eq!(fate(&pane("a", Activity::Done, 0), false, 2, at(0), at(200)), Fate::Stay);
        assert_eq!(fate(&pane("a", Activity::Done, 0), false, 2, at(0), at(300)), Fate::Theirs);
    }

    #[test]
    fn one_at_work_stays_and_one_nothing_was_sent_to_is_closed() {
        assert_eq!(fate(&pane("a", Activity::Working, 0), false, 0, at(0), at(9000)), Fate::Stay);
        let waits = PaneInfo { activity: Activity::Idle, ..said("waiting", false) };
        assert_eq!(fate(&waits, false, 0, at(0), at(599)), Fate::Stay);
        assert_eq!(fate(&waits, false, 0, at(0), at(600)), Fate::Close);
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
        o.panes = (0..AT_ONCE).map(|i| (i.to_string(), at(0))).collect();
        assert_eq!(room(&o, at(99), false, 10, 32), Err(BUSY));
    }

    #[test]
    fn of_agents_that_would_resume_the_same_conversation_only_the_newest_is_opened() {
        let saved = |id: &str, cwd: &str, acp: bool| -> SavedPane {
            serde_json::from_value(serde_json::json!({
                "id": id, "task_id": "t1", "kind": "agent", "agent_id": "claude", "cwd": cwd, "acp": acp,
            }))
            .unwrap()
        };
        let all =
            vec![saved("a", "/w", false), saved("b", "/w", false), saved("c", "/x", false), saved("d", "/w", true)];
        let ids: Vec<String> = one_each(all).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["b", "c", "d"]);
    }
}
