//! Signals (§31): the problems in the services your repositories run, read
//! from their logs by the backend and kept in `signals.json` beside
//! `config.json`, so the view has something to show before the first read.
//!
//! Two sources: Loki, whose lines `group.rs` makes into problems and
//! `read.rs` reads, and PostHog, whose own issues are the problems
//! (`posthog.rs`). `decide` says where each stands.

pub mod group;
pub mod posthog;
pub mod read;
pub mod run;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use crate::config::SignalKind;

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
/// The fine buckets the last-hour range draws with.
pub const FINE_MS: i64 = 5 * 60_000;
/// Lines kept per problem, newest first (SIG-9).
pub const KEPT_LINES: usize = 20;
/// Problems kept per repository and environment (SIG-5).
pub const MAX_PROBLEMS: usize = 200;
/// How far back a problem's hours go: the 7 quiet days before a release's
/// day, and that day.
pub const HISTORY_MS: i64 = 8 * DAY_MS;
/// A problem quiet this long is forgotten.
const FORGET_MS: i64 = 14 * DAY_MS;

/// One problem: one group of lines, or one PostHog issue, in one
/// repository and environment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub id: String,
    #[serde(default)]
    pub source: SignalKind,
    /// The project it belongs to, by id.
    pub repo: String,
    pub environment: String,
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub needle: Option<String>,
    /// Epoch milliseconds.
    pub first_seen: i64,
    pub last_seen: i64,
    /// Lines per hour, by the hour's start.
    #[serde(default)]
    pub hours: BTreeMap<i64, u32>,
    /// Lines per five minutes for the last two hours, from the lines read.
    #[serde(default)]
    pub fine: BTreeMap<i64, u32>,
    /// Where `hours` is Loki's own count from: before it, nothing is known.
    /// None until that count has been asked for; until then `hours` holds
    /// only the lines this Mac has read, and `first_seen` may be later than
    /// the truth.
    #[serde(default)]
    pub history_from: Option<i64>,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    pub dismissed_at: Option<i64>,
    /// It was dismissed, and spiked or came back after 7 quiet days (SIG-11).
    #[serde(default)]
    pub back_from_dismissed: bool,
    /// How many people it happened to (PostHog only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub people: Option<People>,
    /// Its newest stack trace (PostHog only, SIG-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
    /// The room of the chat its last Investigate opened (SIG-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// The ticket that chat filed for it (SIG-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<Filed>,
}

/// A ticket filed for a problem, by its key and where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filed {
    pub key: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// People it happened to in each of the view's ranges. Counts of distinct
/// people do not add up across hours, so each range is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct People {
    pub hour: u32,
    pub day: u32,
    pub week: u32,
}

impl People {
    pub fn within(&self, range_ms: i64) -> u32 {
        match range_ms {
            r if r <= HOUR_MS => self.hour,
            r if r <= DAY_MS => self.day,
            _ => self.week,
        }
    }
}

/// An exception's type, message and frames, the innermost call first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stack {
    pub kind: String,
    pub message: String,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub function: String,
    pub file: String,
    #[serde(default)]
    pub line: Option<u32>,
    /// In the repository's own code, as PostHog says.
    #[serde(default)]
    pub in_app: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Epoch nanoseconds, as Loki has it.
    pub time_ns: i64,
    pub line: String,
    #[serde(default)]
    pub labels: serde_json::Value,
}

/// How the last reads of one repository's environment went.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceRead {
    pub repo: String,
    pub environment: String,
    #[serde(default)]
    pub kind: SignalKind,
    /// Read up to here, epoch nanoseconds: the next read starts there.
    #[serde(default)]
    pub read_to_ns: i64,
    /// Where the first read started, epoch milliseconds: what this Mac has
    /// watched, for a problem Loki's own count cannot be asked for.
    #[serde(default)]
    pub since: Option<i64>,
    /// The last read that worked, epoch milliseconds.
    #[serde(default)]
    pub read_at: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    /// Failures in a row since the last read that worked.
    #[serde(default)]
    pub failures: u32,
    /// The last read stopped at its limit, or problems were left out past
    /// `MAX_PROBLEMS`: the counts are "at least".
    #[serde(default)]
    pub more: bool,
}

/// A release of a repository (SIG-8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub tag: String,
    /// Epoch milliseconds.
    pub at: i64,
}

/// Where a problem stands (SIG-6). Being fixed and Quiet after a fix need a
/// task linked to the problem, which nothing makes yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Release,
    Spiking,
    New,
    Known,
    Dismissed,
}

/// What `decide` found, with what its line on the card says.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    pub state: State,
    /// The release it started after.
    pub release: Option<Release>,
    /// Lines in the last hour, and how many times its usual rate that is
    /// (None when it has no usual rate: nothing in the 24 hours before).
    pub last_hour: u32,
    pub times_usual: Option<u32>,
}

/// Where `p` stands at `now`, for a view of the last `range_ms` (SIG-6).
/// `releases` are its repository's, newest first.
pub fn decide(p: &Problem, now: i64, releases: &[Release], range_ms: i64) -> Standing {
    let (last_hour, usual) = rate(p, now);
    // Before Loki's own count is in, the hours before this Mac's first read
    // are unknown, and nothing can be said to be unusual or new.
    let known = p.history_from.is_some();
    let spiking = known && last_hour >= 20 && f64::from(last_hour) >= 5.0 * usual;
    let times_usual = (usual > 0.0).then(|| (f64::from(last_hour) / usual).round() as u32);
    let release = p.history_from.filter(|from| p.first_seen - from >= 7 * DAY_MS).and_then(|_| {
        releases.iter().find(|r| r.at <= p.first_seen && p.first_seen < r.at + DAY_MS && now - p.first_seen < DAY_MS)
    });
    let state = if p.dismissed_at.is_some() && !spiking {
        State::Dismissed
    } else if let (true, Some(_)) = (known, release) {
        State::Release
    } else if spiking {
        State::Spiking
    } else if known && p.first_seen >= now - range_ms {
        State::New
    } else {
        State::Known
    };
    Standing { state, release: release.filter(|_| state == State::Release).cloned(), last_hour, times_usual }
}

/// Lines in the last hour (this hour so far, and the part of the hour
/// before that is still inside it), and the hourly average of the 24 hours
/// before that.
fn rate(p: &Problem, now: i64) -> (u32, f64) {
    let this = now - now.rem_euclid(HOUR_MS);
    let gone = (now - this) as f64 / HOUR_MS as f64;
    let at = |h: i64| f64::from(p.hours.get(&h).copied().unwrap_or(0));
    let last_hour = at(this) + at(this - HOUR_MS) * (1.0 - gone);
    let before: f64 = (2..=25).map(|k| at(this - k * HOUR_MS)).sum::<f64>() / 24.0;
    (last_hour.round() as u32, before)
}

/// The lines in the last `range_ms`, and that range's buckets oldest first:
/// five-minute buckets for the last hour, hours otherwise.
pub fn counts(p: &Problem, now: i64, range_ms: i64) -> (u32, Vec<u32>) {
    let (map, step) = if range_ms <= HOUR_MS { (&p.fine, FINE_MS) } else { (&p.hours, HOUR_MS) };
    let last = now - now.rem_euclid(step);
    let n = (range_ms / step).max(1);
    let buckets: Vec<u32> = (0..n).rev().map(|k| map.get(&(last - k * step)).copied().unwrap_or(0)).collect();
    (buckets.iter().sum(), buckets)
}

/// A problem's id: one per repository, environment and group, never
/// shared across them (SIG-4).
pub fn problem_id(repo: &str, environment: &str, key: &str) -> String {
    let digest = Sha256::digest(format!("{repo}\n{environment}\n{key}").as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Everything read so far, and where it is kept.
pub struct Signals {
    path: PathBuf,
    pub kept: parking_lot::Mutex<Kept>,
    /// Wakes the reader for a Refresh (SIG-5).
    pub wake: tokio::sync::Notify,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub problems: BTreeMap<String, Problem>,
    #[serde(default)]
    pub sources: Vec<SourceRead>,
    /// Each repository's releases, newest first, by project id.
    #[serde(default)]
    pub releases: BTreeMap<String, Vec<Release>>,
}

impl Signals {
    /// What `dir`'s `signals.json` holds. A missing or unreadable file is
    /// nothing yet: the next read fills it again.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("signals.json");
        let kept = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { path, kept: parking_lot::Mutex::new(kept), wake: tokio::sync::Notify::new() }
    }

    /// Write the file, under the lock so two writes never cross.
    pub fn save(&self) {
        let kept = self.kept.lock();
        if let Ok(bytes) = serde_json::to_vec(&*kept) {
            if let Err(e) = crate::agents::replace_file(&self.path, &bytes, None) {
                eprintln!("signals.json could not be written: {e}");
            }
        }
    }
}

impl Kept {
    /// The read of one repository's environment, made when first asked for.
    pub fn source(&mut self, repo: &str, environment: &str) -> &mut SourceRead {
        if let Some(i) = self.sources.iter().position(|s| s.repo == repo && s.environment == environment) {
            return &mut self.sources[i];
        }
        self.sources.push(SourceRead { repo: repo.into(), environment: environment.into(), ..SourceRead::default() });
        let last = self.sources.len() - 1;
        &mut self.sources[last]
    }

    /// A ticket the chat in `room` filed belongs to the problems that chat
    /// was opened to investigate. The first one filed stays theirs: an agent
    /// that goes on to file a sub-task has not changed what the problem's
    /// ticket is. True when a problem took it.
    pub fn filed(&mut self, room: &str, key: &str, url: Option<String>) -> bool {
        let mut took = false;
        for p in self.problems.values_mut().filter(|p| p.chat.as_deref() == Some(room) && p.ticket.is_none()) {
            p.ticket = Some(Filed { key: key.into(), url: url.clone() });
            took = true;
        }
        took
    }

    /// Forget what is no longer anyone's: problems quiet for 14 days, and
    /// those of a repository or environment no longer set up (`live`), and
    /// the hours too old to matter.
    pub fn prune(&mut self, now: i64, live: &[(String, String)]) {
        let is_live = |repo: &str, env: &str| live.iter().any(|(r, e)| r == repo && e == env);
        self.problems.retain(|_, p| now - p.last_seen < FORGET_MS && is_live(&p.repo, &p.environment));
        self.sources.retain(|s| is_live(&s.repo, &s.environment));
        self.releases.retain(|repo, _| live.iter().any(|(r, _)| r == repo));
        for p in self.problems.values_mut() {
            p.hours.retain(|h, _| now - h < HISTORY_MS);
            p.fine.retain(|t, _| now - t < 2 * HOUR_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000 - 1_800_000_000_000 % HOUR_MS + 30 * 60_000;

    fn problem(first_seen: i64) -> Problem {
        Problem {
            id: "p".into(),
            repo: "api".into(),
            environment: "production".into(),
            key: "boom".into(),
            name: "boom".into(),
            needle: None,
            first_seen,
            last_seen: NOW,
            hours: BTreeMap::new(),
            fine: BTreeMap::new(),
            history_from: Some(NOW - HISTORY_MS),
            lines: vec![],
            ..Problem::default()
        }
    }

    fn this_hour() -> i64 {
        NOW - NOW.rem_euclid(HOUR_MS)
    }

    #[test]
    fn a_problem_first_seen_within_a_day_of_a_release_started_after_it() {
        let p = problem(NOW - 2 * HOUR_MS);
        let releases = [Release { tag: "v2.14.0".into(), at: NOW - 3 * HOUR_MS }];
        let s = decide(&p, NOW, &releases, DAY_MS);
        assert_eq!(s.state, State::Release);
        assert_eq!(s.release.map(|r| r.tag).as_deref(), Some("v2.14.0"));
    }

    #[test]
    fn a_problem_that_began_before_the_release_did_not_start_with_it() {
        let p = problem(NOW - 5 * HOUR_MS);
        let releases = [Release { tag: "v2.14.0".into(), at: NOW - 3 * HOUR_MS }];
        assert_eq!(decide(&p, NOW, &releases, DAY_MS).state, State::New);
    }

    #[test]
    fn without_seven_days_of_its_history_nothing_says_it_started_with_a_release() {
        let mut p = problem(NOW - 2 * HOUR_MS);
        p.history_from = Some(NOW - 3 * DAY_MS);
        let releases = [Release { tag: "v2.14.0".into(), at: NOW - 3 * HOUR_MS }];
        assert_eq!(decide(&p, NOW, &releases, DAY_MS).state, State::New);
    }

    #[test]
    fn five_times_its_usual_rate_and_at_least_twenty_is_a_spike() {
        let mut p = problem(NOW - 3 * DAY_MS);
        for k in 2..=25 {
            p.hours.insert(this_hour() - k * HOUR_MS, 4);
        }
        p.hours.insert(this_hour(), 30);
        let s = decide(&p, NOW, &[], DAY_MS);
        assert_eq!(s.state, State::Spiking);
        assert_eq!(s.times_usual, Some(8));
        p.hours.insert(this_hour(), 19);
        assert_eq!(decide(&p, NOW, &[], DAY_MS).state, State::Known, "19 is too few to be a spike");
    }

    #[test]
    fn new_means_first_seen_in_the_views_range() {
        let p = problem(NOW - 3 * HOUR_MS);
        assert_eq!(decide(&p, NOW, &[], DAY_MS).state, State::New);
        assert_eq!(decide(&p, NOW, &[], HOUR_MS).state, State::Known);
    }

    #[test]
    fn before_lokis_own_count_is_in_nothing_is_new_or_spiking() {
        let mut p = problem(NOW - HOUR_MS);
        p.history_from = None;
        p.hours.insert(this_hour(), 500);
        assert_eq!(decide(&p, NOW, &[], DAY_MS).state, State::Known);
    }

    #[test]
    fn a_dismissed_problem_stays_dismissed_until_it_spikes() {
        let mut p = problem(NOW - 3 * HOUR_MS);
        p.dismissed_at = Some(NOW - HOUR_MS);
        assert_eq!(decide(&p, NOW, &[], DAY_MS).state, State::Dismissed);
        p.hours.insert(this_hour(), 40);
        assert_eq!(decide(&p, NOW, &[], DAY_MS).state, State::Spiking);
    }

    #[test]
    fn counts_cover_the_range_in_its_own_buckets() {
        let mut p = problem(NOW - DAY_MS);
        p.hours.insert(this_hour(), 3);
        p.hours.insert(this_hour() - 30 * HOUR_MS, 9);
        let (total, buckets) = counts(&p, NOW, DAY_MS);
        assert_eq!((total, buckets.len(), buckets.last().copied()), (3, 24, Some(3)));
        p.fine.insert(NOW - NOW.rem_euclid(FINE_MS), 2);
        assert_eq!(counts(&p, NOW, HOUR_MS).0, 2, "the last hour counts in five minutes");
    }

    #[test]
    fn a_ticket_filed_from_an_investigate_chat_is_its_problems_and_the_first_one_stays() {
        let mut kept = Kept::default();
        let mut p = problem(NOW - HOUR_MS);
        p.chat = Some("/chats/ab12".into());
        kept.problems.insert("p".into(), p);
        kept.problems.insert("q".into(), Problem { id: "q".into(), ..problem(NOW - HOUR_MS) });
        assert!(!kept.filed("/chats/other", "ACME-1", None), "another chat's ticket is not this problem's");
        assert!(kept.filed("/chats/ab12", "ACME-2", Some("https://acme/browse/ACME-2".into())));
        assert!(!kept.filed("/chats/ab12", "ACME-3", None), "a sub-task filed after it does not replace it");
        assert_eq!(kept.problems["p"].ticket.as_ref().map(|t| t.key.as_str()), Some("ACME-2"));
        assert_eq!(kept.problems["q"].ticket, None);
    }

    #[test]
    fn ids_never_join_repositories_or_environments() {
        assert_ne!(problem_id("api", "production", "boom"), problem_id("api", "staging", "boom"));
        assert_ne!(problem_id("api", "production", "boom"), problem_id("web", "production", "boom"));
        assert_eq!(problem_id("api", "production", "boom").len(), 16);
    }
}
