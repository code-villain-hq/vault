//! Routines (§29): prompts asked on a schedule, each run a new chat. This
//! is when a routine is due and what is kept of it, in `routines.json`
//! beside the config (ROUT-3); `commands/routines.rs` starts and watches
//! the runs.
//!
//! Times are the Mac's own clock: "weekdays at 08:00" means 08:00 where the
//! user is, through a change to summer time too.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use code_villain_time::jiff::tz::AmbiguousOffset;
use code_villain_time::{civil, SignedDuration, Span, TimeZone, Timestamp, ZonedDateTime};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime};

use crate::config::HenchmanAgent;

/// Runs kept per routine (ROUT-8).
const RUNS_KEPT: usize = 30;
/// Tickets a routine remembers starting (ROUT-14).
const STARTED_KEPT: usize = 500;
/// How many of the tasks its runs handed work to a routine keeps (ROUT-23).
const HANDED_KEPT: usize = 30;
/// A run started this long after its time caught up (ROUT-6): Layer was
/// closed or the Mac asleep. Under it, the pass was only a few seconds late.
const LATE_AFTER: SignedDuration = SignedDuration::from_mins(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    Hourly,
    #[default]
    Daily,
    Weekdays,
    Weekly,
}

/// What starts a routine (ROUT-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Starts {
    #[default]
    Schedule,
    Ticket,
}

/// What a routine on a ticket does with it (ROUT-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// Plan, then ask you: it stops once the spec is ready.
    #[default]
    Plan,
    /// Straight to a pull request, as a draft.
    Pr,
}

/// What a routine may do on its own (ROUT-18). Each is 0 to 20.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Runs working, asking or waiting for Go on.
    pub at_once: u32,
    /// Runs started a day, on the Mac's clock.
    pub per_day: u32,
    /// `open_prs` calls, each run; each opens its task's drafts.
    pub prs: u32,
    /// Tickets it files, each run.
    pub tickets: u32,
    /// Comments, each run, on its own ticket and pull requests.
    pub comments: u32,
    /// `slack_post` calls, each run, to the channel set in Settings → Slack.
    pub slack: u32,
}

/// The highest any limit goes (ROUT-18).
pub const LIMIT_MAX: u32 = 20;

impl Default for Limits {
    /// A routine on a ticket's.
    fn default() -> Self {
        Self { at_once: 2, per_day: 6, prs: 1, tickets: 0, comments: 3, slack: 0 }
    }
}

impl Limits {
    pub fn within(&self) -> bool {
        [self.at_once, self.per_day, self.prs, self.tickets, self.comments, self.slack].iter().all(|n| *n <= LIMIT_MAX)
    }

    /// Whether any is higher than in `was`: through an agent, that needs
    /// the user's yes (ROUT-11).
    pub fn raises(&self, was: &Limits) -> bool {
        self.at_once > was.at_once
            || self.per_day > was.per_day
            || self.prs > was.prs
            || self.tickets > was.tickets
            || self.comments > was.comments
            || self.slack > was.slack
    }
}

/// A ticket as a routine's page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub key: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routine {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub every: Every,
    /// "HH:MM"; hourly reads only the minutes.
    pub at: String,
    /// Weekly's day, 0 for Monday to 6 for Sunday.
    pub weekday: u8,
    /// Who runs it, on what model and effort, as for the Henchman (HEN-15).
    pub agent: HenchmanAgent,
    pub on: bool,
    /// The newest time it was due that has been dealt with: run, skipped,
    /// or passed while it was off or being made (ROUT-5).
    pub last_due: Option<Timestamp>,
    pub starts: Starts,
    /// On a ticket: the tracker's project (a Jira project key, or a
    /// workspace repository as `owner/name`) and the label (ROUT-13).
    pub project: String,
    pub label: String,
    pub does: Does,
    pub limits: Limits,
    /// Tickets it started, newest last, so each starts once (ROUT-14).
    pub started: Vec<String>,
    /// Tickets that had the label when it was turned on or pointed
    /// elsewhere: listed with Start them, never started on their own.
    pub held: Vec<Waiting>,
    /// Its tickets past its limits on the last read, oldest first.
    pub waiting: Vec<Waiting>,
    /// The last read found more than it reads at once.
    pub more: bool,
    pub read_at: Option<Timestamp>,
    /// Why the last read failed; empty when it worked.
    pub read_error: String,
    /// The next read is a snapshot for `held`, not tickets to start.
    pub fresh: bool,
    /// Only when it needs me: finished runs, and the agents of the tasks
    /// they handed work to, tell nobody (ROUT-23).
    pub quiet: bool,
    /// Tasks its runs made with `create_task`, newest last: their agents
    /// answer to it (ROUT-23, MCP-7).
    pub handed: Vec<String>,
}

impl Routine {
    /// Remember a ticket started, keeping only the newest.
    pub fn remember(&mut self, key: &str) {
        self.started.retain(|k| k != key);
        self.started.push(key.to_string());
        let over = self.started.len().saturating_sub(STARTED_KEPT);
        self.started.drain(..over);
    }

    /// Remember a task one of its runs handed work to, keeping the newest.
    pub fn hand(&mut self, task: &str) {
        self.handed.retain(|t| t != task);
        self.handed.push(task.to_string());
        let over = self.handed.len().saturating_sub(HANDED_KEPT);
        self.handed.drain(..over);
    }
}

impl Default for Routine {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            prompt: String::new(),
            every: Every::Daily,
            at: "08:00".into(),
            weekday: 0,
            agent: HenchmanAgent::default(),
            on: true,
            last_due: None,
            starts: Starts::Schedule,
            project: String::new(),
            label: String::new(),
            does: Does::Plan,
            limits: Limits::default(),
            started: Vec::new(),
            held: Vec::new(),
            waiting: Vec::new(),
            more: false,
            read_at: None,
            read_error: String::new(),
            fresh: false,
            quiet: false,
            handed: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    #[default]
    Working,
    Asking,
    /// Its spec is ready; it waits for the user's Go on (ROUT-21).
    Plan,
    Done,
    /// Someone else had the ticket by the time it was read again (ROUT-14).
    Taken,
    Stopped,
    Skipped,
    Failed,
}

impl RunState {
    /// Still at it: a new time is skipped (ROUT-7) and its pane stays.
    pub fn live(self) -> bool {
        matches!(self, RunState::Working | RunState::Asking | RunState::Plan)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub routine_id: String,
    /// The time it was due at; none for Run now.
    #[serde(default)]
    pub due: Option<Timestamp>,
    pub started: Timestamp,
    #[serde(default)]
    pub caught_up: bool,
    /// Its chat's folder, which its conversation is kept by (CHAT-1).
    #[serde(default)]
    pub room: String,
    #[serde(default)]
    pub pane_id: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    pub state: RunState,
    /// It has been seen working, so going quiet is finishing, not starting.
    #[serde(default)]
    pub worked: bool,
    /// The first line of what its agent last said, or why it did not run.
    #[serde(default)]
    pub said: String,
    #[serde(default)]
    pub ended: Option<Timestamp>,
    /// On a ticket: its key and title, and the task it started (ROUT-20).
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub task_id: Option<String>,
    /// It plans first, and the user said Go on (ROUT-21).
    #[serde(default)]
    pub plan: bool,
    #[serde(default)]
    pub went_on: bool,
    /// What it did on its own, against its routine's limits (ROUT-18).
    #[serde(default)]
    pub used: Used,
}

/// A run's outward steps so far (ROUT-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Used {
    pub prs: u32,
    pub tickets: u32,
    pub comments: u32,
    pub slack: u32,
}

/// What `routines.json` holds.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routines {
    #[serde(default)]
    pub routines: Vec<Routine>,
    /// Newest first.
    #[serde(default)]
    pub runs: Vec<Run>,
}

/// A routine as the window shows it: with when it runs next.
#[derive(Debug, Clone, Serialize)]
pub struct RoutineView {
    #[serde(flatten)]
    pub routine: Routine,
    pub next: Option<Timestamp>,
}

/// What the window is sent: every routine and every run kept.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub routines: Vec<RoutineView>,
    pub runs: Vec<Run>,
}

impl Routines {
    pub fn view(&self) -> View {
        let now = ZonedDateTime::now();
        let routines = self
            .routines
            .iter()
            .map(|r| RoutineView {
                routine: r.clone(),
                next: r.on.then(|| next_due(r, &now)).flatten().map(|t| t.timestamp().into()),
            })
            .collect();
        View { routines, runs: self.runs.clone() }
    }

    pub fn routine_mut(&mut self, id: &str) -> Option<&mut Routine> {
        self.routines.iter_mut().find(|r| r.id == id)
    }

    pub fn run_mut(&mut self, id: &str) -> Option<&mut Run> {
        self.runs.iter_mut().find(|r| r.id == id)
    }

    /// The routine's run still at work, if any (ROUT-7).
    pub fn live_run(&self, routine: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.routine_id == routine && r.state.live())
    }

    /// Record a run, newest first, keeping only the newest of its routine's.
    pub fn add_run(&mut self, run: Run) {
        let routine = run.routine_id.clone();
        self.runs.insert(0, run);
        let mut seen = 0;
        self.runs.retain(|r| {
            if r.routine_id != routine {
                return true;
            }
            seen += 1;
            seen <= RUNS_KEPT
        });
    }

    /// The live run that works in `task`, if a routine started it.
    pub fn task_run(&self, task: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.state.live() && r.task_id.as_deref() == Some(task))
    }

    /// Runs left at work by a Layer that quit: nothing watches them now,
    /// and they are not put back at launch (ROUT-4, ROUT-9). A run in a
    /// task stays as it was: its task's agent is put back with the task,
    /// and the pass finds it again.
    fn stop_left_over(&mut self) {
        let now = Timestamp::now();
        for run in self.runs.iter_mut().filter(|r| r.state.live()) {
            if run.task_id.is_some() {
                run.pane_id = None;
                continue;
            }
            run.state = RunState::Stopped;
            run.pane_id = None;
            run.ended.get_or_insert(now);
            if run.said.is_empty() {
                run.said = "Layer was quit while it worked.".into();
            }
        }
    }
}

/// The hour and minute of "HH:MM", if it is one.
pub fn parse_at(at: &str) -> Option<(u32, u32)> {
    let (h, m) = at.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60 && !at.trim().is_empty()).then_some((h, m))
}

/// Its times on one day, earliest first.
fn times_on(r: &Routine, day: civil::Date) -> Vec<civil::DateTime> {
    let (hour, minute) = parse_at(&r.at).unwrap_or((8, 0));
    let at = |h: u32| {
        let time = civil::Time::new(i8::try_from(h).ok()?, i8::try_from(minute).ok()?, 0, 0).ok()?;
        Some(day.to_datetime(time))
    };
    let workday = !matches!(day.weekday(), civil::Weekday::Saturday | civil::Weekday::Sunday);
    match r.every {
        Every::Hourly => (0..24).filter_map(at).collect(),
        Every::Daily => at(hour).into_iter().collect(),
        Every::Weekdays if workday => at(hour).into_iter().collect(),
        Every::Weekly if day.weekday().to_monday_zero_offset() == r.weekday.min(6) as i8 => {
            at(hour).into_iter().collect()
        }
        Every::Weekdays | Every::Weekly => Vec::new(),
    }
}

/// The latest time it was due at or before `now`. A time that does not
/// exist on the day the clocks go forward is passed over.
pub fn latest_due(r: &Routine, now: &ZonedDateTime) -> Option<ZonedDateTime> {
    let today = now.date();
    (0..=8).filter_map(|back| today.checked_sub(Span::new().days(back)).ok()).find_map(|day| {
        times_on(r, day).into_iter().rev().filter_map(|t| on_the_clock(now.time_zone(), t)).find(|t| t <= now)
    })
}

/// The first time it is due after `now`.
pub fn next_due(r: &Routine, now: &ZonedDateTime) -> Option<ZonedDateTime> {
    let today = now.date();
    (0..=8)
        .filter_map(|ahead| today.checked_add(Span::new().days(ahead)).ok())
        .find_map(|day| times_on(r, day).into_iter().filter_map(|t| on_the_clock(now.time_zone(), t)).find(|t| t > now))
}

/// A time on the clock in `zone`: none when the clocks skip it, the earlier
/// when they go back over it.
fn on_the_clock(zone: &TimeZone, time: civil::DateTime) -> Option<ZonedDateTime> {
    let ambiguous = zone.to_ambiguous_zoned_datetime(time);
    if matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return None;
    }
    ambiguous.earlier().ok()
}

/// A routine made, turned on or given another time waits for its next
/// time: the ones already past are dealt with (ROUT-5).
pub fn settle(r: &mut Routine, now: &ZonedDateTime) {
    r.last_due = latest_due(r, now).map(|t| t.timestamp().into());
}

/// Whether it is due now: the time it was due at, and whether that was a
/// while ago (ROUT-6). However many times passed, it is due once, and that
/// time is then dealt with.
pub fn take_due(r: &mut Routine, now: &ZonedDateTime) -> Option<(Timestamp, bool)> {
    if !r.on {
        return None;
    }
    let due: Timestamp = latest_due(r, now)?.timestamp().into();
    let Some(last) = r.last_due else {
        // Never settled (a hand-edited file): from now on, not at once.
        r.last_due = Some(due);
        return None;
    };
    if due <= last {
        return None;
    }
    r.last_due = Some(due);
    Some((due, Timestamp::from(now.timestamp()) - due > LATE_AFTER))
}

struct Kept {
    path: PathBuf,
    routines: Routines,
}

impl Kept {
    /// A missing file is no routines. One that cannot be read is kept
    /// beside it, since the next write replaces it.
    fn load(dir: &Path) -> Self {
        let path = dir.join("routines.json");
        let mut routines = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|e| {
                let kept = path.with_extension("json.unreadable");
                let _ = std::fs::copy(&path, &kept);
                eprintln!("routines.json could not be read ({e}); the old one is at {}", kept.display());
                Routines::default()
            }),
            Err(_) => Routines::default(),
        };
        routines.stop_left_over();
        Kept { path, routines }
    }

    /// Written off the caller's thread, as the lair is: changes come from
    /// the attention pass too. A write overtaken by a newer one skips.
    fn save(&self) {
        let seq = WRITES.fetch_add(1, Ordering::SeqCst) + 1;
        let path = self.path.clone();
        let bytes = serde_json::to_vec_pretty(&self.routines);
        let write = move || {
            let _disk = DISK.lock();
            if WRITES.load(Ordering::SeqCst) != seq {
                return;
            }
            if let Err(e) = bytes.map_err(Into::into).and_then(|b| crate::config::write_whole(&path, &b)) {
                eprintln!("routines.json could not be written: {e}");
            }
        };
        if let Err(e) = std::thread::Builder::new().name("routines".into()).spawn(write) {
            eprintln!("routines.json could not be written: {e}");
        }
    }
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
static WRITES: AtomicU64 = AtomicU64::new(0);
static DISK: Mutex<()> = Mutex::new(());

/// Change the routines; `f` says whether it did. A change is written and
/// sent to the window, whole, as `routines:changed`. Nothing inside `f`
/// may start or stop a pane: the lock is held.
pub fn change<R: Runtime, T>(app: &AppHandle<R>, folder: &Path, f: impl FnOnce(&mut Routines) -> (T, bool)) -> T {
    let (out, changed) = {
        let mut kept = KEPT.lock();
        let kept = kept.get_or_insert_with(|| Kept::load(folder));
        let (out, changed) = f(&mut kept.routines);
        if changed {
            kept.save();
        }
        (out, changed.then(|| kept.routines.view()))
    };
    if let Some(view) = changed {
        let _ = app.emit("routines:changed", view);
    }
    out
}

/// Read them without changing anything.
pub fn read<R: Runtime, T>(app: &AppHandle<R>, folder: &Path, f: impl FnOnce(&Routines) -> T) -> T {
    change(app, folder, |r| (f(r), false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use code_villain_time::jiff::tz;

    /// A time in UTC+1, as the tests' clock reads.
    fn at(s: &str) -> ZonedDateTime {
        let t: Timestamp = s.parse().unwrap();
        t.to_zoned_datetime(TimeZone::fixed(tz::offset(1)))
    }

    fn routine(every: Every, time: &str) -> Routine {
        Routine { id: "r1".into(), every, at: time.into(), ..Default::default() }
    }

    #[test]
    fn a_routine_keeps_the_newest_tasks_its_runs_handed_work_to() {
        let mut r = Routine::default();
        for i in 0..40 {
            r.hand(&format!("t{i}"));
        }
        r.hand("t15");
        assert_eq!(r.handed.len(), HANDED_KEPT);
        assert_eq!(r.handed.last().map(String::as_str), Some("t15"), "handed again, it is newest");
        assert!(!r.handed.contains(&"t0".to_string()));
    }

    #[test]
    fn a_daily_routine_was_last_due_today_once_its_time_has_passed_and_yesterday_before() {
        let r = routine(Every::Daily, "08:00");
        assert_eq!(latest_due(&r, &at("2026-11-20T09:12:00+01:00")), Some(at("2026-11-20T08:00:00+01:00")));
        assert_eq!(latest_due(&r, &at("2026-11-20T07:59:00+01:00")), Some(at("2026-11-19T08:00:00+01:00")));
        assert_eq!(next_due(&r, &at("2026-11-20T08:00:00+01:00")), Some(at("2026-11-21T08:00:00+01:00")));
    }

    #[test]
    fn a_weekday_routine_passes_over_the_weekend() {
        let r = routine(Every::Weekdays, "08:00");
        // Monday 07:00: last due Friday, next due Monday 08:00.
        assert_eq!(latest_due(&r, &at("2026-11-23T07:00:00+01:00")), Some(at("2026-11-20T08:00:00+01:00")));
        assert_eq!(next_due(&r, &at("2026-11-21T10:00:00+01:00")), Some(at("2026-11-23T08:00:00+01:00")));
    }

    #[test]
    fn a_weekly_routine_runs_on_its_day_and_an_hourly_one_at_its_minute() {
        let weekly = Routine { weekday: 2, ..routine(Every::Weekly, "17:30") };
        // Wednesday 2026-11-18.
        assert_eq!(next_due(&weekly, &at("2026-11-20T10:00:00+01:00")), Some(at("2026-11-25T17:30:00+01:00")));
        assert_eq!(latest_due(&weekly, &at("2026-11-20T10:00:00+01:00")), Some(at("2026-11-18T17:30:00+01:00")));
        let hourly = routine(Every::Hourly, "09:15");
        assert_eq!(latest_due(&hourly, &at("2026-11-20T10:14:00+01:00")), Some(at("2026-11-20T09:15:00+01:00")));
        assert_eq!(next_due(&hourly, &at("2026-11-20T10:14:00+01:00")), Some(at("2026-11-20T10:15:00+01:00")));
    }

    #[test]
    fn a_routine_made_after_its_time_waits_for_the_next_one() {
        let mut r = routine(Every::Daily, "08:00");
        settle(&mut r, &at("2026-11-20T09:00:00+01:00"));
        assert_eq!(take_due(&mut r, &at("2026-11-20T09:00:05+01:00")), None);
        let (due, late) = take_due(&mut r, &at("2026-11-21T08:00:04+01:00")).unwrap();
        assert_eq!(due, Timestamp::from(at("2026-11-21T08:00:00+01:00").timestamp()));
        assert!(!late, "a pass a few seconds after the time is on time");
        assert_eq!(take_due(&mut r, &at("2026-11-21T08:00:09+01:00")), None, "it runs once for its time");
    }

    #[test]
    fn times_missed_while_layer_was_closed_run_once_and_say_they_caught_up() {
        let mut r = routine(Every::Hourly, "00:00");
        settle(&mut r, &at("2026-11-20T09:30:00+01:00"));
        // Closed from 09:30 until 13:10: four times missed, one run.
        let (due, late) = take_due(&mut r, &at("2026-11-20T13:10:00+01:00")).unwrap();
        assert_eq!(due, Timestamp::from(at("2026-11-20T13:00:00+01:00").timestamp()));
        assert!(late);
        assert_eq!(take_due(&mut r, &at("2026-11-20T13:10:05+01:00")), None);
    }

    #[test]
    fn a_routine_that_is_off_never_comes_due() {
        let mut r = Routine { on: false, ..routine(Every::Hourly, "00:00") };
        settle(&mut r, &at("2026-11-20T09:30:00+01:00"));
        assert_eq!(take_due(&mut r, &at("2026-11-20T13:10:00+01:00")), None);
    }

    #[test]
    fn only_a_routines_newest_runs_are_kept() {
        let mut all = Routines::default();
        let run = |id: usize, routine: &str| Run {
            id: id.to_string(),
            routine_id: routine.into(),
            due: None,
            started: Timestamp::now(),
            caught_up: false,
            room: String::new(),
            pane_id: None,
            session: None,
            state: RunState::Done,
            worked: true,
            said: String::new(),
            ended: None,
            ..Default::default()
        };
        all.add_run(run(0, "other"));
        for i in 1..=RUNS_KEPT + 5 {
            all.add_run(run(i, "r1"));
        }
        assert_eq!(all.runs.iter().filter(|r| r.routine_id == "r1").count(), RUNS_KEPT);
        assert_eq!(all.runs[0].id, (RUNS_KEPT + 5).to_string(), "newest first");
        assert!(all.runs.iter().any(|r| r.routine_id == "other"), "another routine's are left alone");
    }

    #[test]
    fn runs_left_at_work_by_a_quit_are_stopped_when_layer_opens_again() {
        let dir = std::env::temp_dir().join(format!("vl-routines-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let left = Routines {
            routines: Vec::new(),
            runs: vec![Run {
                id: "a".into(),
                routine_id: "r1".into(),
                due: None,
                started: Timestamp::now(),
                caught_up: false,
                room: "/x".into(),
                pane_id: Some("p1".into()),
                session: Some("s".into()),
                state: RunState::Working,
                worked: true,
                said: String::new(),
                ended: None,
                ..Default::default()
            }],
        };
        std::fs::write(dir.join("routines.json"), serde_json::to_vec(&left).unwrap()).unwrap();
        let kept = Kept::load(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept.routines.runs[0].state, RunState::Stopped);
        assert_eq!(kept.routines.runs[0].pane_id, None);
        assert_eq!(kept.routines.runs[0].session.as_deref(), Some("s"), "its conversation can still be opened");
    }

    #[test]
    fn a_time_must_be_hours_and_minutes() {
        assert_eq!(parse_at("08:05"), Some((8, 5)));
        assert_eq!(parse_at("24:00"), None);
        assert_eq!(parse_at("8"), None);
        assert_eq!(parse_at("ab:cd"), None);
    }
}
