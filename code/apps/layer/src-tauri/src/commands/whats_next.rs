//! "What's next?" (HAND-2): an agent in a task that stops without saying
//! why is asked once, by Layer, two minutes later. The user went round their
//! tasks asking exactly that. Run from the attention pass (`attention.rs`).

use std::collections::{HashMap, HashSet};

use code_villain_time::{SignedDuration, Timestamp};
use parking_lot::Mutex;

use crate::pty::{Activity, PaneInfo};

use super::henchman_orders::driven_by_epic_chats;
use super::panes::hand_over;
use super::routine_watch::Hidden;
use super::AppState;

/// How long an agent has been still before it is asked: a moment is only
/// the user reading what it said.
const AFTER: SignedDuration = SignedDuration::from_mins(2);
/// Asked at the same time at most: each answer is a turn, paid for.
const AT_ONCE: usize = 3;
/// An agent that has not started on the question by now is not going to.
const STARTS_WITHIN: SignedDuration = SignedDuration::from_mins(1);
/// Where the question is left when it is too long to type.
const FILE: &str = "WHATS_NEXT.md";

const ASK: &str = "[villain-layer · what's next] You stopped without saying why. If steps of your plan are \
    left, go on. Otherwise call hand_back on villain-layer: done, waiting (for whom or what, never the user), \
    or a decision, which is anything the user is next for, their approval or a merge too, with options. If you don't have that tool, say it in one line.";

/// What "Ask what's next" (HAND-7) and the attention pass share.
#[derive(Default)]
struct Everyone {
    /// The open agents it would ask, as of the last pass.
    askable: HashSet<String>,
    /// Those it asked for, until they are asked.
    wanted: HashSet<String>,
}

static EVERYONE: Mutex<Option<Everyone>> = Mutex::new(None);

fn everyone<T>(f: impl FnOnce(&mut Everyone) -> T) -> T {
    f(EVERYONE.lock().get_or_insert_with(Everyone::default))
}

/// How many open agents "Ask what's next" would ask, and how many it has
/// still to ask.
pub(super) fn askable() -> (usize, usize) {
    everyone(|e| (e.askable.len(), e.wanted.len()))
}

pub(super) fn ask_everyone() {
    everyone(|e| e.wanted.extend(e.askable.drain()));
}

/// Whether it has still to be asked.
pub(super) fn wants(pane: &str) -> bool {
    everyone(|e| e.wanted.contains(pane))
}

pub(super) fn ask(pane: String) {
    everyone(|e| e.wanted.insert(pane));
}

pub(super) fn ask_nobody() {
    everyone(|e| e.wanted.clear());
}

/// When an agent was asked, and how many turns it had ended by then.
#[derive(Debug, Clone, Copy)]
struct Asked {
    turns: u64,
    at: Timestamp,
}

/// Who was asked, and who had stopped before Layer looked.
#[derive(Default)]
pub struct WhatsNext {
    /// Turns ended by each agent at the first pass; None until then. Those
    /// that stay there stopped before, and are left as they are.
    before: Option<HashMap<String, u64>>,
    asked: HashMap<String, Asked>,
    /// The user wants these asked, whenever they stopped (HAND-7).
    wanted: HashSet<String>,
}

impl WhatsNext {
    /// Ask those that are due. Returns the agents nobody need hear of yet:
    /// about to be asked, or asked and not started on it.
    pub fn pass(&mut self, state: &AppState, panes: &[(PaneInfo, bool)], hidden: &Hidden) -> HashSet<String> {
        let panes: Vec<(&PaneInfo, u64)> =
            panes.iter().map(|(p, _)| (p, state.ptys.turns(&p.id).map(|t| *t.borrow()).unwrap_or_default())).collect();
        let skip = skipped(state, &panes, hidden);
        let now = Timestamp::now();
        // Nothing is typed after a line of the user's, nor before it can be read.
        let ready = |id: &str| state.ptys.takes_a_line(id).unwrap_or(false);
        // Left at the prompt, it is the user's to send or clear.
        let typed = |id: &str| state.ptys.typed_at(id).unwrap_or(false);
        let wanted = everyone(|e| {
            let there: HashMap<&str, (&PaneInfo, u64)> = panes.iter().map(|(p, t)| (p.id.as_str(), (*p, *t))).collect();
            // One opened since `panes` was read is in the next.
            e.wanted.retain(|id| match there.get(id.as_str()) {
                Some((p, turns)) => !typed(id) && (starting(p, *turns) || self.could_ask(p, *turns, &skip)),
                None => state.ptys.info(id).is_ok(),
            });
            e.wanted.iter().filter(|id| ready(id)).cloned().collect()
        });
        self.wanted = wanted;
        let mut asked = HashSet::new();
        let mut unreachable = HashSet::new();
        for id in self.due(&panes, &skip, now) {
            let sent = state
                .ptys
                .info(&id)
                .and_then(|p| state.config.task(&p.task_id))
                .and_then(|task| hand_over(state, &task, &id, FILE, ASK));
            if let Err(e) = sent {
                eprintln!("villain-layer: could not ask an agent what is next: {e}");
                self.asked.remove(&id);
                unreachable.insert(id.clone());
            }
            asked.insert(id);
        }
        let mut held = self.held(&panes, &skip, now);
        held.retain(|id| !unreachable.contains(id));
        everyone(|e| {
            // Only those asked now: another may have been once, long ago.
            e.wanted.retain(|id| !asked.contains(id));
            let could = panes.iter().filter(|(p, turns)| self.could_ask(p, *turns, &skip) && ready(&p.id));
            e.askable = could.map(|(p, _)| p.id.clone()).filter(|id| !e.wanted.contains(id)).collect();
        });
        held
    }

    /// The agents to ask now, taken as asked.
    fn due(&mut self, panes: &[(&PaneInfo, u64)], skip: &HashSet<String>, now: Timestamp) -> Vec<String> {
        if self.before.is_none() {
            self.before = Some(panes.iter().map(|(p, turns)| (p.id.clone(), *turns)).collect());
        }
        let present: HashSet<&str> = panes.iter().map(|(p, _)| p.id.as_str()).collect();
        self.asked.retain(|id, _| present.contains(id.as_str()));
        let busy = panes
            .iter()
            .filter(|(p, turns)| self.asked.get(&p.id).is_some_and(|a| a.turns == *turns && !a.given_up(p, now)))
            .count();
        let mut due: Vec<(&PaneInfo, u64)> = panes
            .iter()
            .filter(|(p, turns)| {
                (self.to_ask(p, *turns, skip) && now - p.activity_since >= AFTER)
                    || (self.wanted.contains(&p.id) && self.could_ask(p, *turns, skip))
            })
            .copied()
            .collect();
        // The one that has waited longest first.
        due.sort_by_key(|(p, _)| p.activity_since);
        due.truncate(AT_ONCE.saturating_sub(busy));
        due.into_iter()
            .map(|(p, turns)| {
                self.asked.insert(p.id.clone(), Asked { turns, at: now });
                p.id.clone()
            })
            .collect()
    }

    /// Stopped without a word, and not asked since the user last had it work.
    fn to_ask(&self, p: &PaneInfo, turns: u64, skip: &HashSet<String>) -> bool {
        let stopped_before = self.before.as_ref().is_some_and(|b| b.get(&p.id) == Some(&turns));
        silent(p) && !stopped_before && self.could_ask(p, turns, skip)
    }

    /// Stopped without a word, also long ago or looked at since.
    fn could_ask(&self, p: &PaneInfo, turns: u64, skip: &HashSet<String>) -> bool {
        // The turn right after the question is its answer: said nothing in
        // that either, it is the user's.
        let asked = self.asked.get(&p.id).is_some_and(|a| turns <= a.turns + 1);
        stopped(p) && !skip.contains(&p.id) && !asked
    }

    fn held(&self, panes: &[(&PaneInfo, u64)], skip: &HashSet<String>, now: Timestamp) -> HashSet<String> {
        panes
            .iter()
            .filter(|(p, turns)| {
                let asked = self.asked.get(&p.id).filter(|a| a.turns == *turns);
                silent(p) && (self.to_ask(p, *turns, skip) || asked.is_some_and(|a| !a.given_up(p, now)))
            })
            .map(|(p, _)| p.id.clone())
            .collect()
    }
}

impl Asked {
    fn given_up(&self, p: &PaneInfo, now: Timestamp) -> bool {
        !p.running || (p.activity != Activity::Working && now - self.at >= STARTS_WITHIN)
    }
}

/// An agent in a task that finished, not yet looked at, with no word why.
fn silent(p: &PaneInfo) -> bool {
    stopped(p) && p.activity == Activity::Done
}

/// One just opened reads as at work until it has been quiet a moment.
fn starting(p: &PaneInfo, turns: u64) -> bool {
    p.stopped_without_a_word() && p.running && p.activity == Activity::Working && turns == 0
}

fn stopped(p: &PaneInfo) -> bool {
    p.stopped_without_a_word()
        && p.running
        && matches!(p.activity, Activity::Done | Activity::Idle)
        && p.notice.is_none()
}

/// The agents that are somebody else's to ask: left alone, an epic's chat, a
/// routine's, or in a task that has merged.
fn skipped(state: &AppState, panes: &[(&PaneInfo, u64)], hidden: &Hidden) -> HashSet<String> {
    let all: Vec<&PaneInfo> = panes.iter().map(|(p, _)| *p).collect();
    let tasks = left_out(state, &all);
    all.into_iter()
        .filter(|p| {
            hidden.quiet.contains(&p.id)
                || hidden.from_watch.contains(&p.id)
                || hidden.from_henchman.contains(&p.id)
                || tasks.contains(&p.task_id)
        })
        .map(|p| p.id.clone())
        .collect()
}

/// The tasks whose agents are not asked: left alone, driven by an epic's
/// chat, or merged.
pub(super) fn left_out(state: &AppState, panes: &[&PaneInfo]) -> HashSet<String> {
    let mut tasks: HashSet<String> = state.config.with(|c| {
        let mut tasks = c.henchman.left_alone.clone();
        tasks.extend(driven_by_epic_chats(&c.tasks, panes));
        tasks.into_iter().collect()
    });
    let prs = state.prs_seen.lock();
    let merged =
        |rows: &[super::github::CheckoutPr]| super::merged_tasks::read(rows) == super::merged_tasks::Read::Merged;
    tasks.extend(prs.iter().filter(|(_, rows)| merged(rows)).map(|(id, _)| id.clone()));
    tasks
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::commands::CHAT_TASK_ID;
    use crate::hand_back::HandBack;
    use crate::pty::PaneKind;

    fn at(secs: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_secs(1_000_000 + secs)
    }

    pub(crate) fn pane(id: &str, activity: Activity, since: i64) -> PaneInfo {
        PaneInfo {
            id: id.into(),
            task_id: "t1".into(),
            checkout_id: None,
            kind: PaneKind::Agent,
            title: "Claude Code".into(),
            agent_id: Some("claude".into()),
            cwd: "/w".into(),
            running: true,
            exit_code: None,
            started_at: at(0),
            last_output_at: at(0),
            notice: None,
            stuck: None,
            loop_said: None,
            hand_back: None,
            held: false,
            activity,
            activity_since: at(since),
            topic: None,
            acp: false,
            spared: None,
        }
    }

    /// Layer has looked once, with nobody there.
    fn started() -> WhatsNext {
        let mut w = WhatsNext::default();
        assert!(w.due(&[], &HashSet::new(), at(0)).is_empty());
        w
    }

    fn due(w: &mut WhatsNext, p: &PaneInfo, turns: u64, now: i64) -> usize {
        w.due(&[(p, turns)], &HashSet::new(), at(now)).len()
    }

    #[test]
    fn an_agent_that_stopped_without_a_word_is_asked_after_two_minutes_and_once() {
        let mut w = started();
        let p = pane("a", Activity::Done, 0);
        assert_eq!(due(&mut w, &p, 1, 119), 0);
        assert_eq!(due(&mut w, &p, 1, 120), 1);
        assert_eq!(due(&mut w, &p, 1, 125), 0);
        assert_eq!(due(&mut w, &pane("a", Activity::Working, 126), 1, 130), 0);
        // Its answer ended without a hand-back, and its CLI says done again a
        // minute later about the same turn.
        assert_eq!(due(&mut w, &pane("a", Activity::Done, 200), 2, 900), 0);
        assert_eq!(due(&mut w, &pane("a", Activity::Done, 260), 2, 9000), 0);
        // The user had it work again, and it stopped the same way.
        assert_eq!(due(&mut w, &pane("a", Activity::Done, 9100), 3, 9300), 1);
    }

    #[test]
    fn one_you_looked_at_is_left_to_you() {
        assert_eq!(due(&mut started(), &pane("a", Activity::Idle, 0), 1, 9000), 0);
    }

    #[test]
    fn agents_idle_when_layer_started_are_not_asked() {
        let mut w = WhatsNext::default();
        let p = pane("a", Activity::Done, 0);
        assert_eq!(due(&mut w, &p, 1, 9000), 0);
        assert_eq!(due(&mut w, &p, 1, 9005), 0);
        assert_eq!(due(&mut w, &pane("a", Activity::Done, 9100), 2, 9300), 1);
    }

    #[test]
    fn asked_for_by_the_user_one_idle_since_before_is_asked_once() {
        let mut w = WhatsNext::default();
        let p = pane("a", Activity::Idle, 0);
        assert_eq!(due(&mut w, &p, 0, 9000), 0);
        w.wanted.insert("a".into());
        assert_eq!(due(&mut w, &p, 0, 9005), 1);
        assert_eq!(due(&mut w, &p, 0, 9010), 0);
        assert_eq!(due(&mut w, &pane("a", Activity::Idle, 9100), 1, 9300), 0, "that turn was its answer");
        // Not one at work, nor one left alone.
        w.wanted.insert("b".into());
        assert_eq!(due(&mut w, &pane("b", Activity::Working, 0), 0, 9000), 0);
        let (b, skip) = (pane("b", Activity::Idle, 0), HashSet::from(["b".to_string()]));
        assert!(w.due(&[(&b, 0)], &skip, at(9000)).is_empty());
    }

    #[test]
    fn one_layer_opened_reads_as_at_work_while_it_starts() {
        assert!(starting(&pane("a", Activity::Working, 0), 0));
        assert!(!starting(&pane("a", Activity::Working, 0), 1), "the user has it work");
        assert!(!starting(&pane("a", Activity::Idle, 0), 0));
    }

    #[test]
    fn one_asked_long_ago_can_be_asked_again_by_the_user() {
        let mut w = started();
        assert_eq!(due(&mut w, &pane("a", Activity::Done, 0), 1, 120), 1);
        w.wanted.insert("a".into());
        assert_eq!(due(&mut w, &pane("a", Activity::Idle, 200), 2, 900), 0, "that turn was its answer");
        assert_eq!(due(&mut w, &pane("a", Activity::Idle, 5000), 3, 9000), 1);
    }

    #[test]
    fn at_most_three_are_asked_at_a_time() {
        let mut w = started();
        let skip = HashSet::new();
        let mut five: Vec<PaneInfo> = (0..5).map(|i| pane(&format!("p{i}"), Activity::Done, i)).collect();
        let first = w.due(&five.iter().map(|p| (p, 1)).collect::<Vec<_>>(), &skip, at(300));
        assert_eq!(first, ["p0", "p1", "p2"]);
        for p in five.iter_mut().take(3) {
            p.activity = Activity::Working;
        }
        assert!(w.due(&five.iter().map(|p| (p, 1)).collect::<Vec<_>>(), &skip, at(500)).is_empty());
        five[0].activity = Activity::Done;
        let turns = |i: usize| if i == 0 { 2 } else { 1 };
        let now: Vec<_> = five.iter().enumerate().map(|(i, p)| (p, turns(i))).collect();
        assert_eq!(w.due(&now, &skip, at(600)), ["p3"]);
    }

    #[test]
    fn one_that_never_starts_on_the_question_frees_its_place_and_is_told_of() {
        let mut w = started();
        let p = pane("a", Activity::Done, 0);
        assert_eq!(due(&mut w, &p, 1, 120), 1);
        assert!(w.held(&[(&p, 1)], &HashSet::new(), at(150)).contains("a"));
        assert!(w.held(&[(&p, 1)], &HashSet::new(), at(200)).is_empty());
    }

    #[test]
    fn chats_shells_skipped_panes_and_ones_that_handed_back_are_not_asked() {
        let done = || pane("a", Activity::Done, 0);
        let said = HandBack::from_args(&serde_json::json!({ "state": "done", "text": "It is." }), at(0)).unwrap();
        for p in [
            PaneInfo { task_id: CHAT_TASK_ID.into(), ..done() },
            PaneInfo { kind: PaneKind::Shell, ..done() },
            PaneInfo { running: false, ..done() },
            PaneInfo { notice: Some("usage_limit".into()), ..done() },
            PaneInfo { loop_said: Some("passed its checks".into()), ..done() },
            PaneInfo { hand_back: Some(said), ..done() },
        ] {
            assert_eq!(due(&mut started(), &p, 1, 9000), 0, "{p:?}");
        }
        let skip = HashSet::from(["a".to_string()]);
        assert!(started().due(&[(&done(), 1)], &skip, at(9000)).is_empty());
    }

    #[test]
    fn nobody_hears_of_one_that_is_about_to_be_asked() {
        let mut w = started();
        let p = pane("a", Activity::Done, 0);
        assert_eq!(due(&mut w, &p, 1, 10), 0);
        assert!(w.held(&[(&p, 1)], &HashSet::new(), at(10)).contains("a"));
        // Said nothing again: now it is news.
        assert_eq!(due(&mut w, &p, 1, 120), 1);
        assert!(w.held(&[(&pane("a", Activity::Done, 200), 2)], &HashSet::new(), at(200)).is_empty());
    }
}
