//! Routines (§29): the window's commands, and starting and watching runs
//! from the attention pass. When a routine is due and what is kept of it
//! is `crate::routines`.

use std::path::{Path, PathBuf};

use code_villain_time::{Timestamp, ZonedDateTime};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::agents;
use crate::config::HenchmanAgent;
use crate::error::{Error, Result};
use crate::pty::PaneInfo;
use crate::routines::{self, Does, Every, Limits, Routine, Routines, Run, RunState, Starts, View};

use super::acp_panes::{self, Start};
use super::panes::{Resume, CHAT_TASK_ID};
use super::AppState;

/// Where every run's room is: `_chat/routines/<routine>/<run>` (ROUT-4).
fn rooms(state: &AppState) -> PathBuf {
    state.config.worktree_root().join("_chat").join("routines")
}

/// Whether a pane's folder is a routine run's. By path, not by creating it:
/// this is asked of every pane in every pass.
pub(crate) fn is_run_room(state: &AppState, cwd: &str) -> bool {
    Path::new(cwd).starts_with(rooms(state))
}

/// The agent a run in `cwd`, or a ticket's run in `task`, was started
/// with, to open it on its routine's model and effort (ROUT-4); none for
/// any other agent.
pub(crate) fn run_agent(app: &AppHandle, state: &AppState, task: &str, cwd: &str) -> Option<HenchmanAgent> {
    let id = match room_routine(state, cwd) {
        Some(routine) => routine,
        None if task != CHAT_TASK_ID => {
            routines::read(app, state.config.folder(), |all| all.task_run(task).map(|r| r.routine_id.clone()))?
        }
        None => return None,
    };
    routines::read(app, state.config.folder(), |all| all.routines.iter().find(|r| r.id == id).map(|r| r.agent.clone()))
}

/// The routine whose run works in `cwd`, a run's room.
pub(crate) fn room_routine(state: &AppState, cwd: &str) -> Option<String> {
    let routine = Path::new(cwd).strip_prefix(rooms(state)).ok()?.components().next()?;
    Some(routine.as_os_str().to_string_lossy().to_string())
}

pub(super) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()[..8].to_string()
}

/// Open a run's conversation in `room`: new with the routine's prompt, or
/// picked up where it ended (ROUT-9).
fn open(app: &AppHandle, state: &AppState, routine: &Routine, room: &Path, resume: Resume) -> Result<PaneInfo> {
    let id = &routine.agent.agent_id;
    let def = agents::find(id)
        .filter(|d| d.acp.is_some())
        .ok_or_else(|| Error::NotFound(format!("{id}, an agent that runs as a conversation")))?;
    std::fs::create_dir_all(room)?;
    // Best effort, as for any chat: no context file is no reason not to run.
    if super::panes::write_chat_context(state, room).is_ok() {
        let _ = say_it_is_a_run(room, routine);
    }
    let _ = crate::mcp::write_config(room);
    let start = Start {
        task_id: CHAT_TASK_ID.to_string(),
        checkout_id: None,
        cwd: room.to_string_lossy().to_string(),
        title: routine.name.clone(),
        prompt: (resume == Resume::No).then(|| routine.prompt.clone()),
        resume,
        env: Vec::new(),
    };
    acp_panes::start(app, state, def, start)
}

/// Add to a run's context that it is one (ROUT-4). With only a chat's
/// context, a run asked to "handle this automatically" offered to make a
/// routine for it, from inside that routine.
fn say_it_is_a_run(room: &Path, routine: &Routine) -> Result<()> {
    let more = run_context(routine);
    for file in ["CLAUDE.md", "AGENTS.md"] {
        let path = room.join(file);
        let mut md = std::fs::read_to_string(&path)?;
        md.push_str(&more);
        std::fs::write(&path, md)?;
    }
    Ok(())
}

fn run_context(routine: &Routine) -> String {
    format!(
        concat!(
            "\n## This chat is a routine's run\n\n",
            "You are a run of the routine **{name}** (id `{id}`), which Layer asks {when}{off}. ",
            "Its prompt was your first message. The user reads this run on the routine's page ",
            "and may answer here.\n\n",
            "Doing something automatically or every time means changing this routine: its ",
            "prompt, its schedule or its agent, with `update_routine` on id `{id}`, after the ",
            "user agrees. Don't offer to make a routine for what this one already does.\n",
            "{quiet}",
        ),
        name = routine.name,
        id = routine.id,
        when = schedule(routine),
        off = if routine.on { "" } else { " (it is turned off now)" },
        quiet = if routine.quiet { QUIET } else { "" },
    )
}

/// For a routine that tells only when it needs the user (ROUT-23): the run,
/// and every agent it hands a task to.
pub(crate) const QUIET: &str = concat!(
    "\nThis routine works end to end and tells the user only when it needs them. What ",
    "you reply is kept for them to read later; nobody is told of it. When the work cannot go on without ",
    "the user (a decision only they can make, access you lack, something you tried and ",
    "could not fix), call `routine_needs_you` with why, once. Never for news or a summary.\n",
);

/// When a routine runs, in words.
fn schedule(r: &Routine) -> String {
    const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    match r.every {
        Every::Hourly => format!("every hour at minute {}", r.at.rsplit(':').next().unwrap_or("00")),
        Every::Daily => format!("every day at {}", r.at),
        Every::Weekdays => format!("every weekday at {}", r.at),
        Every::Weekly => format!("every {} at {}", DAYS.get(r.weekday as usize).unwrap_or(&"Monday"), r.at),
    }
}

/// Start a run of routine `id`. One that cannot start is recorded as
/// failed, with why (ROUT-7); the finished runs before it are closed
/// (ROUT-9).
pub(crate) fn start(
    app: &AppHandle,
    state: &AppState,
    id: &str,
    due: Option<Timestamp>,
    caught_up: bool,
) -> Result<Run> {
    let folder = state.config.folder().to_path_buf();
    let (routine, live) = routines::read(app, &folder, |all| {
        (all.routines.iter().find(|r| r.id == id).cloned(), all.live_run(id).is_some())
    });
    let routine = routine.ok_or_else(|| Error::NotFound(format!("routine {id}")))?;
    if live {
        return Err(Error::Other(format!("{} is still running: its run is at the top of the list.", routine.name)));
    }
    if routine.prompt.trim().is_empty() {
        return Err(Error::Other(format!("Write what {} asks first.", routine.name)));
    }
    let run_id = new_id();
    let room = rooms(state).join(&routine.id).join(&run_id);
    let mut run = Run {
        id: run_id,
        routine_id: routine.id.clone(),
        due,
        started: Timestamp::now(),
        caught_up,
        room: room.to_string_lossy().to_string(),
        pane_id: None,
        session: None,
        state: RunState::Working,
        worked: false,
        said: String::new(),
        ended: None,
        ..Default::default()
    };
    match open(app, state, &routine, &room, Resume::No) {
        Ok(pane) => {
            run.pane_id = Some(pane.id.clone());
            let _ = app.emit("pty:activity", &pane.id);
        }
        Err(e) => {
            run.state = RunState::Failed;
            run.said = e.to_string();
            run.ended = Some(Timestamp::now());
        }
    }
    let finished = routines::change(app, &folder, |all| {
        let mut finished = Vec::new();
        for r in all.runs.iter_mut().filter(|r| r.routine_id == routine.id && !r.state.live()) {
            finished.extend(r.pane_id.take());
        }
        all.add_run(run.clone());
        (finished, true)
    });
    close_later(app, finished);
    Ok(run)
}

/// Close panes off the caller's thread: stopping an agent waits for it to
/// save, and the attention pass and the window must not.
fn close_later(app: &AppHandle, panes: Vec<String>) {
    if panes.is_empty() {
        return;
    }
    let app = app.clone();
    let close = move || {
        let state = app.state::<AppState>();
        for id in panes {
            let _ = state.ptys.close(&id);
            let _ = app.emit("pty:activity", &id);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("routine-close".into()).spawn(close) {
        eprintln!("a routine's finished runs could not be closed: {e}");
    }
}

/// Every routine and every run kept (ROUT-1, ROUT-8).
#[tauri::command]
pub async fn routines_list(app: AppHandle) -> Result<View> {
    let handle = app.clone();
    super::blocking(app, move |state| Ok(routines::read(&handle, state.config.folder(), Routines::view))).await
}

/// A new routine, on, every day at 08:00, with the Henchman's agent; it
/// waits for its first time (ROUT-5). Its id.
#[tauri::command]
pub async fn routine_create(app: AppHandle) -> Result<String> {
    let handle = app.clone();
    super::blocking(app, move |state| create(&handle, state, RoutinePatch::default())).await
}

/// A new routine with `fields` over those defaults, refused whole when one
/// is wrong (ROUT-2, ROUT-11). Its id.
pub(crate) fn create(app: &AppHandle, state: &AppState, fields: RoutinePatch) -> Result<String> {
    check_agent(&fields)?;
    let agent = state.config.with(|c| c.henchman.agent.clone());
    let id = new_id();
    let mut routine = Routine { id: id.clone(), name: "New routine".into(), agent, ..Default::default() };
    routines::settle(&mut routine, &ZonedDateTime::now());
    apply(&mut routine, fields, &ZonedDateTime::now())?;
    routines::change(app, state.config.folder(), |all| {
        all.routines.push(routine);
        ((), true)
    });
    Ok(id)
}

/// What changed on a routine's page; a field left out stays.
#[derive(Debug, Default, Deserialize)]
pub struct RoutinePatch {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub every: Option<Every>,
    pub at: Option<String>,
    pub weekday: Option<u8>,
    pub agent_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub on: Option<bool>,
    pub starts: Option<Starts>,
    pub project: Option<String>,
    pub label: Option<String>,
    pub does: Option<Does>,
    pub limits: Option<Limits>,
    pub quiet: Option<bool>,
}

impl RoutinePatch {
    /// Whether it lets `r` act while nobody watches where it did not: turns
    /// on a routine on a ticket, or raises a limit. Through an agent, that
    /// needs the user's yes (ROUT-11).
    pub(crate) fn needs_yes(&self, r: &Routine) -> bool {
        let starts = self.starts.unwrap_or(r.starts);
        let turns_on = self.on == Some(true) && (!r.on || r.starts != starts);
        (starts == Starts::Ticket && turns_on) || self.limits.is_some_and(|l| l.raises(&r.limits))
    }
}

/// Change a routine (ROUT-2). Another time, or turning it on, waits for
/// the next time rather than running for one already past (ROUT-5).
#[tauri::command]
pub async fn routine_update(app: AppHandle, id: String, patch: RoutinePatch) -> Result<()> {
    let handle = app.clone();
    super::blocking(app, move |state| update(&handle, state, &id, patch)).await
}

pub(crate) fn update(app: &AppHandle, state: &AppState, id: &str, patch: RoutinePatch) -> Result<()> {
    check_agent(&patch)?;
    routines::change(app, state.config.folder(), |all| {
        let Some(r) = all.routine_mut(id) else {
            return (Err(Error::NotFound(format!("routine {id}"))), false);
        };
        let out = apply(r, patch, &ZonedDateTime::now());
        let ok = out.is_ok();
        (out, ok)
    })
}

fn check_agent(patch: &RoutinePatch) -> Result<()> {
    if let Some(agent) = &patch.agent_id {
        agents::find(agent)
            .filter(|d| d.acp.is_some())
            .ok_or_else(|| Error::Other(format!("{agent} does not run as a conversation (ACP).")))?;
    }
    Ok(())
}

fn apply(r: &mut Routine, patch: RoutinePatch, now: &ZonedDateTime) -> Result<()> {
    // Every field is checked before any is changed: a refused change
    // leaves the routine as it was.
    if let Some(label) = patch.label.as_deref().filter(|l| !l.trim().is_empty()) {
        crate::tickets::check_label(label)?;
    }
    if patch.limits.is_some_and(|l| !l.within()) {
        return Err(Error::Other(format!("A limit is a number from 0 to {}.", routines::LIMIT_MAX)));
    }
    let mut next = r.clone();
    tickets_part(&mut next, &patch)?;
    let name = patch.name.as_deref().map(str::trim);
    if name.is_some_and(str::is_empty) {
        return Err(Error::Other("A routine needs a name.".into()));
    }
    if patch.at.as_deref().is_some_and(|at| routines::parse_at(at).is_none()) {
        return Err(Error::Other("A time is hours and minutes, as 08:00.".into()));
    }
    if patch.weekday.is_some_and(|d| d > 6) {
        return Err(Error::Other("A week has seven days.".into()));
    }
    *r = next;
    if let Some(name) = name {
        r.name = name.to_string();
    }
    if let Some(prompt) = patch.prompt {
        r.prompt = prompt;
    }
    let was = (r.every, r.at.clone(), r.weekday, r.on);
    r.every = patch.every.unwrap_or(r.every);
    r.at = patch.at.map(|a| a.trim().to_string()).unwrap_or_else(|| r.at.clone());
    r.weekday = patch.weekday.unwrap_or(r.weekday);
    r.on = patch.on.unwrap_or(r.on);
    r.quiet = patch.quiet.unwrap_or(r.quiet);
    if let Some(agent) = patch.agent_id {
        // Another agent's models and efforts are its own: back to it deciding.
        if agent != r.agent.agent_id {
            r.agent.model.clear();
            r.agent.effort.clear();
        }
        r.agent.agent_id = agent;
    }
    if let Some(model) = patch.model {
        r.agent.model = model;
    }
    if let Some(effort) = patch.effort {
        r.agent.effort = effort;
    }
    if was != (r.every, r.at.clone(), r.weekday, r.on) {
        routines::settle(r, now);
    }
    Ok(())
}

/// What a routine on a ticket reads and does (ROUT-12 to ROUT-14, ROUT-18).
/// One switched to tickets is made off: its project and label come first.
/// Turned on, or pointed at another project or label, its next read is a
/// snapshot: the tickets already there wait for Start them (ROUT-13).
fn tickets_part(r: &mut Routine, patch: &RoutinePatch) -> Result<()> {
    let was = (r.starts, r.on, r.project.clone(), r.label.clone());
    if let Some(starts) = patch.starts {
        if starts != r.starts {
            r.on = starts == Starts::Schedule && r.on;
        }
        r.starts = starts;
    }
    if let Some(project) = &patch.project {
        r.project = project.trim().to_string();
    }
    if let Some(label) = &patch.label {
        r.label = label.trim().to_string();
    }
    r.does = patch.does.unwrap_or(r.does);
    r.limits = patch.limits.unwrap_or(r.limits);
    if r.starts != Starts::Ticket {
        return Ok(());
    }
    // `on` is the patch's, as `apply` sets it after this.
    let on = patch.on.unwrap_or(r.on);
    if on && (r.project.is_empty() || r.label.is_empty()) {
        return Err(Error::Other("Name the project and the label first: they say which tickets it starts.".into()));
    }
    if on && (!was.1 || was.0 != Starts::Ticket || was.2 != r.project || was.3 != r.label) {
        r.fresh = true;
        r.held.clear();
        r.waiting.clear();
        r.more = false;
        r.read_error.clear();
    }
    Ok(())
}

/// Delete a routine and its runs, stopping one still at work (ROUT-2).
#[tauri::command]
pub async fn routine_delete(app: AppHandle, id: String) -> Result<()> {
    let handle = app.clone();
    super::blocking(app, move |state| delete(&handle, state, &id)).await
}

pub(crate) fn delete(app: &AppHandle, state: &AppState, id: &str) -> Result<()> {
    let gone = routines::change(app, state.config.folder(), |all| {
        if all.routine_mut(id).is_none() {
            return (None, false);
        }
        let panes: Vec<String> =
            all.runs.iter().filter(|r| r.routine_id == id).filter_map(|r| r.pane_id.clone()).collect();
        all.routines.retain(|r| r.id != id);
        all.runs.retain(|r| r.routine_id != id);
        (Some(panes), true)
    });
    let panes = gone.ok_or_else(|| Error::NotFound(format!("routine {id}")))?;
    for pane in panes {
        let _ = state.ptys.close(&pane);
        let _ = app.emit("pty:activity", &pane);
    }
    // Its id is one Layer made, so this is a folder of its own.
    let _ = std::fs::remove_dir_all(rooms(state).join(id));
    Ok(())
}

/// Run a routine now, whatever its schedule (ROUT-5).
#[tauri::command]
pub async fn routine_run_now(app: AppHandle, id: String) -> Result<Run> {
    let handle = app.clone();
    super::blocking(app, move |state| start(&handle, state, &id, None, false)).await
}

/// A run's conversation, opened again on it where its pane has gone
/// (ROUT-9).
#[tauri::command]
pub async fn routine_open_run(app: AppHandle, run_id: String) -> Result<PaneInfo> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        let folder = state.config.folder().to_path_buf();
        let (run, routine) = routines::read(&handle, &folder, |all| {
            let run = all.runs.iter().find(|r| r.id == run_id).cloned();
            let routine = run.as_ref().and_then(|run| all.routines.iter().find(|r| r.id == run.routine_id).cloned());
            (run, routine)
        });
        let (run, routine) = run.zip(routine).ok_or_else(|| Error::NotFound(format!("run {run_id}")))?;
        if let Some(pane) = &run.pane_id {
            match state.ptys.info(pane) {
                Ok(info) if info.running => return Ok(info),
                Ok(_) => {
                    let _ = state.ptys.close(pane);
                }
                Err(_) => {}
            }
        }
        if run.room.is_empty() {
            return Err(Error::Other("This run never started, so it has no conversation.".into()));
        }
        let resume = Resume::Restart { cwd: run.room.clone(), session: run.session.clone() };
        let pane = open(&handle, state, &routine, Path::new(&run.room), resume)?;
        routines::change(&handle, &folder, |all| match all.run_mut(&run_id) {
            Some(r) => {
                r.pane_id = Some(pane.id.clone());
                ((), true)
            }
            None => ((), false),
        });
        let _ = handle.emit("pty:activity", &pane.id);
        Ok(pane)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_routines_run_is_told_to_reach_the_user_only_through_routine_needs_you() {
        let r = Routine { name: "Dependabot".into(), quiet: true, ..Default::default() };
        assert!(run_context(&r).contains("`routine_needs_you`"));
        let loud = Routine { quiet: false, ..r };
        assert!(!run_context(&loud).contains("routine_needs_you"));
    }

    #[test]
    fn another_time_waits_for_the_next_one_but_a_new_prompt_changes_nothing_else() {
        let now = ZonedDateTime::now();
        let mut r = Routine { id: "r1".into(), last_due: None, ..Default::default() };
        apply(&mut r, RoutinePatch { prompt: Some("Brief me.".into()), ..Default::default() }, &now).unwrap();
        assert_eq!(r.last_due, None, "the schedule did not change");
        apply(&mut r, RoutinePatch { every: Some(Every::Hourly), ..Default::default() }, &now).unwrap();
        assert!(r.last_due.is_some());
        assert!(routines::take_due(&mut r, &now).is_none(), "no run for a time already past");
    }

    #[test]
    fn choosing_another_agent_leaves_its_model_and_effort_to_it() {
        let now = ZonedDateTime::now();
        let mut r = Routine::default();
        apply(&mut r, RoutinePatch { agent_id: Some("copilot".into()), ..Default::default() }, &now).unwrap();
        assert_eq!((r.agent.model.as_str(), r.agent.effort.as_str()), ("", ""));
    }

    #[test]
    fn a_bad_time_or_an_empty_name_is_refused() {
        let now = ZonedDateTime::now();
        let mut r = Routine::default();
        assert!(apply(&mut r, RoutinePatch { at: Some("8 am".into()), ..Default::default() }, &now).is_err());
        assert!(apply(&mut r, RoutinePatch { name: Some("  ".into()), ..Default::default() }, &now).is_err());
        assert_eq!(r.at, "08:00");
    }

    #[test]
    fn a_run_is_told_it_is_its_routines_run_and_to_change_that_routine() {
        let room = std::env::temp_dir().join(format!("vl-run-context-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&room).unwrap();
        std::fs::write(room.join("CLAUDE.md"), "# Layer\n").unwrap();
        std::fs::write(room.join("AGENTS.md"), "# Layer\n").unwrap();
        let r = Routine {
            id: "r1".into(),
            name: "Daily Dependabot check".into(),
            every: Every::Weekly,
            weekday: 5,
            at: "08:07".into(),
            ..Default::default()
        };
        say_it_is_a_run(&room, &r).unwrap();
        for file in ["CLAUDE.md", "AGENTS.md"] {
            let md = std::fs::read_to_string(room.join(file)).unwrap();
            assert!(md.starts_with("# Layer\n"), "the chat's context stays");
            assert!(md.contains("**Daily Dependabot check** (id `r1`), which Layer asks every Saturday at 08:07."));
            assert!(md.contains("`update_routine` on id `r1`"));
        }
        let _ = std::fs::remove_dir_all(&room);
    }

    #[test]
    fn an_hourly_routine_says_its_minute() {
        let r = Routine { every: Every::Hourly, at: "08:15".into(), ..Default::default() };
        assert_eq!(schedule(&r), "every hour at minute 15");
    }
}
