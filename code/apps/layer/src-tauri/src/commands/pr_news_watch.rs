//! Looks for news on the tasks' pull requests and sends it to their agents
//! (NEWS-*), by the rules in `pr_news.rs`. It looks at what the sweeps read;
//! only before sending does it ask GitHub itself.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use code_villain_time::{SignedDuration, Timestamp};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::messages::{Kind as MessageKind, Level, New};

use super::github::CheckoutPr;
use super::henchman_watch::PrChange;
use super::pr_feedback::{hand_feedback, read_feedback, FeedbackItem};
use super::pr_news::{self as rules, Candidate, Found};
use super::AppState;

const LOOK: Duration = Duration::from_secs(10);
/// After a read that failed or was overtaken by a push.
const AGAIN: SignedDuration = SignedDuration::from_mins(1);

/// What one task waits with.
struct Waiting {
    since: Timestamp,
    not_before: Timestamp,
    /// Looked at in full, with nothing in it to send: left until it changes.
    nothing_in: Vec<Candidate>,
    /// Told to the Henchman for want of an agent.
    told: HashSet<Candidate>,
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
    state.config.update(|c| c.pr_news.since = now)?;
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
        let (id, read) = (task_id.clone(), rows.clone());
        let learned = super::blocking(app.clone(), move |s| rules::remember(s, &id, |k| rules::learn(k, &read))).await;
        if let Err(e) = learned {
            eprintln!("villain-layer: what a pull request showed could not be kept: {e}");
        }
        let kept = state.config.with(|c| c.pr_news.of(&task_id));
        let found = rules::candidates(&kept, since, &rows);
        if found.is_empty() {
            continue;
        }
        here.insert(task_id.clone());
        let now = Timestamp::now();
        let w = waiting.entry(task_id.clone()).or_insert_with(|| Waiting {
            since: now,
            not_before: now,
            nothing_in: Vec::new(),
            told: HashSet::new(),
        });
        if now < w.not_before || w.nothing_in == found {
            continue;
        }
        let Some(pane) = target(&state, &task_id, &found) else {
            w.told.retain(|c| found.contains(c));
            let new: Vec<Candidate> = found.into_iter().filter(|c| !w.told.contains(c)).collect();
            if tell(&state, &task_id, &rows, &new, "no agent runs in the task") {
                w.told.extend(new);
            }
            continue;
        };
        if !can_tell(&state, &pane) || rules::wait_for_checks(&rows, &found, now - w.since) {
            continue;
        }
        match send(app, &state, &task_id, since, now - w.since).await {
            Ok(Outcome::Sent) => {
                waiting.remove(&task_id);
            }
            Ok(Outcome::Nothing) => w.nothing_in = found,
            Ok(Outcome::NotNow) => {}
            Ok(Outcome::Again) => w.not_before = Timestamp::now() + AGAIN,
            Err(e) => {
                eprintln!("villain-layer: pull request news could not be sent: {e}");
                w.not_before = Timestamp::now() + AGAIN;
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
        && !state.ptys.half_typed(pane).unwrap_or(true)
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
    let kept = state.config.with(|c| c.pr_news.of(task_id));
    let found = rules::candidates(&kept, since, &rows);
    if found.is_empty() {
        return Ok(Outcome::Nothing);
    }
    if rules::wait_for_checks(&rows, &found, waited) {
        return Ok(Outcome::NotNow);
    }
    let read = read_feedback(state, task_id).await?;
    let Some(chosen) = rules::choose(&kept, since, &rows, &found, read) else {
        return Ok(Outcome::Again);
    };
    let sent = !chosen.send.is_empty();
    let Some(pane) = target(state, task_id, &found) else { return Ok(Outcome::NotNow) };
    let (handle, id) = (app.clone(), task_id.to_string());
    super::blocking(app.clone(), move |state| deliver(&handle, state, &id, &pane, &rows, chosen)).await.map(|told| {
        match (told, sent) {
            (false, _) => Outcome::NotNow,
            (true, true) => Outcome::Sent,
            (true, false) => Outcome::Nothing,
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
    chosen: Found,
) -> Result<bool> {
    // The switch, or the task, may have changed while GitHub was read.
    if !rules::eligible(state, task_id) || !can_tell(state, pane) {
        return Ok(false);
    }
    if !chosen.send.is_empty() {
        let agent = state.ptys.info(pane)?.title;
        let items: Vec<FeedbackItem> = chosen.send.iter().map(|e| e.item.clone()).collect();
        hand_feedback(state, task_id, Some(pane.to_string()), None, &items)?;
        let keys: Vec<String> = chosen.send.iter().map(|e| e.key.clone()).collect();
        rules::handed(app, state, task_id, &agent, &items.iter().collect::<Vec<_>>(), |kept| {
            rules::remember_sent(kept, keys);
            rules::count_rounds(kept, &chosen.send, rows);
        })?;
    }
    if !chosen.stuck.is_empty() {
        tell(state, task_id, rows, &chosen.stuck, "again, after its agent was sent it for three commits");
        crate::messages::record_all(app, vec![stuck(state, task_id, &chosen.stuck)?]);
    }
    if !chosen.unread.is_empty() {
        tell(state, task_id, rows, &chosen.unread, "its agent was not told");
    }
    // Said, so not looked at again on this commit.
    let said: Vec<String> = chosen.stuck.iter().chain(&chosen.unread).map(|c| c.key.clone()).collect();
    rules::remember(state, task_id, |kept| rules::remember_sent(kept, said))?;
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
