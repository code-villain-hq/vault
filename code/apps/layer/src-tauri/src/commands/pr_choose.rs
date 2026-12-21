//! Which of a pull request's feedback is new, and why the rest is not
//! (PR-6): the picker preselects by it, and Layer sends by it (NEWS-1).

use serde::Serialize;

use crate::integrations::github::{FailedCheck, Note, PrFeedback};

use super::pr_feedback::{FeedbackItem, FeedbackNote};

const SENT: &str = "sent before";
const RESOLVED: &str = "resolved";
const OUTDATED: &str = "outdated";
const ANSWERED: &str = "you replied last";
const BOT: &str = "bot";
const YOURS: &str = "yours";
const STRANGER: &str = "not a collaborator";

/// One piece of feedback, and what becomes of it.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    /// Its name among what was sent before.
    pub key: String,
    pub item: FeedbackItem,
    /// Why it is not preselected; empty when it is new.
    pub why: Vec<&'static str>,
    /// A thread the reviewer accepted: listed last and shut.
    pub resolved: bool,
    /// When its newest word was written.
    #[serde(skip)]
    pub at: Option<String>,
}

impl Entry {
    /// Whether Layer sends it by itself: what the picker preselects, and a
    /// bot's review thread, which waits for an answer as any other does.
    pub(super) fn goes_by_itself(&self) -> bool {
        let thread = matches!(self.item, FeedbackItem::Thread { .. });
        self.why.iter().all(|w| thread && *w == BOT)
    }
}

/// A check's name among what was sent: the commit it failed on and not its
/// run, or running it again on that commit would be news.
pub(super) fn check_key(checkout_id: &str, head: &str, name: &str) -> String {
    format!("k:{checkout_id}@{head}:{name}")
}

/// Everything said on one pull request, what is resolved last.
pub(super) fn entries(
    checkout_id: &str,
    head: &str,
    said: &PrFeedback,
    checks: &[FailedCheck],
    sent: &[String],
) -> Vec<Entry> {
    let own = |n: &Note| !n.bot && n.author == said.author;
    // Anyone can write on a public repository, and an agent acts on what it
    // is handed.
    let stranger = |n: &Note| !n.bot && !own(n) && !n.trusted;
    let known = |key: &str| sent.iter().any(|k| k == key).then_some(SENT);
    let (mut out, mut done) = (Vec::new(), Vec::new());

    for t in &said.threads {
        let last = t.comments.last();
        // By its newest comment, not its first: a thread keyed on where it
        // began stayed "sent before" when the reviewer answered the fix with
        // "still wrong", the one reply most worth sending.
        let url = last.map(|c| c.url.as_str()).filter(|u| !u.is_empty()).unwrap_or(&t.url);
        let key = format!("t:{url}");
        let why = [
            t.resolved.then_some(RESOLVED),
            known(&key),
            t.outdated.then_some(OUTDATED),
            last.is_some_and(own).then_some(ANSWERED),
            t.comments.iter().all(|c| c.bot).then_some(BOT),
            t.comments.iter().any(stranger).then_some(STRANGER),
        ];
        let entry = Entry {
            key,
            why: why.into_iter().flatten().collect(),
            resolved: t.resolved,
            at: last.and_then(|c| c.at.clone()),
            item: FeedbackItem::Thread {
                checkout_id: checkout_id.into(),
                path: t.path.clone(),
                line: t.line,
                start_line: t.start_line,
                code: t.code.clone(),
                outdated: t.outdated,
                resolved: t.resolved,
                url: t.url.clone(),
                comments: t
                    .comments
                    .iter()
                    .map(|c| FeedbackNote { author: c.author.clone(), body: c.body.clone() })
                    .collect(),
            },
        };
        if t.resolved { &mut done } else { &mut out }.push(entry);
    }

    let whole = |n: &Note, key: String, item: FeedbackItem| Entry {
        why: [known(&key), n.bot.then_some(BOT), own(n).then_some(YOURS), stranger(n).then_some(STRANGER)]
            .into_iter()
            .flatten()
            .collect(),
        key,
        resolved: false,
        at: n.at.clone(),
        item,
    };
    for r in &said.reviews {
        let item = FeedbackItem::Review {
            checkout_id: checkout_id.into(),
            author: r.author.clone(),
            state: r.state.clone(),
            body: r.body.clone(),
            url: r.url.clone(),
        };
        out.push(whole(r, format!("r:{}", r.url), item));
    }
    for c in &said.comments {
        let item = FeedbackItem::Comment {
            checkout_id: checkout_id.into(),
            author: c.author.clone(),
            body: c.body.clone(),
            url: c.url.clone(),
        };
        out.push(whole(c, format!("c:{}", c.url), item));
    }
    for k in checks {
        let key = check_key(checkout_id, head, &k.name);
        out.push(Entry {
            why: known(&key).into_iter().collect(),
            key,
            resolved: false,
            at: k.at.clone(),
            item: FeedbackItem::Check {
                checkout_id: checkout_id.into(),
                name: k.name.clone(),
                conclusion: k.conclusion.clone(),
                url: k.url.clone(),
                summary: k.summary.clone(),
                log: k.log.clone(),
            },
        });
    }
    out.append(&mut done);
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::integrations::github::ReviewThread;

    pub(crate) fn note(author: &str, url: &str) -> Note {
        Note {
            author: author.into(),
            bot: author.ends_with("[bot]"),
            trusted: author != "stranger",
            state: None,
            body: "Off by one?".into(),
            url: url.into(),
            at: Some("2026-12-21T12:00:00Z".into()),
        }
    }

    pub(crate) fn thread(comments: Vec<Note>) -> ReviewThread {
        ReviewThread {
            path: "src/a.ts".into(),
            line: Some(4),
            start_line: None,
            code: Vec::new(),
            resolved: false,
            outdated: false,
            url: comments[0].url.clone(),
            comments,
        }
    }

    pub(crate) fn said(threads: Vec<ReviewThread>, reviews: Vec<Note>, comments: Vec<Note>) -> PrFeedback {
        PrFeedback { author: "me".into(), mine: true, threads, reviews, comments }
    }

    fn one(f: PrFeedback, sent: &[&str]) -> Entry {
        let sent: Vec<String> = sent.iter().map(|s| s.to_string()).collect();
        entries("c1", "sha1", &f, &[], &sent).remove(0)
    }

    fn threaded(comments: Vec<Note>) -> Entry {
        one(said(vec![thread(comments)], vec![], vec![]), &[])
    }

    #[test]
    fn a_reviewers_thread_is_new_until_it_is_sent_and_again_when_someone_answers_in_it() {
        let f = || said(vec![thread(vec![note("ana", "u1")])], vec![], vec![]);
        assert!(one(f(), &[]).why.is_empty());
        assert_eq!(one(f(), &["t:u1"]).why, [SENT]);
        let answered = said(vec![thread(vec![note("ana", "u1"), note("ana", "u2")])], vec![], vec![]);
        assert!(one(answered, &["t:u1"]).why.is_empty());
    }

    #[test]
    fn what_is_resolved_outdated_or_answered_is_not_new() {
        let mut t = thread(vec![note("ana", "u1"), note("me", "u2")]);
        t.outdated = true;
        t.resolved = true;
        let e = one(said(vec![t], vec![], vec![]), &[]);
        assert_eq!(e.why, [RESOLVED, OUTDATED, ANSWERED]);
        assert!(e.resolved && !e.goes_by_itself());
    }

    #[test]
    fn a_bots_thread_goes_by_itself_but_not_its_word_on_the_whole() {
        let e = threaded(vec![note("copilot[bot]", "u1")]);
        assert_eq!(e.why, [BOT]);
        assert!(e.goes_by_itself());
        let whole = one(said(vec![], vec![], vec![note("coverage[bot]", "c1")]), &[]);
        assert_eq!(whole.why, [BOT]);
        assert!(!whole.goes_by_itself());
    }

    #[test]
    fn a_strangers_word_holds_the_whole_thread_back() {
        let e = threaded(vec![note("ana", "u1"), note("stranger", "u2"), note("ana", "u3")]);
        assert_eq!(e.why, [STRANGER]);
        assert!(!e.goes_by_itself());
        assert!(!one(said(vec![], vec![note("stranger", "r1")], vec![]), &[]).goes_by_itself());
    }

    #[test]
    fn your_own_words_are_yours_whatever_the_repository_makes_of_you() {
        let mut own = note("me", "c1");
        own.trusted = false;
        assert_eq!(one(said(vec![], vec![], vec![own.clone()]), &[]).why, [YOURS]);
        assert!(threaded(vec![own, note("ana", "u2")]).why.is_empty());
    }

    #[test]
    fn a_check_is_news_once_per_commit_however_often_it_runs() {
        let check = |url: &str| FailedCheck {
            name: "test".into(),
            conclusion: "failure".into(),
            url: Some(url.into()),
            summary: String::new(),
            log: None,
            at: None,
            job_id: None,
        };
        let f = said(vec![], vec![], vec![]);
        let first = entries("c1", "sha1", &f, &[check("run1")], &[]).remove(0);
        assert!(first.why.is_empty());
        let sent = [first.key];
        assert_eq!(entries("c1", "sha1", &f, &[check("run2")], &sent)[0].why, [SENT]);
        assert!(entries("c1", "sha2", &f, &[check("run3")], &sent)[0].why.is_empty());
    }
}
