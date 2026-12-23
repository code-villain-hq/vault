//! Watching routines' runs from the attention pass (§29): how each run
//! stands, the news it makes, and starting the routines that are due.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use code_villain_time::{Timestamp, ZonedDateTime};
use tauri::AppHandle;

use crate::messages::{self, Kind, Level, New};
use crate::pty::{Activity, PaneInfo, PaneKind};
use crate::routines::{self, Routine, Run, RunState};
use crate::target::Target;

use super::henchman_tools::{cut, last_turn};
use super::routine_tickets::Reads;
use super::routines::{new_id, start};
use super::AppState;

/// At launch, routines wait this long, so the agents Layer puts back start
/// first (ROUT-6, LOOP-11).
const HOLD: Duration = Duration::from_secs(60);
/// How much of what a run said its row shows.
const SAID: usize = 160;

/// What the attention pass keeps between passes for routines.
pub struct RoutineWatch {
    began: Instant,
    reads: Reads,
}

impl Default for RoutineWatch {
    fn default() -> Self {
        Self { began: Instant::now(), reads: Reads::default() }
    }
}

/// Panes of runs in tasks that the rest of the pass must not hear.
#[derive(Debug, Default)]
pub struct Hidden {
    /// Every live run's: its routine tells of it (ROUT-10), not twice.
    pub from_watch: HashSet<String>,
    /// A plan waiting for the user's Go on: the Henchman never says it
    /// (ROUT-21).
    pub from_henchman: HashSet<String>,
    /// Agents in tasks a quiet routine's runs made, while they do not ask:
    /// finishing or waiting tells nobody (ROUT-23).
    pub quiet: HashSet<String>,
}

/// What a run's news is about (ROUT-10, ROUT-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Asking,
    Done,
    Plan,
}

/// What a run's pane says it is doing, read before the routines are locked.
struct Seen {
    running: bool,
    activity: Activity,
    said: Option<String>,
    session: Option<String>,
}

/// How a live run stands now, and the news it makes. A run that plans
/// first waits for Go on once its turn ends (ROUT-21); one told to go on by
/// hand, in its task, goes on.
fn advance(run: &mut Run, seen: Option<&Seen>, now: Timestamp) -> Option<News> {
    if run.state == RunState::Plan {
        if seen.is_some_and(|s| s.running && s.activity == Activity::Working) {
            run.went_on = true;
            run.state = RunState::Working;
        }
        return None;
    }
    let news = step(run, seen, now)?;
    if news == News::Done && run.plan && !run.went_on {
        run.state = RunState::Plan;
        run.ended = None;
        return Some(News::Plan);
    }
    Some(news)
}

fn step(run: &mut Run, seen: Option<&Seen>, now: Timestamp) -> Option<News> {
    if run.session.is_none() {
        run.session = seen.and_then(|s| s.session.clone());
    }
    let Some(seen) = seen.filter(|s| s.running) else {
        run.state = RunState::Stopped;
        run.ended = Some(now);
        if run.said.is_empty() {
            run.said = "Its agent stopped before it finished.".into();
        }
        return None;
    };
    match seen.activity {
        Activity::Working => {
            run.worked = true;
            run.state = RunState::Working;
            None
        }
        Activity::Asking => {
            let news = run.state != RunState::Asking;
            run.state = RunState::Asking;
            news.then_some(News::Asking)
        }
        Activity::Done => finish(run, seen, now),
        Activity::Idle if run.worked => finish(run, seen, now),
        Activity::Idle => None,
    }
}

fn finish(run: &mut Run, seen: &Seen, now: Timestamp) -> Option<News> {
    run.state = RunState::Done;
    run.ended = Some(now);
    run.said = seen.said.clone().unwrap_or_default();
    Some(News::Done)
}

/// The first line of what an agent said, without its Markdown marks.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' ']).trim_end_matches(['*', ' ']))
        .find(|l| !l.is_empty())
        .unwrap_or("");
    cut(line, SAID)
}

impl RoutineWatch {
    /// One pass: watch the runs at work, read the trackers, and start the
    /// routines that are due (ROUT-5 to ROUT-7, ROUT-10, ROUT-13). `runs`
    /// are the panes in run rooms, `tasks` every other pane: a ticket's run
    /// works in its task. What the rest of the pass must not hear.
    pub fn pass(
        &mut self,
        app: &AppHandle,
        state: &AppState,
        runs: &[(PaneInfo, bool)],
        tasks: &[(PaneInfo, bool)],
        notify: bool,
    ) -> Hidden {
        let folder = state.config.folder().to_path_buf();
        let in_tasks: Vec<(String, String, Option<String>)> = routines::read(app, &folder, |all| {
            all.runs
                .iter()
                .filter(|r| r.state.live())
                .filter_map(|r| Some((r.id.clone(), r.task_id.clone()?, r.pane_id.clone())))
                .collect()
        });
        // A run's pane, or after a relaunch its task's newest agent (the
        // task's agents are put back with it).
        let mut panes: HashMap<String, &PaneInfo> = HashMap::new();
        let mut gone: HashSet<String> = HashSet::new();
        for (run, task, pane) in &in_tasks {
            let own = pane.as_deref().and_then(|id| tasks.iter().find(|(p, _)| p.id == id));
            let newest = || {
                tasks
                    .iter()
                    .filter(|(p, _)| &p.task_id == task && p.running && p.kind == PaneKind::Agent)
                    .max_by_key(|(p, _)| p.started_at)
            };
            match own.or_else(newest) {
                Some((p, _)) => {
                    panes.insert(run.clone(), p);
                }
                None if state.config.task(task).is_err() => {
                    gone.insert(run.clone());
                }
                None => {}
            }
        }
        let watched = runs.iter().map(|(p, _)| p).chain(panes.values().copied());
        let seen: HashMap<&str, Seen> = watched
            .map(|p| {
                let ended = matches!(p.activity, Activity::Done | Activity::Idle);
                let said = ended
                    .then(|| state.ptys.acp_with_bodies(&p.id, |bodies| first_line(&last_turn(bodies).0)).ok())
                    .flatten();
                let seen = Seen {
                    running: p.running,
                    activity: p.activity,
                    said,
                    session: state.ptys.session(&p.id).ok().flatten(),
                };
                (p.id.as_str(), seen)
            })
            .collect();
        let now = Timestamp::now();
        let settled = self.began.elapsed() >= HOLD;
        let (news, mut hidden) = routines::change(app, &folder, |all| {
            let names: HashMap<String, String> = all.routines.iter().map(|r| (r.id.clone(), r.name.clone())).collect();
            let quiet: HashSet<&str> = all.routines.iter().filter(|r| r.quiet).map(|r| r.id.as_str()).collect();
            let mut news = Vec::new();
            let mut hidden = Hidden::default();
            let handed: HashSet<&str> =
                all.routines.iter().filter(|r| r.quiet).flat_map(|r| r.handed.iter().map(String::as_str)).collect();
            hidden.quiet = quiet_panes(&handed, tasks);
            let quiet: HashSet<String> = quiet.into_iter().map(str::to_string).collect();
            let mut changed = false;
            for run in all.runs.iter_mut().filter(|r| r.state.live()) {
                let before = run.clone();
                if run.task_id.is_some() {
                    if gone.contains(&run.id) {
                        run.state = RunState::Stopped;
                        run.ended = Some(now);
                        run.said = "Its task is gone.".into();
                        changed = true;
                        continue;
                    }
                    match panes.get(&run.id) {
                        Some(p) => run.pane_id = Some(p.id.clone()),
                        // Its agent may still be coming back after a relaunch.
                        None if !settled || run.state == RunState::Plan => continue,
                        None => {}
                    }
                }
                let seen = run.pane_id.as_deref().and_then(|p| seen.get(p));
                if let Some(what) = advance(run, seen, now) {
                    let name = names.get(&run.routine_id).cloned().unwrap_or_default();
                    let quiet = quiet.contains(&run.routine_id);
                    news.push(Told { name, routine: run.routine_id.clone(), what, run: run.clone(), quiet });
                }
                if let (Some(_), Some(pane)) = (&run.task_id, &run.pane_id) {
                    if run.state.live() {
                        hidden.from_watch.insert(pane.clone());
                    }
                    if run.state.live() && run.plan && !run.went_on {
                        hidden.from_henchman.insert(pane.clone());
                    }
                }
                changed |= *run != before;
            }
            ((news, hidden), changed)
        });
        let news: Vec<Told> = news.into_iter().filter(told).collect();
        if !news.is_empty() {
            tell(app, &news, notify);
        }
        hidden.quiet.retain(|p| !hidden.from_watch.contains(p));
        if settled {
            self.reads.when_due(app, state);
            self.start_due(app, state, &folder);
        }
        hidden
    }

    fn start_due(&self, app: &AppHandle, state: &AppState, folder: &Path) {
        let now = ZonedDateTime::now();
        let due = routines::change(app, folder, |all| {
            let mut due = Vec::new();
            let mut skipped = Vec::new();
            let mut changed = false;
            let live: Vec<String> = all.runs.iter().filter(|r| r.state.live()).map(|r| r.routine_id.clone()).collect();
            for r in all.routines.iter_mut() {
                let before = r.last_due;
                let Some((at, late)) = routines::take_due(r, &now) else {
                    changed |= r.last_due != before;
                    continue;
                };
                changed = true;
                if r.prompt.trim().is_empty() {
                    continue;
                }
                if live.contains(&r.id) {
                    skipped.push(skip(r, at));
                } else {
                    due.push((r.id.clone(), at, late));
                }
            }
            for run in skipped {
                all.add_run(run);
            }
            (due, changed)
        });
        for (id, at, late) in due {
            if let Err(e) = start(app, state, &id, Some(at), late) {
                eprintln!("routine {id} did not start: {e}");
            }
        }
    }
}

/// A time passed while the run before was still at it (ROUT-7).
fn skip(r: &Routine, at: Timestamp) -> Run {
    let now = Timestamp::now();
    Run {
        id: new_id(),
        routine_id: r.id.clone(),
        due: Some(at),
        started: now,
        caught_up: false,
        room: String::new(),
        pane_id: None,
        session: None,
        state: RunState::Skipped,
        worked: false,
        said: "The run before was still at work.".into(),
        ended: Some(now),
        ..Default::default()
    }
}

/// A run's news, for the message center and a banner.
struct Told {
    name: String,
    routine: String,
    what: News,
    run: Run,
    /// Its routine tells only when it needs the user (ROUT-23).
    quiet: bool,
}

/// Whether news reaches the user: a quiet routine's finished run does not;
/// one asking, or a plan waiting for Go on, still does (ROUT-23).
fn told(t: &Told) -> bool {
    !(t.quiet && t.what == News::Done)
}

/// The agents in `handed` tasks that are not asking (ROUT-23).
fn quiet_panes(handed: &HashSet<&str>, tasks: &[(PaneInfo, bool)]) -> HashSet<String> {
    tasks
        .iter()
        .filter(|(p, _)| handed.contains(p.task_id.as_str()) && p.activity != Activity::Asking)
        .map(|(p, _)| p.id.clone())
        .collect()
}

/// Into the message center always, as banners while the window is away and
/// the switch is on (ROUT-10, ROUT-21), whether or not the Henchman runs.
/// Each opens its routine.
fn tell(app: &AppHandle, news: &[Told], notify: bool) {
    let lines: Vec<(String, String, String, Level)> = news
        .iter()
        .map(|t| {
            let said = t.run.said.clone();
            let body = match (t.what, said.is_empty()) {
                (News::Asking, _) => "is asking for your permission".to_string(),
                (News::Plan, true) => "Plan ready: it waits for your Go on".to_string(),
                (News::Plan, false) => format!("Plan ready: {said}"),
                (News::Done, true) => "has finished".to_string(),
                (News::Done, false) => said,
            };
            let body = match &t.run.ticket {
                Some(key) => format!("{key}: {body}"),
                None => body,
            };
            let level = if t.what == News::Done { Level::Success } else { Level::Info };
            (t.name.clone(), body, Target::Routine(&t.routine).to_string(), level)
        })
        .collect();
    messages::record_all(
        app,
        lines
            .iter()
            .map(|(title, body, target, level)| New {
                kind: Kind::Agent,
                level: *level,
                title: title.clone(),
                body: body.clone(),
                target: Some(target.clone()),
            })
            .collect(),
    );
    if notify {
        for (title, body, target, _) in lines {
            let _ = super::banner(app, title, body, target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> Run {
        Run {
            id: "a".into(),
            routine_id: "r1".into(),
            due: None,
            started: Timestamp::now(),
            caught_up: false,
            room: "/x".into(),
            pane_id: Some("p1".into()),
            session: None,
            state: RunState::Working,
            worked: false,
            said: String::new(),
            ended: None,
            ..Default::default()
        }
    }

    fn seen(activity: Activity) -> Seen {
        Seen { running: true, activity, said: Some("Nothing needs you.".into()), session: Some("s1".into()) }
    }

    #[test]
    fn a_run_quiet_before_it_has_worked_is_still_starting() {
        let mut r = run();
        assert_eq!(advance(&mut r, Some(&seen(Activity::Idle)), Timestamp::now()), None);
        assert_eq!(r.state, RunState::Working);
        assert_eq!(r.session.as_deref(), Some("s1"), "its conversation is kept as soon as it has one");
    }

    #[test]
    fn a_run_that_worked_and_went_quiet_is_done_with_what_it_said() {
        let mut r = run();
        advance(&mut r, Some(&seen(Activity::Working)), Timestamp::now());
        assert_eq!(advance(&mut r, Some(&seen(Activity::Idle)), Timestamp::now()), Some(News::Done));
        assert_eq!(r.state, RunState::Done);
        assert_eq!(r.said, "Nothing needs you.");
        assert!(r.ended.is_some());
    }

    #[test]
    fn a_run_that_asks_is_news_once() {
        let mut r = run();
        assert_eq!(advance(&mut r, Some(&seen(Activity::Asking)), Timestamp::now()), Some(News::Asking));
        assert_eq!(advance(&mut r, Some(&seen(Activity::Asking)), Timestamp::now()), None);
        assert_eq!(r.state, RunState::Asking);
    }

    #[test]
    fn a_run_whose_pane_has_gone_is_stopped() {
        let mut r = run();
        assert_eq!(advance(&mut r, None, Timestamp::now()), None);
        assert_eq!(r.state, RunState::Stopped);
        assert!(!r.said.is_empty());
    }

    #[test]
    fn a_run_that_plans_first_waits_for_go_on_when_its_turn_ends() {
        let mut r = Run { plan: true, task_id: Some("t1".into()), ..run() };
        advance(&mut r, Some(&seen(Activity::Working)), Timestamp::now());
        assert_eq!(advance(&mut r, Some(&seen(Activity::Idle)), Timestamp::now()), Some(News::Plan));
        assert_eq!(r.state, RunState::Plan);
        assert!(r.state.live(), "it counts as at work");
        assert_eq!(advance(&mut r, Some(&seen(Activity::Idle)), Timestamp::now()), None, "news once");
        assert_eq!(r.state, RunState::Plan);
    }

    #[test]
    fn a_plan_told_to_go_on_by_hand_goes_on_and_then_finishes_as_done() {
        let mut r = Run { plan: true, state: RunState::Plan, worked: true, ..run() };
        advance(&mut r, Some(&seen(Activity::Working)), Timestamp::now());
        assert_eq!((r.state, r.went_on), (RunState::Working, true));
        assert_eq!(advance(&mut r, Some(&seen(Activity::Idle)), Timestamp::now()), Some(News::Done));
        assert_eq!(r.state, RunState::Done);
    }

    #[test]
    fn a_quiet_routines_finished_run_tells_nobody_but_one_that_asks_still_does() {
        let t = |what, quiet| Told { name: "Dependabot".into(), routine: "r1".into(), what, run: run(), quiet };
        assert!(!told(&t(News::Done, true)));
        assert!(told(&t(News::Asking, true)));
        assert!(told(&t(News::Plan, true)));
        assert!(told(&t(News::Done, false)), "a routine that is not quiet tells as before");
    }

    #[test]
    fn the_agents_of_a_quiet_routines_tasks_are_heard_only_when_they_ask() {
        let now = Timestamp::now();
        let pane = |id: &str, task: &str, activity| PaneInfo {
            id: id.into(),
            task_id: task.into(),
            checkout_id: None,
            kind: PaneKind::Agent,
            title: "Claude Code".into(),
            agent_id: Some("claude".into()),
            cwd: "/tmp".into(),
            running: true,
            exit_code: None,
            started_at: now,
            last_output_at: now,
            notice: None,
            stuck: None,
            activity,
            activity_since: now,
            topic: None,
            acp: false,
            loop_said: None,
            hand_back: None,
            held: false,
            spared: None,
        };
        let tasks = [
            (pane("done", "fix", Activity::Done), false),
            (pane("asks", "fix", Activity::Asking), false),
            (pane("other", "mine", Activity::Done), false),
        ];
        let quiet = quiet_panes(&HashSet::from(["fix"]), &tasks);
        assert_eq!(quiet, HashSet::from(["done".to_string()]));
    }

    #[test]
    fn a_runs_row_shows_the_first_line_it_said_without_markdown() {
        assert_eq!(first_line("\n## **3 need you**\n- LAY-212"), "3 need you");
    }
}
