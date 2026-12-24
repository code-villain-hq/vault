//! Looks for news on the tasks' pull requests and sends it to their agents
//! (NEWS-*), by the rules in `pr_news.rs`. It looks at what the sweeps read;
//! only before sending does it ask GitHub itself.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use code_villain_time::{SignedDuration, Timestamp};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::hand_back::HandState;
use crate::messages::{Kind as MessageKind, Level, New};

use super::github::CheckoutPr;
use super::henchman_watch::PrChange;
use super::pr_feedback::{hand_feedback, read_feedback, FeedbackItem};
use super::pr_news::{self as rules, Candidate, Found};
use super::AppState;

const LOOK: Duration = Duration::from_secs(10);
/// After a first read that failed or was overtaken by a push.
const AGAIN: SignedDuration = SignedDuration::from_mins(1);

/// What one task waits with.
#[derive(Default)]
struct Waiting {
    /// When each was first seen: how long its message has waited for checks.
    first: HashMap<Candidate, Timestamp>,
    /// Looked at in full, with nothing in them to send, such as a thread a
    /// stranger wrote in.
    nothing_in: HashSet<Candidate>,
    /// Not before this, after a read that failed or was overtaken by a push.
    not_before: Option<Timestamp>,
    /// Such reads in a row.
    failed: u32,
}

impl Waiting {
    /// Take in what looks new now: what of it is worth reading, and since when.
    fn take(&mut self, found: Vec<Candidate>, now: Timestamp) -> (Vec<Candidate>, Timestamp) {
        self.first.retain(|c, _| found.contains(c));
        self.nothing_in.retain(|c| found.contains(c));
        for c in &found {
            self.first.entry(c.clone()).or_insert(now);
        }
        let left: Vec<Candidate> = found.into_iter().filter(|c| !self.nothing_in.contains(c)).collect();
        let since = left.iter().filter_map(|c| self.first.get(c)).min().copied().unwrap_or(now);
        (left, since)
    }

    /// Leave it a while, longer each time: a repository that cannot be read
    /// costs every other one's full read too.
    fn again(&mut self, now: Timestamp) {
        let wait = AGAIN.saturating_mul(1 << self.failed.min(4));
        self.failed += 1;
        self.not_before = Some(now + wait);
    }
}

enum Outcome {
    Sent,
    Nothing,
    NotNow,
    Again,
}

pub fn spawn_pr_news(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut waiting: HashMap<String, Waiting> = HashMap::new();
        loop {
            tokio::time::sleep(LOOK).await;
            let since = match super::blocking(app.clone(), started).await {
                Ok(since) => since,
                Err(e) => {
                    eprintln!("villain-layer: could not keep when pull request news began: {e}");
                    None
                }
            };
            match since {
                Some(since) => look(&app, since, &mut waiting).await,
                None => waiting.clear(),
            }
        }
    });
}

/// Since when Layer sends: from when the switch was last turned on.
fn started(state: &AppState) -> Result<Option<Timestamp>> {
    let (on, since) = state.config.with(|c| (c.ui.send_pr_news, c.pr_news.since));
    let now = match (on, since) {
        (true, None) => Some(Timestamp::now()),
        (false, Some(_)) => None,
        _ => return Ok(since),
    };
    state.config.update(|c| {
        c.pr_news.since = now;
        // A conflict that came while it was off is there from the start.
        c.pr_news.tasks.values_mut().for_each(|t| t.merged_cleanly.clear());
    })?;
    Ok(now)
}

async fn look(app: &AppHandle, since: Timestamp, waiting: &mut HashMap<String, Waiting>) {
    let state = app.state::<AppState>();
    let seen: Vec<(String, Vec<CheckoutPr>)> =
        state.prs_seen.lock().iter().map(|(id, rows)| (id.clone(), rows.clone())).collect();
    let mut here = HashSet::new();
    for (task_id, rows) in seen {
        if !rules::eligible(&state, &task_id) {
            continue;
        }
        let (mut kept, bots) = state.config.with(|c| (c.pr_news.of(&task_id), c.ui.trusted_bots.clone()));
        let before = kept.clone();
        rules::learn(&mut kept, &rows);
        if kept != before {
            let (id, read) = (task_id.clone(), rows.clone());
            let learn = move |s: &AppState| rules::remember(s, &id, |k| rules::learn(k, &read));
            if let Err(e) = super::blocking(app.clone(), learn).await {
                eprintln!("villain-layer: what a pull request showed could not be kept: {e}");
            }
        }
        let found = rules::candidates(&kept, &bots, since, &rows);
        if found.is_empty() {
            continue;
        }
        here.insert(task_id.clone());
        let now = Timestamp::now();
        let w = waiting.entry(task_id.clone()).or_default();
        let (found, first) = w.take(found, now);
        if found.is_empty() || w.not_before.is_some_and(|t| now < t) {
            continue;
        }
        let Some(pane) = target(&state, &task_id, &found) else {
            let checkouts = found.iter().map(|c| c.checkout_id.as_str()).collect();
            if let Some(closed) = super::reopened::of_task(&state, &task_id, &checkouts) {
                // Told once it is open (HAND-7), and not before the user
                // has answered it (NEWS-3).
                let decides = closed.hand_back.is_some_and(|h| h.state == HandState::Decision);
                if !decides && !rules::wait_for_checks(&rows, &found, now - first) {
                    let (handle, id) = (app.clone(), closed.id);
                    let open = move |s: &AppState| super::reopened::open(&handle, s, &id).map(|_| ());
                    if let Err(e) = super::blocking(app.clone(), open).await {
                        eprintln!("villain-layer: a closed agent could not be opened for its news: {e}");
                    }
                }
                continue;
            }
            let new: Vec<Candidate> = found.into_iter().filter(|c| !kept.told.contains(&c.key)).collect();
            if tell(&state, &task_id, &rows, &new, "no agent runs in the task") {
                let id = task_id.clone();
                let keep = move |s: &AppState| {
                    rules::remember(s, &id, |k| rules::remember_keys(&mut k.told, new.into_iter().map(|c| c.key)))
                };
                if let Err(e) = super::blocking(app.clone(), keep).await {
                    eprintln!("villain-layer: what the Henchman was told could not be kept: {e}");
                }
            }
            continue;
        };
        if !can_tell(&state, &pane) || rules::wait_for_checks(&rows, &found, now - first) {
            continue;
        }
        match send(app, &state, &task_id, since, now - first).await {
            Ok(Outcome::NotNow) => {}
            Ok(Outcome::Sent) => w.failed = 0,
            Ok(Outcome::Nothing) => {
                w.failed = 0;
                w.nothing_in.extend(found);
            }
            Ok(Outcome::Again) => w.again(Timestamp::now()),
            Err(e) => {
                eprintln!("villain-layer: pull request news could not be sent: {e}");
                w.again(Timestamp::now());
            }
        }
    }
    waiting.retain(|id, _| here.contains(id));
}

/// The pane to tell, by id.
fn target(state: &AppState, task_id: &str, found: &[Candidate]) -> Option<String> {
    let checkouts = found.iter().map(|c| c.checkout_id.as_str()).collect();
    rules::target(&state.ptys.list(Some(task_id)), &checkouts).map(|p| p.id.clone())
}

fn can_tell(state: &AppState, pane: &str) -> bool {
    state.ptys.info(pane).is_ok_and(|p| rules::ready(&p, Timestamp::now()))
        && state.ptys.takes_a_line(pane).unwrap_or(false)
}

/// Read the task's pull requests again, and send what is still new.
async fn send(
    app: &AppHandle,
    state: &AppState,
    task_id: &str,
    since: Timestamp,
    waited: SignedDuration,
) -> Result<Outcome> {
    let rows = super::github::task_prs(state, task_id).await?;
    let (kept, bots) = state.config.with(|c| (c.pr_news.of(task_id), c.ui.trusted_bots.clone()));
    let found = rules::candidates(&kept, &bots, since, &rows);
    if found.is_empty() {
        return Ok(Outcome::Nothing);
    }
    if rules::wait_for_checks(&rows, &found, waited) {
        return Ok(Outcome::NotNow);
    }
    let read = read_feedback(state, task_id).await?;
    let chosen = rules::choose(&kept, since, &rows, &found, read);
    let (sent, again) = (!chosen.send.is_empty(), chosen.again);
    let Some(pane) = target(state, task_id, &found) else { return Ok(Outcome::NotNow) };
    let (handle, id) = (app.clone(), task_id.to_string());
    super::blocking(app.clone(), move |state| deliver(&handle, state, &id, &pane, &rows, chosen)).await.map(|told| {
        match (told, again, sent) {
            (false, ..) => Outcome::NotNow,
            (true, true, _) => Outcome::Again,
            (true, false, true) => Outcome::Sent,
            (true, false, false) => Outcome::Nothing,
        }
    })
}

/// False when the agent took up something else meanwhile.
fn deliver(
    app: &AppHandle,
    state: &AppState,
    task_id: &str,
    pane: &str,
    rows: &[CheckoutPr],
    mut chosen: Found,
) -> Result<bool> {
    // The switch, or the task, may have changed while GitHub was read.
    if !rules::eligible(state, task_id) || !can_tell(state, pane) {
        return Ok(false);
    }
    // Sent by hand while GitHub was read.
    let sent = state.config.with(|c| c.pr_news.of(task_id).sent);
    chosen.send.retain(|e| !sent.contains(&e.key));
    if !chosen.send.is_empty() {
        let agent = state.ptys.info(pane)?.title;
        let items: Vec<FeedbackItem> = chosen.send.iter().map(|e| e.item.clone()).collect();
        hand_feedback(state, task_id, Some(pane.to_string()), None, &items)?;
        let keys: Vec<String> = chosen.send.iter().map(|e| e.key.clone()).collect();
        let items: Vec<&FeedbackItem> = items.iter().collect();
        rules::handed(app, state, task_id, &agent, &items, keys, |kept| {
            rules::count_rounds(kept, &chosen.send, rows);
        })?;
    }
    if !chosen.stuck.is_empty() {
        tell(state, task_id, rows, &chosen.stuck, "again, after its agent was sent it for three commits");
        crate::messages::record_all(app, vec![stuck(state, task_id, &chosen.stuck)?]);
    }
    // Said, so not looked at again on this commit.
    if !chosen.stuck.is_empty() {
        let said = chosen.stuck.into_iter().map(|c| c.key);
        rules::remember(state, task_id, |kept| rules::remember_keys(&mut kept.sent, said))?;
    }
    Ok(true)
}

/// Tell the Henchman what its task's agent was not told.
fn tell(state: &AppState, task_id: &str, rows: &[CheckoutPr], found: &[Candidate], why: &str) -> bool {
    let mut told = false;
    for row in rows {
        let mine: Vec<&Candidate> = found.iter().filter(|c| c.checkout_id == row.checkout_id).collect();
        let (Some(pr), false) = (&row.pr, mine.is_empty()) else { continue };
        let what = rules::words(&mine).into_iter().map(|w| format!("{w} ({why})")).collect();
        let change = PrChange { task_id: task_id.into(), repo: row.repo.clone(), number: pr.number, what };
        told |= super::henchman_watch::tell(state, change);
    }
    told
}

fn stuck(state: &AppState, task_id: &str, checks: &[Candidate]) -> Result<New> {
    let task = state.config.task(task_id).map_err(|e| Error::Other(e.to_string()))?;
    let names: Vec<&str> = checks.iter().map(|c| c.name.as_str()).collect();
    Ok(New {
        kind: MessageKind::Pr,
        level: Level::Info,
        title: format!("{}: a check keeps failing", task.name),
        body: format!(
            "{} failed again after its agent was sent it for three commits. Layer does not send it again until it passes.",
            names.join(", ")
        ),
        target: Some(crate::target::Target::task(task_id).to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::pr_news::Kind;

    fn candidate(key: &str) -> Candidate {
        Candidate { checkout_id: "c1".into(), kind: Kind::Said, key: key.into(), name: String::new() }
    }

    #[test]
    fn something_new_waits_from_when_it_came_and_not_from_what_was_left() {
        let mut w = Waiting::default();
        let at = Timestamp::now();
        let later = at + SignedDuration::from_hours(3);
        assert_eq!(w.take(vec![candidate("held")], at), (vec![candidate("held")], at));
        w.nothing_in.insert(candidate("held"));
        assert!(w.take(vec![candidate("held")], later).0.is_empty());
        assert_eq!(w.take(vec![candidate("held"), candidate("new")], later), (vec![candidate("new")], later));
    }

    #[test]
    fn a_read_that_keeps_failing_is_tried_ever_less_often() {
        let (mut w, now) = (Waiting::default(), Timestamp::now());
        let waits: Vec<i64> = (0..7)
            .map(|_| {
                w.again(now);
                w.not_before.map_or(0, |t| (t - now).as_mins())
            })
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 16, 16]);
    }
}
