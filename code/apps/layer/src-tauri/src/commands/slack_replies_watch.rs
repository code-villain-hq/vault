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
use super::slack_replies::{self as rules, News, Said, Who};
use super::AppState;

const LOOK: Duration = Duration::from_secs(60);
/// How far back a thread is read the first time: a long one is read from its
/// oldest message on, and the end is what matters.
const BACK: SignedDuration = SignedDuration::from_hours(24 * 7);
const THREAD_MAX: usize = 1000;
/// A thread is read to its end, in at most this many reads.
const READS: usize = 10;
/// Who is a guest, and what people are called, is asked again after this.
const PEOPLE_FOR: Duration = Duration::from_secs(3600);

/// An agent that waits.
struct Wait {
    pane: String,
    /// Not put back (PANE-7): opened when there is something to tell it.
    closed: bool,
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

/// The agents that wait for an answer in Slack: those replies are sent to,
/// then those they are not (the switch is off, or the task is left alone).
fn waits(state: &AppState) -> (Vec<Wait>, Vec<Wait>) {
    let open = state.ptys.attention().into_iter().map(|(p, _)| p).filter(|p| p.running);
    let mut panes: Vec<(String, String, bool, HandBack)> =
        open.filter_map(|p| Some((p.id, p.task_id, false, p.hand_back?))).collect();
    panes
        .extend(super::reopened::closed(state).into_iter().filter_map(|p| Some((p.id, p.task_id, true, p.hand_back?))));
    state.config.with(|c| {
        let here = |id: &str| c.tasks.iter().any(|t| t.id == id) && !c.henchman.left_alone.iter().any(|k| k == id);
        panes
            .into_iter()
            .filter_map(|(pane, task, closed, back)| {
                let sent = c.ui.send_slack_replies && here(&task);
                let slack = back.waits_in_slack()?.clone();
                Some((sent, Wait { pane, closed, back, slack }))
            })
            .fold((Vec::new(), Vec::new()), |(mut on, mut off), (sent, w)| {
                if sent { &mut on } else { &mut off }.push(w);
                (on, off)
            })
    })
}

async fn look(app: &AppHandle, people: &mut People) {
    let state = app.state::<AppState>();
    let (waits, off) = waits(&state);
    // Nothing is tried for these, so nothing stands in the way.
    for w in &off {
        say(app, w, None).await;
    }
    if waits.is_empty() {
        return;
    }
    let api = match connection(&state).await {
        Ok(api) => api,
        Err(e) => {
            for w in &waits {
                say(app, w, Some(unread(&e))).await;
            }
            return;
        }
    };
    for w in &waits {
        let to = state.config.with(|c| c.slack_replies.get(&w.pane).and_then(|t| t.get(&key(&w.slack))).cloned());
        match one(app, &state, &api, people, w, to.as_deref()).await {
            Ok(problem) => say(app, w, problem).await,
            // Slack or the network was not there: the next look tries again.
            Err(e) if e.is_transient() => eprintln!("villain-layer: a Slack thread could not be read: {e}"),
            Err(e) => say(app, w, Some(unread(&e))).await,
        }
    }
}

fn unread(e: &Error) -> String {
    format!("Layer can't read the Slack thread: {e}")
}

/// The thread from `oldest` to its end. A read gives its oldest messages
/// first, and what is new is at the end.
async fn thread_from(api: &BotApi, w: &SlackWait, oldest: &str) -> Result<Vec<ThreadMessage>> {
    let mut all: Vec<ThreadMessage> = Vec::new();
    let mut from = oldest.to_string();
    for _ in 0..READS {
        let (read, more) = api
            .replies(&w.channel, &w.thread, &from, THREAD_MAX)
            .await?
            .ok_or_else(|| Error::Other("Slack has no such thread, or the bot cannot see it".into()))?;
        // Slack adds the thread's first message to every read.
        let new: Vec<ThreadMessage> = read.into_iter().filter(|m| all.iter().all(|a| a.ts != m.ts)).collect();
        let last = new.last().map(|m| m.ts.clone());
        all.extend(new);
        match last {
            Some(last) if more => from = last,
            _ => break,
        }
    }
    Ok(all)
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

/// Send one agent what is new, if it is time. Gives back why it could not be
/// sent; an error is a thread that could not be read.
async fn one(
    app: &AppHandle,
    state: &AppState,
    api: &BotApi,
    people: &mut People,
    w: &Wait,
    sent_to: Option<&str>,
) -> Result<Option<String>> {
    let SlackWait { channel, thread, .. } = &w.slack;
    let from = sent_to.map(str::to_string).unwrap_or_else(|| rules::slack_ts(w.back.at - BACK));
    let read = thread_from(api, &w.slack, &from).await?;
    if let Some(parent) = rules::parent(thread, read.iter().map(|m| (m.ts.as_str(), m.thread_ts.as_str()))) {
        // The agent named a reply. Read by its thread from the next look on.
        change(app, w, move |s| s.thread = parent).await;
        return Ok(None);
    }
    let own = own_ids(state);
    let mine = |m: &ThreadMessage| own.contains(&m.user);
    let known = sent_to.map(str::to_string).unwrap_or_else(|| {
        rules::known_to(
            w.back.at,
            w.slack.named.as_deref(),
            &read.iter().map(|m| (m.ts.as_str(), mine(m))).collect::<Vec<_>>(),
        )
    });
    let new: Vec<&ThreadMessage> = read.iter().filter(|m| rules::later(&m.ts, &known)).collect();
    if new.iter().all(|m| mine(m)) {
        return Ok(None);
    }
    let mut said = Vec::new();
    for m in new {
        said.push(people.said(api, m, mine(m)).await?);
    }
    let what = rules::news(&said, Timestamp::now());
    let asked = w.slack.asked.is_some();
    if matches!(what, News::Nothing | News::Wait) || (what == News::Ask && asked) {
        return Ok(None);
    }
    if w.closed {
        // Told at a later look, once it is open (HAND-7).
        let (handle, id) = (app.clone(), w.pane.clone());
        let opened = super::blocking(app.clone(), move |s| super::reopened::open(&handle, s, &id).map(|_| ())).await;
        return Ok(opened.err().map(|e| format!("Layer can't open the agent to give it the replies in Slack: {e}")));
    }
    if !can_tell(state, &w.pane, asked) {
        return Ok(None);
    }
    let place = api.channel_label(channel).await?.unwrap_or_else(|| "a direct message".into());
    let link = api.permalink(channel, thread).await?;
    let to = said.last().map(|m| m.ts.clone()).unwrap_or(known);
    let (handle, pane, back, mark) =
        (app.clone(), w.pane.clone(), w.back.id.clone(), (w.pane.clone(), key(&w.slack), to));
    let sent = super::blocking(app.clone(), move |state| {
        // The switch, the task or the agent may have changed while Slack was read.
        let still = waits(state).0.iter().any(|w| w.pane == pane && w.back.id == back);
        if !still || !can_tell(state, &pane, asked) {
            return Ok(());
        }
        if what == News::Ask {
            if let Some(asks) = state.ptys.change_hand_back(&pane, &back, |b| rules::question(b, &place, &said))? {
                super::hand_back::save(state, &pane, Some(asks))?;
            }
        } else {
            let Some(waited) = state.ptys.take_hand_back(&pane, &back)? else { return Ok(()) };
            if let Err(e) = tell_from(state, &pane, &rules::message(&place, &link, &said), "Slack", &rules::file(&back))
            {
                super::hand_back::keep(state, &pane, Some(waited))?;
                return Err(e);
            }
            remember(state, mark)?;
            super::hand_back::answered(state, &pane, &back)?;
        }
        let _ = handle.emit("pty:activity", &pane);
        Ok(())
    })
    .await;
    Ok(sent.err().map(|e| format!("Layer can't send the agent the replies in Slack: {e}")))
}

/// Who writes as the user: they, and the bot their agents may post with.
fn own_ids(state: &AppState) -> Vec<String> {
    state.config.with(|c| {
        let ids = c.slack_bot.iter().flat_map(|b| [b.owner.clone(), b.bot_user.clone()]);
        ids.filter(|id| !id.is_empty()).collect()
    })
}

/// `asked`: it reads as waiting for the user's decision only because Layer
/// asked them about this thread.
fn can_tell(state: &AppState, pane: &str, asked: bool) -> bool {
    let ready = |mut p: crate::pty::PaneInfo| {
        if asked {
            p.hand_back = None;
        }
        super::pr_news::ready(&p, Timestamp::now())
    };
    state.ptys.info(pane).is_ok_and(ready) && state.ptys.takes_a_line(pane).unwrap_or(false)
}

fn remember(state: &AppState, (pane, thread, to): (String, String, String)) -> Result<()> {
    state.config.update(|c| {
        let saved = &c.saved_panes;
        c.slack_replies.retain(|id, _| *id == pane || saved.iter().any(|p| p.id == *id));
        c.slack_replies.entry(pane).or_default().insert(thread, to);
    })
}

/// An agent put back or restarted is a new pane: what it was sent goes along.
pub(super) fn moved(state: &AppState, from: &str, to: &str) {
    if from == to || !state.config.with(|c| c.slack_replies.contains_key(from)) {
        return;
    }
    let done = state.config.update(|c| {
        if let Some(sent) = c.slack_replies.remove(from) {
            c.slack_replies.insert(to.to_string(), sent);
        }
    });
    if let Err(e) = done {
        eprintln!("villain-layer: how far a Slack thread was sent could not be kept: {e}");
    }
}

/// The user answered the question Layer asked about a thread (SLK-5): what it
/// was about is known now, whichever way they answered.
pub(super) fn settled(state: &AppState, pane: &str, back: &HandBack) {
    let Some((s, asked)) = back.slack.as_ref().and_then(|s| Some((s, s.asked.as_ref()?))) else { return };
    // The answer still goes: at worst they are asked about this once more.
    if let Err(e) = remember(state, (pane.to_string(), key(s), asked.to.clone())) {
        eprintln!("villain-layer: how far a Slack thread was sent could not be kept: {e}");
    }
}

/// Say on the task's line why its thread cannot be read, or no longer.
async fn say(app: &AppHandle, w: &Wait, problem: Option<String>) {
    if w.slack.problem != problem {
        change(app, w, move |s| s.problem = problem).await;
    }
}

/// Change the wait on the agent's hand-back, if it is still that one.
async fn change(app: &AppHandle, w: &Wait, f: impl FnOnce(&mut SlackWait) + Send + 'static) {
    let (handle, pane, back, closed) = (app.clone(), w.pane.clone(), w.back.id.clone(), w.closed);
    let done = super::blocking(app.clone(), move |state| {
        let set = |b: &mut HandBack| {
            if let Some(s) = b.slack.as_mut() {
                f(s);
            }
        };
        if closed {
            let kept = state.config.with(|c| c.saved_panes.iter().find(|p| p.id == pane)?.hand_back.clone());
            let Some(mut b) = kept.filter(|b| b.id == back) else { return Ok(()) };
            set(&mut b);
            super::hand_back::save(state, &pane, Some(b))?;
            let _ = handle.emit("panes:waiting", ());
        } else if let Some(b) = state.ptys.change_hand_back(&pane, &back, set)? {
            super::hand_back::save(state, &pane, Some(b))?;
            let _ = handle.emit("pty:activity", &pane);
        }
        Ok(())
    })
    .await;
    if let Err(e) = done {
        eprintln!("villain-layer: a wait for a Slack thread could not be changed: {e}");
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
