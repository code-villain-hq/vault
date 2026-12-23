//! Reads the Slack threads agents wait for an answer in, and sends them the
//! replies (SLK-*), by the rules in `slack_replies.rs`. As the bot (§24), but
//! not over its socket: that is closed while the bot does not listen, and
//! what it would have said while the Mac slept is lost.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use code_villain_time::{SignedDuration, Timestamp};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{Error, Result};
use crate::hand_back::{HandBack, SlackWait};
use crate::integrations::slack_bot::{from_slack, BotApi, Home, Person, ThreadMessage};
use crate::secrets;

use super::pane_tell::tell_from;
use super::slack_replies::{self as rules, News, Said, Who, REPLIES_FILE};
use super::AppState;

const LOOK: Duration = Duration::from_secs(60);
/// How far back a thread is read the first time: a long one is read from its
/// oldest message on, and the end is what matters.
const BACK: SignedDuration = SignedDuration::from_hours(24 * 7);
const THREAD_MAX: usize = 1000;
/// Who is a guest, and what people are called, is asked again after this.
const PEOPLE_FOR: Duration = Duration::from_secs(3600);

/// An agent that waits.
struct Wait {
    pane: String,
    task: String,
    back: HandBack,
    slack: SlackWait,
}

/// The members looked up.
struct People {
    known: HashMap<String, Person>,
    home: Option<Home>,
    since: Instant,
}

pub fn spawn_slack_replies(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut people = People { known: HashMap::new(), home: None, since: Instant::now() };
        loop {
            tokio::time::sleep(LOOK).await;
            if people.since.elapsed() > PEOPLE_FOR {
                people = People { known: HashMap::new(), home: None, since: Instant::now() };
            }
            look(&app, &mut people).await;
        }
    });
}

/// The agents that wait for an answer in Slack, where replies are sent.
fn waits(state: &AppState) -> Vec<Wait> {
    let panes = state.ptys.attention();
    state.config.with(|c| {
        if !c.ui.send_slack_replies {
            return Vec::new();
        }
        let here = |id: &str| c.tasks.iter().any(|t| t.id == id) && !c.henchman.left_alone.iter().any(|k| k == id);
        panes
            .into_iter()
            .filter(|(p, _)| p.running && here(&p.task_id))
            .filter_map(|(p, _)| {
                let back = p.hand_back?;
                let slack = back.waits_in_slack()?.clone();
                Some(Wait { pane: p.id, task: p.task_id, back, slack })
            })
            .collect()
    })
}

async fn look(app: &AppHandle, people: &mut People) {
    let state = app.state::<AppState>();
    let waits = waits(&state);
    if waits.is_empty() {
        return;
    }
    let api = match connection(&state).await {
        Ok(api) => api,
        Err(e) => {
            for w in &waits {
                say(app, w, Some(e.to_string())).await;
            }
            return;
        }
    };
    // Read once: two agents may wait in one thread, and both are told.
    let sent = state.config.with(|c| c.slack_replies.clone());
    for w in &waits {
        let to = sent.get(&w.task).and_then(|t| t.get(&key(&w.slack))).map(String::as_str);
        match one(app, &state, &api, people, w, to).await {
            Ok(()) => say(app, w, None).await,
            // Slack or the network was not there: the next look tries again.
            Err(e) if e.is_transient() => eprintln!("villain-layer: a Slack thread could not be read: {e}"),
            Err(e) => say(app, w, Some(e.to_string())).await,
        }
    }
}

async fn connection(state: &AppState) -> Result<BotApi> {
    let none = || Error::Other("Slack is not connected. Connect the bot in Settings → Messaging".into());
    if state.config.with(|c| c.slack_bot.is_none()) {
        return Err(none());
    }
    super::off_runtime(|| secrets::get(secrets::SLACK_BOT)).await??.map(|t| BotApi::new(&t)).ok_or_else(none)
}

fn key(w: &SlackWait) -> String {
    format!("{}:{}", w.channel, w.thread)
}

async fn one(
    app: &AppHandle,
    state: &AppState,
    api: &BotApi,
    people: &mut People,
    w: &Wait,
    sent_to: Option<&str>,
) -> Result<()> {
    let SlackWait { channel, thread, .. } = &w.slack;
    let from = sent_to.map(str::to_string).unwrap_or_else(|| rules::slack_ts(w.back.at - BACK));
    let (read, _) = api
        .replies(channel, thread, &from, THREAD_MAX)
        .await?
        .ok_or_else(|| Error::Other("Slack has no such thread, or the bot cannot see it".into()))?;
    let own = own_ids(state);
    let mine = |m: &ThreadMessage| own.contains(&m.user);
    let known = sent_to.map(str::to_string).unwrap_or_else(|| {
        rules::known_to(w.back.at, &read.iter().map(|m| (m.ts.as_str(), mine(m))).collect::<Vec<_>>())
    });
    let new: Vec<&ThreadMessage> = read.iter().filter(|m| rules::later(&m.ts, &known)).collect();
    if new.iter().all(|m| mine(m)) {
        return Ok(());
    }
    let mut said = Vec::new();
    for m in new {
        said.push(people.said(api, m, mine(m)).await?);
    }
    let what = rules::news(&said, Timestamp::now());
    if matches!(what, News::Nothing | News::Wait) || !can_tell(state, &w.pane) {
        return Ok(());
    }
    let place = api.channel_label(channel).await?.unwrap_or_else(|| "a direct message".into());
    let link = api.permalink(channel, thread).await?;
    let to = said.last().map(|m| m.ts.clone()).unwrap_or(known);
    let (handle, pane, back, mark) =
        (app.clone(), w.pane.clone(), w.back.id.clone(), (w.task.clone(), key(&w.slack), to));
    super::blocking(app.clone(), move |state| {
        // The switch, the task or the agent may have changed while Slack was read.
        let still = waits(state).iter().any(|w| w.pane == pane && w.back.id == back);
        if !still || !can_tell(state, &pane) {
            return Ok(());
        }
        if what == News::Ask {
            if let Some(asks) = state.ptys.change_hand_back(&pane, &back, |b| rules::question(b, &place, &said))? {
                super::hand_back::save(state, &pane, Some(asks))?;
                remember(state, mark)?;
            }
        } else {
            let Some(waited) = state.ptys.take_hand_back(&pane, &back)? else { return Ok(()) };
            if let Err(e) = tell_from(state, &pane, &rules::message(&place, &link, &said), "Slack", REPLIES_FILE) {
                super::hand_back::keep(state, &pane, Some(waited))?;
                return Err(e);
            }
            remember(state, mark)?;
            super::hand_back::answered(state, &pane, &back)?;
        }
        let _ = handle.emit("pty:activity", &pane);
        Ok(())
    })
    .await
}

/// Who writes as the user: they, and the bot their agents may post with.
fn own_ids(state: &AppState) -> Vec<String> {
    state.config.with(|c| {
        let ids = c.slack_bot.iter().flat_map(|b| [b.owner.clone(), b.bot_user.clone()]);
        ids.filter(|id| !id.is_empty()).collect()
    })
}

fn can_tell(state: &AppState, pane: &str) -> bool {
    state.ptys.info(pane).is_ok_and(|p| super::pr_news::ready(&p, Timestamp::now()))
        && state.ptys.takes_a_line(pane).unwrap_or(false)
}

fn remember(state: &AppState, (task, thread, to): (String, String, String)) -> Result<()> {
    state.config.update(|c| {
        let tasks = &c.tasks;
        c.slack_replies.retain(|id, _| tasks.iter().any(|t| t.id == *id));
        c.slack_replies.entry(task).or_default().insert(thread, to);
    })
}

/// Say on the task's line why its thread cannot be read, or no longer.
async fn say(app: &AppHandle, w: &Wait, problem: Option<String>) {
    if w.slack.problem == problem {
        return;
    }
    let (handle, pane, back) = (app.clone(), w.pane.clone(), w.back.id.clone());
    let done = super::blocking(app.clone(), move |state| {
        let set = |b: &mut HandBack| {
            if let Some(s) = b.slack.as_mut() {
                s.problem = problem;
            }
        };
        if let Some(b) = state.ptys.change_hand_back(&pane, &back, set)? {
            super::hand_back::save(state, &pane, Some(b))?;
            let _ = handle.emit("pty:activity", &pane);
        }
        Ok(())
    })
    .await;
    if let Err(e) = done {
        eprintln!("villain-layer: why a Slack thread cannot be read could not be shown: {e}");
    }
}

impl People {
    async fn person(&mut self, api: &BotApi, id: &str) -> Result<Person> {
        if let Some(p) = self.known.get(id) {
            return Ok(p.clone());
        }
        let p = api.person(id).await?;
        self.known.insert(id.to_string(), p.clone());
        Ok(p)
    }

    async fn said(&mut self, api: &BotApi, m: &ThreadMessage, mine: bool) -> Result<Said> {
        let (who, name) = if m.user.is_empty() {
            (Who::Bot, m.bot_name.clone().unwrap_or_else(|| "an app".into()))
        } else {
            let p = self.person(api, &m.user).await?;
            (if mine { Who::You } else { self.who(api, &p).await? }, p.name)
        };
        for id in m.text.split("<@").skip(1) {
            let id: String = id.chars().take_while(char::is_ascii_alphanumeric).collect();
            // Only a name to show: the id does too.
            let _ = self.person(api, &id).await;
        }
        let text = from_slack(&m.text, |id| self.known.get(id).map(|p| p.name.clone()));
        Ok(Said { ts: m.ts.clone(), who, name, text })
    }

    async fn who(&mut self, api: &BotApi, p: &Person) -> Result<Who> {
        let home = match &self.home {
            Some(h) => h,
            None => self.home.insert(api.home().await?),
        };
        Ok(match p {
            p if p.bot => Who::Bot,
            p if p.guest || !home.same(&p.home) => Who::Outsider,
            _ => Who::Colleague,
        })
    }
}
