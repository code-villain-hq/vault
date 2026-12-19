//! Routines on a ticket (§29, ROUT-13, ROUT-14, ROUT-18): reading the
//! tracker for the tickets that got a routine's label, and starting each
//! as Start work does, without its dialog, under the routine's limits.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use code_villain_time::{TimeZone, Timestamp};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::routines::{self, Does, Routine, Run, RunState, Starts, Waiting};
use crate::tickets::{Ticket, Tracker};

use super::jira::{task_repos, ticket_prompt};
use super::panes::{start_agent, Resume};
use super::routines::new_id;
use super::AppState;

/// How often the tracker is read for every routine on a ticket (ROUT-13).
pub(crate) const EVERY: Duration = Duration::from_secs(5 * 60);
/// At most this many tickets a read, oldest first (ROUT-13).
const CAP: usize = 50;

/// One read at a time, whether from the pass, Look now or Start them: two
/// reads at once would both see a ticket as not started yet.
static READING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// When the pass last read the trackers.
#[derive(Default)]
pub(crate) struct Reads {
    last: Option<Instant>,
}

impl Reads {
    /// Read every routine on a ticket that is on, off the attention pass's
    /// thread, when it is time.
    pub(crate) fn when_due(&mut self, app: &AppHandle, state: &AppState) {
        if self.last.is_some_and(|at| at.elapsed() < EVERY) {
            return;
        }
        self.last = Some(Instant::now());
        let ids: Vec<String> = routines::read(app, state.config.folder(), |all| {
            all.routines.iter().filter(|r| r.on && r.starts == Starts::Ticket).map(|r| r.id.clone()).collect()
        });
        if ids.is_empty() {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            for id in ids {
                if let Err(e) = read(&app, &id, false).await {
                    eprintln!("routine {id} could not read its tickets: {e}");
                }
            }
        });
    }
}

/// Read a routine's tracker now (ROUT-5's Look now).
#[tauri::command]
pub async fn routine_look_now(app: AppHandle, id: String) -> Result<()> {
    read(&app, &id, false).await
}

/// Start the tickets that had the label when it was turned on, each under
/// its limits (ROUT-13's Start them).
#[tauri::command]
pub async fn routine_start_held(app: AppHandle, id: String) -> Result<()> {
    read(&app, &id, true).await
}

/// What Go on tells a plan's agent, as from the user (ROUT-21).
const GO_ON: &str = "Go on: implement the spec step by step, ticking each step.";

/// The user approves a run's plan (ROUT-21).
#[tauri::command]
pub async fn routine_go_on(app: AppHandle, run_id: String) -> Result<()> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        let folder = state.config.folder().to_path_buf();
        let run = routines::read(&handle, &folder, |all| all.runs.iter().find(|r| r.id == run_id).cloned())
            .ok_or_else(|| Error::NotFound(format!("run {run_id}")))?;
        if run.state != RunState::Plan {
            return Err(Error::Other("This run is not waiting for a Go on.".into()));
        }
        let pane = run
            .pane_id
            .filter(|p| state.ptys.info(p).is_ok_and(|i| i.running))
            .ok_or_else(|| Error::Other("Its agent has stopped: open its task and start it again.".into()))?;
        state.ptys.acp_prompt(&pane, GO_ON, Vec::new())?;
        routines::change(&handle, &folder, |all| match all.run_mut(&run_id) {
            Some(r) => {
                r.state = RunState::Working;
                r.went_on = true;
                ((), true)
            }
            None => ((), false),
        });
        Ok(())
    })
    .await
}

/// Read routine `id`'s tickets and start the ones it may. With `held`, the
/// ones listed under Start them; else the new ones. A routine just turned
/// on (`fresh`) only lists what is there.
async fn read(app: &AppHandle, id: &str, held: bool) -> Result<()> {
    let _one = READING.lock().await;
    let state = app.state::<AppState>();
    let folder = state.config.folder().to_path_buf();
    let routine = routines::read(app, &folder, |all| all.routines.iter().find(|r| r.id == id).cloned())
        .ok_or_else(|| Error::NotFound(format!("routine {id}")))?;
    if routine.starts != Starts::Ticket {
        return Err(Error::Other(format!("{} starts on a schedule: Run now runs it.", routine.name)));
    }
    if !routine.on {
        return Err(Error::Other(format!("Turn {} on first.", routine.name)));
    }
    let found = find(&state, &routine).await;
    let (tracker, page) = match found {
        Ok(found) => found,
        Err(e) => {
            let said = e.to_string();
            routines::change(app, &folder, |all| match all.routine_mut(id) {
                Some(r) => {
                    r.read_at = Some(Timestamp::now());
                    r.read_error = said.clone();
                    ((), true)
                }
                None => ((), false),
            });
            return Err(e);
        }
    };
    let tickets = page.issues;
    let here = TimeZone::system();
    let today = Timestamp::now().date_in(&here);
    let take = routines::change(app, &folder, |all| {
        let at_work = all.runs.iter().filter(|r| r.routine_id == id && r.state.live()).count() as u32;
        let started_today = all
            .runs
            .iter()
            .filter(|r| r.routine_id == id && r.task_id.is_some() && r.started.date_in(&here) == today)
            .count() as u32;
        let Some(r) = all.routine_mut(id) else {
            return (Vec::new(), false);
        };
        r.read_at = Some(Timestamp::now());
        r.read_error.clear();
        r.more = page.more;
        let (take, held_now, waiting) = choose(r, tickets, held, at_work, started_today);
        r.held = held_now;
        r.waiting = waiting;
        r.fresh = false;
        (take, true)
    });
    for ticket in take {
        start(app, &state, &routine, &tracker, ticket).await;
    }
    Ok(())
}

/// The tracker, and the routine's tickets on it with no task on this Mac
/// and not epic-level (ROUT-13).
async fn find(state: &AppState, routine: &Routine) -> Result<(Tracker, crate::tickets::TicketPage)> {
    let tracker = state.config.with(Tracker::connect)?;
    let mut page = tracker.labelled(&routine.project, &routine.label, CAP).await?;
    let epics: HashSet<String> = tracker
        .types()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.hierarchy_level >= 1)
        .map(|t| t.name.to_lowercase())
        .collect();
    let tasks: HashSet<String> = state.config.with(|c| c.tasks.iter().filter_map(|t| t.issue_key.clone()).collect());
    page.issues.retain(|t| !epics.contains(&t.issue_type.to_lowercase()) && !tasks.contains(&t.key));
    Ok((tracker, page))
}

/// Which of `tickets` (oldest first) to start now, which stay listed under
/// Start them, and which wait for room under the limits (ROUT-13, ROUT-18).
fn choose(
    r: &Routine,
    tickets: Vec<Ticket>,
    held: bool,
    at_work: u32,
    started_today: u32,
) -> (Vec<Ticket>, Vec<Waiting>, Vec<Waiting>) {
    let listed = |t: &Ticket| Waiting { key: t.key.clone(), title: t.summary.clone() };
    let tickets: Vec<Ticket> = tickets.into_iter().filter(|t| !r.started.contains(&t.key)).collect();
    if r.fresh {
        return (Vec::new(), tickets.iter().map(listed).collect(), Vec::new());
    }
    let was_held: HashSet<&str> = r.held.iter().map(|w| w.key.as_str()).collect();
    let (from_held, new): (Vec<Ticket>, Vec<Ticket>) =
        tickets.into_iter().partition(|t| was_held.contains(t.key.as_str()));
    let (candidates, mut kept_held) = if held { (from_held, Vec::new()) } else { (new, from_held) };
    let room = r.limits.at_once.saturating_sub(at_work).min(r.limits.per_day.saturating_sub(started_today)) as usize;
    let mut candidates = candidates.into_iter();
    let take: Vec<Ticket> = candidates.by_ref().take(room).collect();
    let rest: Vec<Ticket> = candidates.collect();
    let waiting = if held {
        // Start them under the limits: what did not fit stays under it.
        kept_held.extend(rest);
        Vec::new()
    } else {
        rest.iter().map(listed).collect()
    };
    (take, kept_held.iter().map(listed).collect(), waiting)
}

/// Start one ticket as Start work does (ROUT-14), recording the run either
/// way. Each ticket is started once per routine.
async fn start(app: &AppHandle, state: &AppState, routine: &Routine, tracker: &Tracker, ticket: Ticket) {
    let folder = state.config.folder().to_path_buf();
    let mut run = Run {
        id: new_id(),
        routine_id: routine.id.clone(),
        started: Timestamp::now(),
        state: RunState::Working,
        ticket: Some(ticket.key.clone()),
        title: ticket.summary.clone(),
        plan: routine.does == Does::Plan,
        ..Default::default()
    };
    let key = ticket.key.clone();
    let repos =
        state.config.with(|c| super::tasks::suggest_from(c, Some(&ticket.key), ticket.epic_key.as_deref()).project_ids);
    if repos.is_empty() {
        run.state = RunState::Failed;
        run.said = format!("No repository to suggest: start {key} by hand once, so Layer learns where it goes.");
    } else {
        match claim(tracker, &ticket).await {
            Ok(Some(other)) => {
                run.state = RunState::Taken;
                run.said = format!("Taken by {other}.");
            }
            Ok(None) => {}
            Err(e) => {
                run.state = RunState::Failed;
                run.said = e.to_string();
            }
        }
    }
    if run.state != RunState::Working {
        run.ended = Some(Timestamp::now());
    }
    // Recorded before the task is made: the agent's presets are read from
    // this run (ROUT-4), and the ticket is started once whatever happens.
    routines::change(app, &folder, |all| {
        if let Some(r) = all.routine_mut(&routine.id) {
            r.remember(&key);
        }
        all.add_run(run.clone());
        ((), true)
    });
    if run.state != RunState::Working {
        return;
    }
    let outcome = make_task(app, state, routine, &ticket, &run.id, repos).await;
    routines::change(app, &folder, |all| match all.run_mut(&run.id) {
        Some(r) => {
            match &outcome {
                Ok((task, pane)) => {
                    r.task_id = Some(task.clone());
                    r.pane_id = Some(pane.clone());
                }
                Err(e) => {
                    r.state = RunState::Failed;
                    r.said = e.to_string();
                    r.ended = Some(Timestamp::now());
                }
            }
            ((), true)
        }
        None => ((), false),
    });
    if let Ok((task, _)) = outcome {
        let what = format!("started it: it got the label {} ({})", routine.label, routine.name);
        super::henchman_lair::routine_did(app, state, Some(task), key, what);
    }
}

/// Give the ticket to the user if nobody has it, then read it again: the
/// name of whoever has it by then, if that is not the user (ROUT-14).
async fn claim(tracker: &Tracker, ticket: &Ticket) -> Result<Option<String>> {
    tracker.claim(ticket).await?;
    let now = tracker.ticket(&ticket.key).await?;
    let Some(who) = now.assignee else {
        return Ok(None);
    };
    let me = tracker.me().await?;
    Ok((!who.eq_ignore_ascii_case(&me)).then_some(who))
}

/// Start work on the ticket without an agent, then start the routine's
/// agent over ACP with the ticket and what the routine adds. The task's id
/// and the agent's pane.
async fn make_task(
    app: &AppHandle,
    state: &AppState,
    routine: &Routine,
    ticket: &Ticket,
    run_id: &str,
    repos: Vec<String>,
) -> Result<(String, String)> {
    let plan = routine.does == Does::Plan;
    let started = super::tickets::start_work_on_ticket(
        app.clone(),
        app.state::<AppState>(),
        ticket.key.clone(),
        repos,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(plan),
        None,
    )
    .await?;
    let task = started.task;
    // The run knows its task before its agent starts, so the agent opens on
    // the routine's model and effort (ROUT-4).
    let folder = state.config.folder().to_path_buf();
    routines::change(app, &folder, |all| match all.run_mut(run_id) {
        Some(r) => {
            r.task_id = Some(task.id.clone());
            ((), true)
        }
        None => ((), false),
    });
    let (handle, routine, ticket) = (app.clone(), routine.clone(), ticket.clone());
    super::blocking(app.clone(), move |state| {
        let repos = task_repos(state, &task);
        let prompt = ticket_prompt(&ticket, &task, &repos, true);
        let prompt = super::spec_work::with_spec_line(state, &task, prompt);
        let prompt = super::spec_work::with_spec_first(state, &task, prompt, plan);
        let prompt = format!("{}\n\n{prompt}{}", heading(&routine, &ticket.key), added(&routine));
        let agent = routine.agent.agent_id.clone();
        let pane =
            start_agent(&handle, state, task.id.clone(), agent, None, Some(prompt), Resume::No, None, None, true)?;
        Ok((task.id, pane.id))
    })
    .await
}

/// What the run is told first: whose run it is and what it may do on its
/// own (ROUT-4, ROUT-15, ROUT-18).
fn heading(r: &Routine, key: &str) -> String {
    let l = r.limits;
    let does = match r.does {
        Does::Plan => "Write the spec first, then stop: the user reads it and says Go on before you implement it.",
        Does::Pr => {
            "Implement the ticket, commit, run the repository's checks, then open the pull requests as drafts \
             with open_prs."
        }
    };
    format!(
        "[villain-layer · routine {name}] You were started by the routine **{name}** (id `{id}`) because \
         {key} got the label `{label}`. Nobody watches you work. {does}\n\n\
         Without asking, you may: call open_prs for this task {prs} time(s), comment on {key} and its pull \
         requests {comments} time(s), file {tickets} ticket(s). Past that, and for anything else others \
         see (marking a pull request ready, merging, Slack), Layer refuses the call: ask the user.",
        name = r.name,
        id = r.id,
        label = r.label,
        prs = l.prs,
        comments = l.comments,
        tickets = l.tickets,
    )
}

/// The routine's own prompt, after the ticket (ROUT-14); optional.
fn added(r: &Routine) -> String {
    let prompt = r.prompt.trim();
    if prompt.is_empty() {
        String::new()
    } else {
        format!("\n\n{prompt}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routines::Limits;

    fn ticket(key: &str) -> Ticket {
        Ticket { key: key.into(), summary: format!("Fix {key}"), ..Default::default() }
    }

    fn routine() -> Routine {
        Routine {
            id: "r1".into(),
            starts: Starts::Ticket,
            project: "ACME".into(),
            label: "layer".into(),
            limits: Limits { at_once: 2, per_day: 6, ..Default::default() },
            ..Default::default()
        }
    }

    fn keys(t: &[Ticket]) -> Vec<&str> {
        t.iter().map(|t| t.key.as_str()).collect()
    }

    #[test]
    fn a_routine_just_turned_on_lists_the_tickets_already_there_and_starts_none() {
        let r = Routine { fresh: true, ..routine() };
        let (take, held, waiting) = choose(&r, vec![ticket("A-1"), ticket("A-2")], false, 0, 0);
        assert!(take.is_empty());
        assert_eq!(held.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["A-1", "A-2"]);
        assert!(waiting.is_empty());
    }

    #[test]
    fn new_tickets_start_oldest_first_up_to_the_runs_at_once_and_the_rest_wait() {
        let (take, _, waiting) = choose(&routine(), vec![ticket("A-1"), ticket("A-2"), ticket("A-3")], false, 1, 0);
        assert_eq!(keys(&take), ["A-1"], "one run is already at work");
        assert_eq!(waiting.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["A-2", "A-3"]);
    }

    #[test]
    fn past_the_days_limit_nothing_starts() {
        let (take, _, waiting) = choose(&routine(), vec![ticket("A-1")], false, 0, 6);
        assert!(take.is_empty());
        assert_eq!(waiting.len(), 1);
    }

    #[test]
    fn a_ticket_started_once_is_never_started_again() {
        let mut r = routine();
        r.remember("A-1");
        let (take, _, _) = choose(&r, vec![ticket("A-1"), ticket("A-2")], false, 0, 0);
        assert_eq!(keys(&take), ["A-2"]);
    }

    #[test]
    fn held_tickets_wait_for_start_them_and_then_start_under_the_limits() {
        let r = Routine { held: vec![Waiting { key: "A-1".into(), title: String::new() }], ..routine() };
        let (take, held, _) = choose(&r, vec![ticket("A-1"), ticket("A-2")], false, 0, 0);
        assert_eq!(keys(&take), ["A-2"], "a new one starts; the held one does not");
        assert_eq!(held.len(), 1);
        let r = Routine {
            held: ["A-1", "A-2", "A-3"].iter().map(|k| Waiting { key: (*k).into(), title: String::new() }).collect(),
            ..routine()
        };
        let all = vec![ticket("A-1"), ticket("A-2"), ticket("A-3")];
        let (take, held, _) = choose(&r, all, true, 0, 0);
        assert_eq!(keys(&take), ["A-1", "A-2"]);
        assert_eq!(held.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["A-3"], "what did not fit stays held");
    }

    #[test]
    fn a_ticket_held_that_is_gone_from_the_tracker_is_no_longer_listed() {
        let r = Routine { held: vec![Waiting { key: "A-9".into(), title: String::new() }], ..routine() };
        let (_, held, _) = choose(&r, vec![ticket("A-1")], false, 0, 0);
        assert!(held.is_empty());
    }

    #[test]
    fn a_runs_first_message_says_whose_run_it_is_and_its_limits() {
        let r = Routine { name: "Ready tickets".into(), does: Does::Pr, ..routine() };
        let h = heading(&r, "ACME-7");
        assert!(h.starts_with("[villain-layer · routine Ready tickets]"), "{h}");
        assert!(h.contains("ACME-7 got the label `layer`"));
        assert!(h.contains("open the pull requests as drafts"));
        assert!(h.contains("call open_prs for this task 1 time(s)"));
    }

    #[test]
    fn many_started_tickets_keep_only_the_newest_five_hundred() {
        let mut r = routine();
        for i in 0..520 {
            r.remember(&format!("A-{i}"));
        }
        assert_eq!(r.started.len(), 500);
        assert_eq!(r.started.first().map(String::as_str), Some("A-20"));
    }
}
