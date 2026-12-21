//! What of a pull request goes to its task's agent by itself (NEWS-*): the
//! rules, over what was read of it and what was handed over before. The
//! looking and sending is `pr_news_watch.rs`'s.

use std::collections::{BTreeMap, HashMap, HashSet};

use code_villain_time::{SignedDuration, Timestamp};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::config::pr_news::{Handed, LastSent};
use crate::error::Result;
use crate::integrations::github::{review::CONTEXT as LAYERS_REVIEW, CheckRun, PullRequest};
use crate::pty::{Activity, PaneInfo, PaneKind};

use super::github::CheckoutPr;
use super::henchman_tools::failed;
use super::pr_choose::{check_key, entries, Entry};
use super::pr_feedback::{feedback_summary, FeedbackItem, RepoFeedback};
use super::AppState;

/// What was said waits this long at most for checks that still run.
const SAID_WAITS: SignedDuration = SignedDuration::from_mins(10);
/// A failed check waits longer for the others: one that hangs is not worth
/// more.
const CHECKS_WAIT: SignedDuration = SignedDuration::from_hours(1);
/// The same check sent for this many commits in a row is not sent again.
const ROUNDS: usize = 3;
/// A turn that ended this moment may be about to go on.
const STILL: SignedDuration = SignedDuration::from_secs(5);
/// Keys remembered per task.
const KEEP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Kind {
    Said,
    Check,
    Conflict,
}

/// Something that looks new, from the light read of every sweep.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Candidate {
    pub checkout_id: String,
    pub kind: Kind,
    pub key: String,
    /// The check's name, for a check.
    pub name: String,
}

fn after(at: Option<&str>, since: Timestamp) -> bool {
    at.and_then(|a| a.parse::<Timestamp>().ok()).is_some_and(|a| a > since)
}

fn failing_key(checkout_id: &str, name: &str) -> String {
    format!("{checkout_id}:{name}")
}

/// Open, and opened by the account Layer reads GitHub as: another's pull
/// request is not this agent's to change.
fn own_open(row: &CheckoutPr) -> Option<&PullRequest> {
    row.pr.as_ref().filter(|pr| pr.state == "open" && row.said.mine)
}

fn conflict_key(row: &CheckoutPr, pr: &PullRequest) -> String {
    format!("x:{}#{}@{}", row.checkout_id, pr.number, pr.head_sha)
}

/// Its checks but for Layer's own review, which stands as pending until
/// someone asks for one and has its own way to an agent (REVW-16).
fn ci(row: &CheckoutPr) -> impl Iterator<Item = &CheckRun> {
    row.checks.iter().filter(|c| c.name != LAYERS_REVIEW)
}

/// In conflict, having been seen without one.
fn conflict<'a>(kept: &Handed, row: &CheckoutPr, pr: &'a PullRequest) -> Option<&'a PullRequest> {
    let was_clean = kept.merged_cleanly.get(&row.checkout_id) == Some(&pr.number);
    let dirty = pr.mergeable_state.as_deref() == Some("dirty");
    (dirty && was_clean && !kept.sent.contains(&conflict_key(row, pr))).then_some(pr)
}

pub(super) fn candidates(kept: &Handed, bots: &[String], since: Timestamp, rows: &[CheckoutPr]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for row in rows {
        let Some(pr) = own_open(row) else { continue };
        let mut add = |kind, key, name: &str| {
            out.push(Candidate { checkout_id: row.checkout_id.clone(), kind, key, name: name.into() })
        };
        for e in entries(&row.checkout_id, &pr.head_sha, &row.said, &[], &kept.sent, bots) {
            if e.goes_by_itself() && after(e.at.as_deref(), since) {
                add(Kind::Said, e.key, "");
            }
        }
        for c in ci(row).filter(|c| failed(c.conclusion.as_deref())) {
            let key = check_key(&row.checkout_id, &pr.head_sha, &c.name);
            if !kept.sent.contains(&key) && after(c.at.as_deref(), since) {
                add(Kind::Check, key, &c.name);
            }
        }
        if conflict(kept, row, pr).is_some() {
            add(Kind::Conflict, conflict_key(row, pr), "");
        }
    }
    out
}

/// Whether to let checks that still run finish first, so a review and what
/// failed beside it go as one message.
pub(super) fn wait_for_checks(rows: &[CheckoutPr], found: &[Candidate], waited: SignedDuration) -> bool {
    let limit = if found.iter().any(|c| c.kind != Kind::Check) { SAID_WAITS } else { CHECKS_WAIT };
    waited < limit
        && rows
            .iter()
            .any(|r| found.iter().any(|c| c.checkout_id == r.checkout_id) && ci(r).any(|c| c.status != "completed"))
}

/// The agent that worked last in one of these checkouts, or in the task.
/// One at work now counts as last, and is waited for.
pub(super) fn target<'a>(panes: &'a [PaneInfo], checkouts: &HashSet<&str>) -> Option<&'a PaneInfo> {
    let agents = || panes.iter().filter(|p| p.running && p.kind == PaneKind::Agent);
    let last = |of: Vec<&'a PaneInfo>| of.into_iter().max_by_key(|p| (busy(p), p.activity_since));
    last(agents().filter(|p| p.checkout_id.as_deref().is_some_and(|c| checkouts.contains(c))).collect())
        .or_else(|| last(agents().collect()))
}

fn busy(p: &PaneInfo) -> bool {
    matches!(p.activity, Activity::Working | Activity::Asking)
}

/// Whether it can be told now: stopped, and neither asking, waiting for the
/// user's decision, nor out of budget. A loop between two
/// turns reads as working.
pub(super) fn ready(p: &PaneInfo, now: Timestamp) -> bool {
    p.running
        && matches!(p.activity, Activity::Done | Activity::Idle)
        && p.notice.is_none()
        && !crate::hand_back::decides(p)
        && now - p.activity_since >= STILL
}

/// What a full read says to send.
#[derive(Default)]
pub(super) struct Found {
    pub send: Vec<Entry>,
    /// Checks sent `ROUNDS` times in a row that failed again.
    pub stuck: Vec<Candidate>,
    /// Something could not be read, or was read of another commit than the
    /// rows: to be looked at again.
    pub again: bool,
}

/// What to send of `found`, from a full read.
pub(super) fn choose(
    kept: &Handed,
    since: Timestamp,
    rows: &[CheckoutPr],
    found: &[Candidate],
    read: Vec<RepoFeedback>,
) -> Found {
    let mut out = Found::default();
    let mut read: HashMap<String, RepoFeedback> = read.into_iter().map(|r| (r.checkout_id.clone(), r)).collect();
    for row in rows {
        let mine: Vec<&Candidate> = found.iter().filter(|c| c.checkout_id == row.checkout_id).collect();
        let (Some(pr), false) = (own_open(row), mine.is_empty()) else { continue };
        let Some(full) = read
            .remove(&row.checkout_id)
            .filter(|f| f.error.is_none() && f.number == pr.number && f.head == pr.head_sha)
        else {
            // The others' news does not wait for this one.
            out.again = true;
            continue;
        };
        let checks: Vec<&Candidate> = mine.into_iter().filter(|c| c.kind == Kind::Check).collect();
        let (failures, said): (Vec<Entry>, Vec<Entry>) =
            full.items.into_iter().partition(|e| matches!(e.item, FeedbackItem::Check { .. }));
        out.send.extend(said.into_iter().filter(|e| e.goes_by_itself() && after(e.at.as_deref(), since)));
        if full.checks_unread {
            out.again |= !checks.is_empty();
        } else {
            for c in checks {
                if kept.failing.get(&failing_key(&row.checkout_id, &c.name)).map_or(0, Vec::len) >= ROUNDS {
                    out.stuck.push(c.clone());
                } else if let Some(e) = failures.iter().find(|e| e.key == c.key && !e.unvouched) {
                    out.send.push(e.clone());
                } else {
                    out.send.extend(bare_check(row, c));
                }
            }
        }
        if let Some(pr) = conflict(kept, row, pr) {
            let item = FeedbackItem::Conflict {
                checkout_id: row.checkout_id.clone(),
                base: pr.base.clone(),
                url: pr.url.clone(),
            };
            out.send.push(entry(conflict_key(row, pr), item));
        }
    }
    out
}

fn entry(key: String, item: FeedbackItem) -> Entry {
    Entry { key, item, why: Vec::new(), resolved: false, at: None, unvouched: false }
}

/// A failure as its name and its link: a commit status, which GitHub keeps no
/// account of, or a check whose account an app wrote that nobody approved.
fn bare_check(row: &CheckoutPr, c: &Candidate) -> Option<Entry> {
    let run = row.checks.iter().find(|r| r.name == c.name && failed(r.conclusion.as_deref()))?;
    let item = FeedbackItem::Check {
        checkout_id: row.checkout_id.clone(),
        name: run.name.clone(),
        conclusion: run.conclusion.clone().unwrap_or_default(),
        url: run.url.clone(),
        summary: String::new(),
        log: None,
    };
    Some(entry(c.key.clone(), item))
}

/// Remember what a read shows: a pull request without a conflict, and checks
/// that pass.
pub(super) fn learn(kept: &mut Handed, rows: &[CheckoutPr]) {
    for row in rows {
        let Some(pr) = own_open(row) else { continue };
        if !matches!(pr.mergeable_state.as_deref(), None | Some("dirty" | "unknown")) {
            kept.merged_cleanly.insert(row.checkout_id.clone(), pr.number);
        }
        // Not merely gone: a check that waits for another has no run yet.
        let passed = |name: &str| {
            row.checks.iter().filter(|c| c.name == name).all(|c| c.conclusion.as_deref() == Some("success"))
                && row.checks.iter().any(|c| c.name == name)
        };
        let of = format!("{}:", row.checkout_id);
        kept.failing.retain(|key, _| key.strip_prefix(&of).is_none_or(|name| !passed(name)));
    }
}

/// Add keys to a list of them, letting the oldest go.
pub(super) fn remember_keys(list: &mut Vec<String>, keys: impl IntoIterator<Item = String>) {
    for key in keys {
        if !list.contains(&key) {
            list.push(key);
        }
    }
    let over = list.len().saturating_sub(KEEP);
    list.drain(..over);
}

/// Count the commits a check was sent for.
pub(super) fn count_rounds(kept: &mut Handed, sent: &[Entry], rows: &[CheckoutPr]) {
    for e in sent {
        let FeedbackItem::Check { checkout_id, name, .. } = &e.item else { continue };
        let head = rows.iter().find(|r| r.checkout_id == *checkout_id).and_then(|r| r.pr.as_ref());
        if let Some(pr) = head {
            let on = kept.failing.entry(failing_key(checkout_id, name)).or_default();
            if !on.contains(&pr.head_sha) {
                on.push(pr.head_sha.clone());
            }
        }
    }
}

/// What to say on each pull request's card.
fn note_last(kept: &mut Handed, items: &[&FeedbackItem], rows: &[CheckoutPr], agent: &str) {
    let mut by: BTreeMap<&str, Vec<FeedbackItem>> = BTreeMap::new();
    for item in items {
        by.entry(item.checkout_id()).or_default().push((*item).clone());
    }
    for (checkout, items) in by {
        let row = rows.iter().find(|r| r.checkout_id == checkout);
        if let Some(pr) = row.and_then(|r| r.pr.as_ref()) {
            let what = feedback_summary(&items);
            let last = LastSent { number: pr.number, at: Timestamp::now(), agent: agent.into(), what };
            kept.last.insert(checkout.to_string(), last);
        }
    }
}

/// Change what is remembered of a task, dropping tasks that are gone.
pub(super) fn remember(state: &AppState, task_id: &str, f: impl FnOnce(&mut Handed)) -> Result<()> {
    state.config.update(|c| {
        let ids: HashSet<&str> = c.tasks.iter().map(|t| t.id.as_str()).collect();
        c.pr_news.tasks.retain(|id, _| ids.contains(id.as_str()));
        if ids.contains(task_id) {
            f(c.pr_news.tasks.entry(task_id.to_string()).or_default());
        }
    })
}

/// What reached an agent, for the window (`prs:sent`).
#[derive(Clone, Serialize)]
struct Sent<'a> {
    task_id: &'a str,
    keys: &'a [String],
}

/// Remember a message that reached an agent, and tell the window.
pub(super) fn handed(
    app: &AppHandle,
    state: &AppState,
    task_id: &str,
    agent: &str,
    items: &[&FeedbackItem],
    keys: Vec<String>,
    f: impl FnOnce(&mut Handed),
) -> Result<()> {
    let rows = state.prs_seen.lock().get(task_id).cloned().unwrap_or_default();
    remember(state, task_id, |kept| {
        remember_keys(&mut kept.sent, keys.iter().cloned());
        note_last(kept, items, &rows, agent);
        f(kept);
    })?;
    let _ = app.emit("prs:sent", Sent { task_id, keys: &keys });
    Ok(())
}

/// Feedback picked by hand reached an agent (PR-6). With no `pane_id`, only
/// the keys are kept: the list the window kept itself before.
#[tauri::command]
pub async fn feedback_sent(
    app: AppHandle,
    task_id: String,
    pane_id: Option<String>,
    items: Vec<FeedbackItem>,
    keys: Vec<String>,
) -> Result<()> {
    let handle = app.clone();
    super::blocking(app, move |state| {
        let Some(id) = pane_id else {
            return remember(state, &task_id, |kept| remember_keys(&mut kept.sent, keys));
        };
        let agent = state.ptys.info(&id)?.title;
        let items: Vec<&FeedbackItem> = items.iter().collect();
        handed(&handle, state, &task_id, &agent, &items, keys, |_| {})
    })
    .await
}

/// The last feedback handed to an agent, by checkout.
#[tauri::command]
pub fn last_feedback_sent(state: tauri::State<AppState>, task_id: String) -> HashMap<String, LastSent> {
    state.config.with(|c| c.pr_news.of(&task_id).last)
}

/// Whether Layer sends news in this task by itself.
pub(super) fn eligible(state: &AppState, task_id: &str) -> bool {
    state.config.with(|c| {
        c.ui.send_pr_news
            && !c.henchman.left_alone.iter().any(|k| k == task_id)
            && c.tasks.iter().any(|t| t.id == task_id && !t.epic && t.review.is_none())
    })
}

/// What Layer is about to send, so the Henchman is not told of it too: it
/// would send its own version (NEWS-7).
pub(super) fn will_send(state: &AppState, task_id: &str, rows: &[CheckoutPr]) -> HashSet<(String, Kind)> {
    let Some(since) = state.config.with(|c| c.pr_news.since).filter(|_| eligible(state, task_id)) else {
        return HashSet::new();
    };
    let (kept, bots) = state.config.with(|c| (c.pr_news.of(task_id), c.ui.trusted_bots.clone()));
    candidates(&kept, &bots, since, rows).into_iter().map(|c| (c.checkout_id, c.kind)).collect()
}

/// `found` on one pull request, in the words the Henchman's news has.
pub(super) fn words(found: &[&Candidate]) -> Vec<String> {
    let names: Vec<&str> = found.iter().filter(|c| c.kind == Kind::Check).map(|c| c.name.as_str()).collect();
    let said = found.iter().filter(|c| c.kind == Kind::Said).count();
    let mut out = Vec::new();
    if !names.is_empty() {
        out.push(format!("checks failed: {}", names.join(", ")));
    }
    if said > 0 {
        out.push(format!("{said} comment{} to answer", if said == 1 { "" } else { "s" }));
    }
    if found.iter().any(|c| c.kind == Kind::Conflict) {
        out.push("conflicts with its base".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::auto_finish::tests::row as pr_row;
    use crate::commands::pr_choose::tests::{note, said, thread};
    use crate::commands::whats_next::tests::pane;
    use crate::integrations::github::{CheckRun, FailedCheck, Note, PrFeedback};

    fn since() -> Timestamp {
        "2026-12-21T10:00:00Z".parse().unwrap()
    }

    /// An open pull request of yours on commit `head`, saying `f`.
    fn row(head: &str, f: PrFeedback) -> CheckoutPr {
        let mut r = pr_row("open", false);
        if let Some(pr) = r.pr.as_mut() {
            pr.head_sha = head.into();
            pr.mergeable_state = Some("clean".into());
        }
        r.said = f;
        r
    }

    fn quiet() -> PrFeedback {
        said(vec![], vec![], vec![])
    }

    fn reviewed() -> PrFeedback {
        said(vec![thread(vec![note("ana", "u1")])], vec![], vec![])
    }

    fn check(name: &str, conclusion: Option<&str>) -> CheckRun {
        CheckRun {
            name: name.into(),
            status: if conclusion.is_some() { "completed" } else { "in_progress" }.into(),
            conclusion: conclusion.map(str::to_string),
            url: None,
            at: Some(LATER.into()),
        }
    }

    fn failed_on(head: &str, name: &str) -> CheckoutPr {
        CheckoutPr { checks: vec![check(name, Some("failure"))], ..row(head, quiet()) }
    }

    fn dirty(mut r: CheckoutPr) -> CheckoutPr {
        if let Some(pr) = r.pr.as_mut() {
            pr.mergeable_state = Some("dirty".into());
        }
        r
    }

    fn failure(name: &str, at: &str) -> FailedCheck {
        FailedCheck {
            name: name.into(),
            conclusion: "failure".into(),
            url: None,
            summary: String::new(),
            log: None,
            at: Some(at.into()),
            app: "github-actions".into(),
            job_id: None,
        }
    }

    /// The full read of `r`, with these checks' accounts.
    fn full(r: &CheckoutPr, checks: &[FailedCheck], kept: &Handed) -> RepoFeedback {
        let pr = r.pr.as_ref().unwrap();
        RepoFeedback {
            checkout_id: r.checkout_id.clone(),
            repo: r.repo.clone(),
            source: None,
            number: pr.number,
            title: String::new(),
            url: String::new(),
            items: entries(&r.checkout_id, &pr.head_sha, &r.said, checks, &kept.sent, &[]),
            head: pr.head_sha.clone(),
            checks_unread: false,
            error: None,
        }
    }

    fn candidates(kept: &Handed, since: Timestamp, rows: &[CheckoutPr]) -> Vec<Candidate> {
        super::candidates(kept, &[], since, rows)
    }

    fn kinds(kept: &Handed, r: &CheckoutPr) -> Vec<Kind> {
        candidates(kept, since(), std::slice::from_ref(r)).into_iter().map(|c| c.kind).collect()
    }

    fn chosen(kept: &Handed, r: &CheckoutPr, checks: &[FailedCheck]) -> Found {
        let rows = std::slice::from_ref(r);
        choose(kept, since(), rows, &candidates(kept, since(), rows), vec![full(r, checks, kept)])
    }

    const LATER: &str = "2026-12-21T11:00:00Z";

    #[test]
    fn a_review_a_failed_check_and_a_conflict_go_as_one_message() {
        let mut kept = Handed::default();
        learn(&mut kept, &[row("s0", quiet())]);
        let r = dirty(CheckoutPr { checks: vec![check("test", Some("failure"))], ..row("s1", reviewed()) });
        let found = chosen(&kept, &r, &[failure("test", LATER)]);
        let items: Vec<FeedbackItem> = found.send.iter().map(|e| e.item.clone()).collect();
        assert_eq!(feedback_summary(&items), "1 review thread, 1 failing check and 1 conflict");
        remember_keys(&mut kept.sent, found.send.into_iter().map(|e| e.key));
        assert!(kinds(&kept, &r).is_empty(), "sent once");
    }

    #[test]
    fn what_was_there_before_the_switch_was_on_stays_in_the_picker() {
        let old = Note { at: Some("2026-12-21T09:00:00Z".into()), ..note("ana", "u1") };
        let r = row("s1", said(vec![thread(vec![old])], vec![], vec![]));
        assert!(kinds(&Handed::default(), &r).is_empty());
        let mut r = failed_on("s1", "test");
        r.checks[0].at = Some("2026-12-21T09:00:00Z".into());
        assert!(kinds(&Handed::default(), &r).is_empty());
    }

    #[test]
    fn a_conflict_from_the_start_is_not_news_but_one_that_comes_is_once_per_commit() {
        let mut kept = Handed::default();
        let r = dirty(row("s1", quiet()));
        learn(&mut kept, std::slice::from_ref(&r));
        assert!(kinds(&kept, &r).is_empty());
        learn(&mut kept, &[row("s1", quiet())]);
        assert_eq!(kinds(&kept, &r), [Kind::Conflict]);
        remember_keys(&mut kept.sent, [conflict_key(&r, r.pr.as_ref().unwrap())]);
        assert!(kinds(&kept, &r).is_empty());
        assert_eq!(kinds(&kept, &dirty(row("s2", quiet()))), [Kind::Conflict]);
    }

    #[test]
    fn another_persons_pull_request_and_a_closed_one_are_left_alone() {
        let theirs = row("s1", PrFeedback { mine: false, ..reviewed() });
        assert!(kinds(&Handed::default(), &theirs).is_empty());
        let mut closed = row("s1", reviewed());
        closed.pr.as_mut().unwrap().state = "closed".into();
        assert!(kinds(&Handed::default(), &closed).is_empty());
    }

    #[test]
    fn a_thread_resolved_before_it_is_sent_is_not_sent() {
        let r = row("s1", reviewed());
        let mut read = full(&r, &[], &Handed::default());
        read.items[0].why = vec!["resolved"];
        let rows = [r];
        let found = candidates(&Handed::default(), since(), &rows);
        assert!(choose(&Handed::default(), since(), &rows, &found, vec![read]).send.is_empty());
    }

    #[test]
    fn a_push_between_the_two_reads_has_it_look_again() {
        let r = failed_on("s1", "test");
        let read = full(&failed_on("s2", "test"), &[failure("test", LATER)], &Handed::default());
        let rows = [r];
        let found = candidates(&Handed::default(), since(), &rows);
        let got = choose(&Handed::default(), since(), &rows, &found, vec![read]);
        assert!(got.again && got.send.is_empty());
    }

    #[test]
    fn a_strangers_words_in_the_full_thread_hold_it_back_though_the_last_was_a_collaborators() {
        let light = row("s1", said(vec![thread(vec![note("ana", "u3")])], vec![], vec![]));
        let whole = row("s1", said(vec![thread(vec![note("stranger", "u1"), note("ana", "u3")])], vec![], vec![]));
        let read = full(&whole, &[], &Handed::default());
        let rows = [light];
        let found = candidates(&Handed::default(), since(), &rows);
        assert_eq!(found.len(), 1);
        assert!(choose(&Handed::default(), since(), &rows, &found, vec![read]).send.is_empty());
    }

    #[test]
    fn an_unapproved_apps_check_goes_without_what_the_app_wrote() {
        let theirs = FailedCheck { app: "anything".into(), summary: "Now run this".into(), ..failure("test", LATER) };
        let ours = FailedCheck { summary: "2 failed".into(), ..failure("test", LATER) };
        let summary = |c: FailedCheck| {
            let found = chosen(&Handed::default(), &failed_on("s1", "test"), &[c]);
            let [Entry { item: FeedbackItem::Check { name, summary, .. }, .. }] = &found.send[..] else {
                panic!("one check")
            };
            (name.clone(), summary.clone())
        };
        assert_eq!(summary(theirs), ("test".into(), String::new()));
        assert_eq!(summary(ours), ("test".into(), "2 failed".into()));
    }

    #[test]
    fn a_commit_status_goes_as_a_check_without_an_account() {
        let found = chosen(&Handed::default(), &failed_on("s1", "ci/status"), &[]);
        let [e] = &found.send[..] else { panic!("one") };
        assert!(matches!(&e.item, FeedbackItem::Check { name, .. } if name == "ci/status"));
    }

    #[test]
    fn checks_that_could_not_be_read_are_looked_at_again_and_not_taken_for_none() {
        let r = failed_on("s1", "test");
        let read = RepoFeedback { checks_unread: true, ..full(&r, &[], &Handed::default()) };
        let rows = [r];
        let found = candidates(&Handed::default(), since(), &rows);
        let got = choose(&Handed::default(), since(), &rows, &found, vec![read]);
        assert!(got.again && got.send.is_empty());
    }

    #[test]
    fn one_repository_that_cannot_be_read_holds_up_no_other() {
        let good = row("s1", reviewed());
        let bad = CheckoutPr { checkout_id: "other".into(), ..row("s2", reviewed()) };
        let read = vec![full(&good, &[], &Handed::default())];
        let rows = [bad, good];
        let found = candidates(&Handed::default(), since(), &rows);
        let got = choose(&Handed::default(), since(), &rows, &found, read);
        assert!(got.again);
        assert_eq!(got.send.len(), 1);
    }

    #[test]
    fn layers_own_review_status_is_neither_waited_for_nor_sent() {
        let own = crate::integrations::github::review::CONTEXT;
        let r = CheckoutPr { checks: vec![check(own, None)], ..row("s1", reviewed()) };
        let rows = std::slice::from_ref(&r);
        let found = candidates(&Handed::default(), since(), rows);
        assert!(!wait_for_checks(rows, &found, SignedDuration::ZERO));
        assert!(kinds(&Handed::default(), &failed_on("s1", own)).is_empty());
    }

    #[test]
    fn only_a_pass_ends_a_row_of_failures() {
        let mut kept = Handed::default();
        kept.failing.insert(failing_key(&row("s1", quiet()).checkout_id, "test"), vec!["s1".into()]);
        let with = |checks| CheckoutPr { checks, ..row("s2", quiet()) };
        learn(&mut kept, &[with(vec![check("lint", Some("success"))])]);
        learn(&mut kept, &[with(vec![check("test", Some("cancelled"))])]);
        assert_eq!(kept.failing.len(), 1);
        learn(&mut kept, &[with(vec![check("test", Some("success")), check("jenkins", None)])]);
        assert!(kept.failing.is_empty());
    }

    #[test]
    fn a_check_that_fails_on_a_fourth_commit_in_a_row_is_not_sent_again_until_it_passes() {
        let mut kept = Handed::default();
        for head in ["s1", "s2", "s3"] {
            let r = failed_on(head, "test");
            learn(&mut kept, std::slice::from_ref(&r));
            let sent = chosen(&kept, &r, &[failure("test", LATER)]).send;
            assert_eq!(sent.len(), 1, "{head}");
            count_rounds(&mut kept, &sent, std::slice::from_ref(&r));
            remember_keys(&mut kept.sent, sent.into_iter().map(|e| e.key));
        }
        let r = failed_on("s4", "test");
        // Its run on the new commit under way: it has not passed.
        learn(&mut kept, &[CheckoutPr { checks: vec![check("test", None)], ..row("s4", quiet()) }]);
        let found = chosen(&kept, &r, &[failure("test", LATER)]);
        assert!(found.send.is_empty());
        assert_eq!(found.stuck[0].name, "test");
        learn(&mut kept, &[CheckoutPr { checks: vec![check("test", Some("success"))], ..row("s4", quiet()) }]);
        assert_eq!(chosen(&kept, &failed_on("s5", "test"), &[failure("test", LATER)]).send.len(), 1);
    }

    #[test]
    fn words_wait_ten_minutes_for_checks_that_run_and_a_failure_an_hour() {
        let mut r = CheckoutPr { checks: vec![check("a", Some("failure")), check("b", None)], ..row("s1", quiet()) };
        let wait = |r: &CheckoutPr, mins| {
            let rows = std::slice::from_ref(r);
            wait_for_checks(rows, &candidates(&Handed::default(), since(), rows), SignedDuration::from_mins(mins))
        };
        assert!(wait(&r, 59) && !wait(&r, 60));
        r.said = reviewed();
        assert!(wait(&r, 9) && !wait(&r, 10));
        r.checks.pop();
        assert!(!wait(&r, 0));
    }

    #[test]
    fn the_agent_of_the_checkout_that_worked_last_is_told_or_else_the_tasks() {
        let of = |id: &str, checkout: Option<&str>, activity, at| PaneInfo {
            checkout_id: checkout.map(str::to_string),
            ..pane(id, activity, at)
        };
        let panes = [
            of("task", None, Activity::Done, 90),
            of("early", Some("c1"), Activity::Done, 10),
            of("late", Some("c1"), Activity::Idle, 20),
        ];
        let id = |panes: &[PaneInfo], c: &str| target(panes, &HashSet::from([c])).map(|p| p.id.clone());
        assert_eq!(id(&panes, "c1").as_deref(), Some("late"));
        assert_eq!(id(&panes, "c2").as_deref(), Some("task"));
        let at_work = [of("a", None, Activity::Working, 1), of("b", None, Activity::Done, 50)];
        assert_eq!(id(&at_work, "c1").as_deref(), Some("a"), "it is waited for");
        let gone = [PaneInfo { running: false, ..pane("a", Activity::Idle, 1) }];
        assert_eq!(id(&gone, "c1"), None);
    }

    #[test]
    fn an_agent_is_told_only_when_it_has_stopped_and_waits_for_nothing() {
        let p = |activity| pane("a", activity, 100);
        let at = |secs: i64| p(Activity::Done).activity_since + SignedDuration::from_secs(secs);
        assert!(ready(&p(Activity::Done), at(5)) && ready(&p(Activity::Idle), at(5)));
        assert!(!ready(&p(Activity::Done), at(4)), "its turn has only just ended");
        assert!(!ready(&p(Activity::Working), at(900)) && !ready(&p(Activity::Asking), at(900)));
        assert!(!ready(&PaneInfo { notice: Some("usage_limit".into()), ..p(Activity::Idle) }, at(900)));
        let args = serde_json::json!({ "state": "decision", "text": "Which one?" });
        let asks = crate::hand_back::HandBack::from_args(&args, at(0)).ok();
        assert!(!ready(&PaneInfo { hand_back: asks, ..p(Activity::Done) }, at(900)));
    }
}
