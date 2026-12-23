//! The one way the Henchman reaches the user (HEN-13). While one runs, the
//! agents it hears of finish and exit without a banner or a count on the
//! dock: it handles them. When something really needs the user it calls
//! `need_you`: a banner, a line in the message center, a row under "Needs
//! you" in the lair until the user closes it (HEN-14), and a count on the
//! dock until they open its conversation. Read by the attention pass
//! (`attention.rs`), which owns the banners and the dock.

use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use code_villain_time::Timestamp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::error::{Error, Result};
use crate::messages::{Kind, Level, New};
use crate::pty::{Activity, PaneInfo, PaneKind};
use crate::target::Target;

use super::henchman::is_henchman;
use super::henchman_feed::Heard;
use super::henchman_lair::{change, did, put_back, take_answered, task_named, Lair};
use super::henchman_tools::cut;
use super::panes::CHAT_TASK_ID;
use super::AppState;

/// The same need is not raised again within this: the user was told.
const AGAIN: Duration = Duration::from_secs(12 * 60 * 60);
/// Needs raised within `HOUR` at most: past it, the Henchman is pinging
/// about what isn't the user's, and the rest waits in its conversation.
const PER_HOUR: usize = 6;
const HOUR: Duration = Duration::from_secs(60 * 60);
/// How much of one closed its line in Done for you quotes.
const QUOTES: usize = 80;
/// How much of a need a banner says.
const SAYS: usize = 240;
/// The most a need may hold: the user answers it from its card, so it is
/// refused past this, not cut. Cut at a banner's length, a question ended
/// in the middle and had to be opened to be read.
const HOLDS: usize = 1200;

/// One thing the Henchman needs the user for. Kept in the lair, and on
/// disk with it, until the user closes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Need {
    pub id: String,
    pub at: Timestamp,
    /// The Henchman's pane, which a banner's click opens.
    pub pane_id: String,
    /// The task it is about, which the lair's Open opens.
    #[serde(default)]
    pub task_id: Option<String>,
    /// The task's ticket key, or its name.
    #[serde(default)]
    pub key: Option<String>,
    pub text: String,
    /// What the user answered, until the Henchman is told (HAND-6): it may be
    /// in the middle of a turn, and stopping that drops what waits behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The user has looked at the Henchman's conversation since it was
    /// raised: it no longer counts on the dock, but stays in the lair.
    #[serde(default)]
    pub seen: bool,
}

impl Need {
    fn body(&self) -> String {
        match &self.key {
            Some(key) => format!("{key}: {}", self.text),
            None => self.text.clone(),
        }
    }

    fn target(&self) -> String {
        Target::Pane { task: CHAT_TASK_ID, pane: &self.pane_id }.to_string()
    }

    /// For the message center, which keeps it whatever the switch (MSG-2).
    pub fn record(&self) -> New {
        New {
            kind: Kind::Agent,
            level: Level::Info,
            title: "Henchman".into(),
            body: self.body(),
            target: Some(self.target()),
        }
    }

    /// A banner's title, body and what a click opens: the Henchman's tab.
    pub fn banner(&self) -> (String, String, String) {
        ("The Henchman needs you".into(), cut(&self.body(), SAYS), self.target())
    }
}

/// What `need_you` keeps in memory: what to banner, and what was said
/// lately. The needs themselves are the lair's.
#[derive(Default)]
struct Needs {
    /// Raised and not yet bannered.
    new: Vec<Need>,
    /// What was raised lately, by its words, against saying it twice.
    said: VecDeque<(String, Instant)>,
}

impl Needs {
    const fn new() -> Self {
        Needs { new: Vec::new(), said: VecDeque::new() }
    }

    fn forget(&mut self, need: &Need) {
        let words = words(&need.body());
        self.said.retain(|(w, _)| *w != words);
    }

    fn raise(&mut self, need: Need, now: Instant) -> Result<()> {
        self.said.retain(|(_, when)| now.duration_since(*when) < AGAIN);
        let words = words(&need.body());
        if self.said.iter().any(|(w, _)| *w == words) {
            return Err(Error::Other(
                "you told the user this already: don't raise it again, it waits in your conversation".into(),
            ));
        }
        if self.said.iter().filter(|(_, when)| now.duration_since(*when) < HOUR).count() >= PER_HOUR {
            return Err(Error::Other(format!(
                "you reached the user {PER_HOUR} times this hour: keep the rest for when they answer"
            )));
        }
        self.said.push_back((words, now));
        self.new.push(need);
        Ok(())
    }
}

/// Mark the needs the user has seen: those raised before they last looked
/// at the Henchman's conversation, after the turn that raised them.
fn see(needs: &mut [Need], henchman: Option<&PaneInfo>) -> bool {
    let Some(h) = henchman.filter(|h| h.activity == Activity::Idle) else {
        return false;
    };
    let mut changed = false;
    for need in needs.iter_mut().filter(|n| !n.seen && n.at <= h.activity_since) {
        need.seen = true;
        changed = true;
    }
    changed
}

/// The count on the dock. With no Henchman running nobody can open its
/// conversation to clear it, so it counts nothing; the lair still lists them.
fn unseen(needs: &[Need], henchman: Option<&PaneInfo>) -> usize {
    match henchman {
        Some(_) => needs.iter().filter(|n| !n.seen).count(),
        None => 0,
    }
}

static NEEDS: Mutex<Needs> = Mutex::new(Needs::new());

/// What makes two needs the same: their words, whatever the case or spacing.
fn words(text: &str) -> String {
    text.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

/// The `need_you` tool: `caller` is the Henchman's pane, checked already.
pub(crate) fn need_you(
    app: &AppHandle,
    state: &AppState,
    caller: &str,
    text: &str,
    task: Option<&str>,
) -> Result<Value> {
    let text = whole(text)?;
    let (task_id, key) = match task {
        Some(task) => task_named(state, task),
        None => (None, String::new()),
    };
    let need = Need {
        id: uuid::Uuid::new_v4().to_string(),
        at: Timestamp::now(),
        pane_id: caller.to_string(),
        task_id,
        key: Some(key).filter(|k| !k.is_empty()),
        text,
        answer: None,
        seen: false,
    };
    NEEDS.lock().raise(need.clone(), Instant::now())?;
    change(app, state, |lair| {
        lair.add_need(need);
        ((), true)
    });
    Ok(
        json!({ "told": true, "note": "Don't raise it again: it waits until the user answers or closes it, or you close it with need_done." }),
    )
}

fn whole(text: &str) -> Result<String> {
    let text = text.trim();
    match text.chars().count() {
        0 => Err(Error::Other("say what you need the user for".into())),
        n if n > HOLDS => Err(Error::Other(format!("that is {n} characters, of at most {HOLDS}: say it shorter"))),
        _ => Ok(text.to_string()),
    }
}

/// The user answers a need from its card (HAND-6). Kept with the need, on
/// disk, until the Henchman that raised it is told.
#[tauri::command]
pub async fn answer_need(app: AppHandle, id: String, answer: String) -> Result<Lair> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(Error::Other("An answer needs words.".into()));
        }
        let henchman = super::henchman::running(state)
            .ok_or_else(|| Error::Other("The Henchman is not running: wake it first, or open the task.".into()))?;
        let kept = change(&handle, state, |lair| {
            let need = lair.needs.iter_mut().find(|n| n.id == id && n.answer.is_none());
            let found = need.map(|n| (n.answer, n.seen) = (Some(answer.to_string()), true)).is_some();
            (found, found)
        });
        if !kept {
            return Err(Error::Other("It is settled already. Nothing was sent.".into()));
        }
        if !super::henchman_feed::busy(state, &henchman) {
            deliver(state, &henchman);
        }
        Ok(change(&handle, state, |lair| (lair.clone(), false)))
    })
    .await
}

/// Tell the Henchman what the user answered; whether there was anything. Only
/// while it is between turns.
pub(super) fn deliver(state: &AppState, henchman: &PaneInfo) -> bool {
    let answered = take_answered(state);
    if answered.is_empty() {
        return false;
    }
    let told = answered.iter().map(reply).collect::<Vec<_>>().join("\n\n");
    if let Err(e) = state.ptys.submit(&henchman.id, &told) {
        eprintln!("villain-layer: the Henchman could not be told an answer, and will be: {e}");
        put_back(state, answered);
        return false;
    }
    true
}

fn reply(need: &Need) -> String {
    let answer = need.answer.as_deref().unwrap_or_default();
    format!(
        "[villain-layer · the user's answer] You asked the user: \"{}\" Their answer: {answer}\n\nAct on it. What \
         an agent needs of it, pass on in the user's words. It is closed in the lair.",
        need.body()
    )
}

/// The `need_done` tool: a need the Henchman raised is settled. Listed in
/// Done for you, and may be raised again: it may have been wrong.
pub(crate) fn need_done(app: &AppHandle, state: &AppState, id: &str) -> Result<Value> {
    let need = change(app, state, |lair| {
        let need = lair.needs.iter().any(|n| n.id == id && n.answer.is_none()).then(|| lair.take_need(id)).flatten();
        let closed = need.is_some();
        (need, closed)
    })
    .ok_or_else(|| Error::NotFound("no open need has that id: work_overview lists them".into()))?;
    NEEDS.lock().forget(&need);
    did(app, state, need.task_id, need.key, format!("closed as settled: {}", cut(&need.text, QUOTES)));
    Ok(json!({ "closed": true }))
}

/// The open needs, put after what the Henchman is told, so it closes those
/// that are settled: a pull request it had asked the user to merge stayed
/// in Needs you for two days after it had merged.
pub(crate) fn still_open(needs: &[Need]) -> String {
    let mut open = needs.iter().filter(|n| n.answer.is_none()).peekable();
    if open.peek().is_none() {
        return String::new();
    }
    let mut m = String::from(
        "\n\nStill open with me. Close with need_done each that what you were told now, or work_overview, shows is settled:\n",
    );
    for n in open {
        m.push_str(&format!("- [{}] {}\n", n.id, cut(&n.body(), SAYS)));
    }
    m
}

/// The needs to banner now, and how many wait for the user on the dock
/// (HEN-13). Needs whose task is gone close here.
pub fn henchman_needs(app: &AppHandle, state: &AppState, panes: &[(PaneInfo, bool)]) -> (usize, Vec<Need>) {
    let henchman = panes.iter().map(|(p, _)| p).find(|p| p.running && is_henchman(p));
    let new = std::mem::take(&mut NEEDS.lock().new);
    let tasks: HashSet<String> = state.config.with(|c| c.tasks.iter().map(|t| t.id.clone()).collect());
    let waiting = change(app, state, |lair| {
        let seen = see(&mut lair.needs, henchman);
        let gone = lair.forget_gone(&tasks);
        (unseen(&lair.needs, henchman), seen || gone)
    });
    (waiting, new)
}

/// The panes as attention sees them (HEN-13): while a Henchman runs, the
/// agents it hears of neither ping nor count when they finish or exit, since
/// it handles them and reaches the user itself. A permission question, a
/// usage limit or a trust prompt still rings: only the user answers those.
pub fn henchman_quiet<'a>(state: &AppState, panes: &'a [(PaneInfo, bool)]) -> Cow<'a, [(PaneInfo, bool)]> {
    if !panes.iter().any(|(p, _)| p.running && is_henchman(p)) {
        return Cow::Borrowed(panes);
    }
    let heard = Heard::new(state, true, panes);
    Cow::Owned(
        panes
            .iter()
            .map(|(p, stopping)| {
                if p.kind == PaneKind::Agent && heard.hears(p) {
                    hushed(p, *stopping)
                } else {
                    (p.clone(), *stopping)
                }
            })
            .collect(),
    )
}

/// One the Henchman hears of: a finished turn reads as looked at, and an
/// exit as stopped on purpose, so neither is news.
fn hushed(p: &PaneInfo, stopping: bool) -> (PaneInfo, bool) {
    let mut p = p.clone();
    if p.activity == Activity::Done && p.notice.is_none() {
        p.activity = Activity::Idle;
    }
    let stopping = stopping || !p.running;
    (p, stopping)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(activity: Activity) -> PaneInfo {
        let now = Timestamp::now();
        PaneInfo {
            id: "p1".into(),
            task_id: "t1".into(),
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
            acp: true,
            loop_said: None,
            hand_back: None,
            held: false,
            spared: None,
        }
    }

    fn need(text: &str) -> Need {
        Need {
            id: text.into(),
            at: Timestamp::now(),
            pane_id: "h".into(),
            task_id: None,
            key: Some("ACME-12".into()),
            text: text.into(),
            answer: None,
            seen: false,
        }
    }

    #[test]
    fn a_finished_or_exited_agent_the_henchman_hears_is_not_news_but_a_question_still_is() {
        assert_eq!(hushed(&pane(Activity::Done), false).0.activity, Activity::Idle);
        assert_eq!(hushed(&pane(Activity::Asking), false).0.activity, Activity::Asking);
        let mut limited = pane(Activity::Done);
        limited.notice = Some("usage_limit".into());
        assert_eq!(hushed(&limited, false).0.activity, Activity::Done, "a usage limit is the user's");
        let mut gone = pane(Activity::Idle);
        gone.running = false;
        assert!(hushed(&gone, false).1, "an exit reads as stopped on purpose");
        assert!(!hushed(&pane(Activity::Working), false).1);
    }

    #[test]
    fn a_need_is_bannered_once_and_counted_until_the_user_opens_the_conversation() {
        let mut needs = Needs::default();
        let raised = need("needs the staging password");
        assert!(needs.raise(raised.clone(), Instant::now()).is_ok());
        assert_eq!(std::mem::take(&mut needs.new)[0].banner().1, "ACME-12: needs the staging password");
        let mut kept = vec![raised.clone()];
        let mut working = pane(Activity::Working);
        working.activity_since = raised.at - code_villain_time::SignedDuration::from_secs(5);
        assert!(!see(&mut kept, Some(&working)));
        assert_eq!(unseen(&kept, Some(&working)), 1);
        let mut unlooked = pane(Activity::Done);
        unlooked.activity_since = raised.at + code_villain_time::SignedDuration::from_secs(5);
        assert!(!see(&mut kept, Some(&unlooked)), "finished and not looked at");
        let mut looked = unlooked.clone();
        looked.activity = Activity::Idle;
        assert!(see(&mut kept, Some(&looked)));
        assert_eq!(unseen(&kept, Some(&looked)), 0);
        assert_eq!(kept.len(), 1, "seen, it stays in the lair until closed");
    }

    #[test]
    fn a_conversation_looked_at_before_the_need_does_not_close_it() {
        let raised = need("pick one");
        let mut kept = vec![raised.clone()];
        let mut earlier = pane(Activity::Idle);
        earlier.activity_since = raised.at - code_villain_time::SignedDuration::from_secs(30);
        assert!(!see(&mut kept, Some(&earlier)));
        assert_eq!(unseen(&kept, Some(&earlier)), 1);
        assert_eq!(unseen(&kept, None), 0, "with no Henchman, nobody holds the dock");
        assert!(!kept[0].seen, "but it is not seen either");
    }

    #[test]
    fn the_same_need_is_not_raised_twice_and_a_flood_is_cut_off() {
        let mut needs = Needs::default();
        let now = Instant::now();
        assert!(needs.raise(need("Merge #34?"), now).is_ok());
        assert!(needs.raise(need("merge   #34?"), now).is_err(), "the same words");
        for n in 1..PER_HOUR {
            assert!(needs.raise(need(&format!("thing {n}")), now).is_ok());
        }
        assert!(needs.raise(need("one more"), now).is_err());
    }

    #[test]
    fn a_long_question_is_kept_whole_and_only_its_banner_is_cut() {
        let long = "é".repeat(900);
        let need = Need { text: whole(&format!(" {long} ")).unwrap(), key: Some("ACME-1".into()), ..need("x") };
        assert!(need.body().ends_with(&long));
        assert!(need.banner().1.chars().count() <= SAYS + 1);
        assert!(whole(&"a".repeat(1201)).unwrap_err().to_string().contains("1201"));
        assert!(whole("  ").is_err());
    }

    #[test]
    fn an_answer_goes_with_the_question_and_what_is_open_is_named_by_its_id() {
        let mut need = Need { id: "n1".into(), key: Some("ACME-1".into()), ..need("Preview it?") };
        assert!(still_open(std::slice::from_ref(&need)).contains("- [n1] ACME-1: Preview it?"));
        need.answer = Some("Yes, only the portal".into());
        let said = reply(&need);
        assert!(said.contains("\"ACME-1: Preview it?\"") && said.contains("Yes, only the portal"), "{said}");
        assert!(still_open(&[]).is_empty() && still_open(&[need]).is_empty(), "answered already");
    }
}
