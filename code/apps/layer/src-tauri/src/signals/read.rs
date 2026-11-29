//! Reading one repository's environment from Loki (SIG-5), and keeping
//! what it says as problems.
//!
//! Each read asks for the lines since the last one, at most `PAGES` pages
//! of them, and counts them into their problems. A problem seen for the
//! first time asks Loki once for its last eight days by the hour, so its
//! first sighting and its usual rate are Loki's, not only what this Mac
//! has read since it started.

use std::collections::HashSet;

use serde_json::Value;

use super::{group, problem_id, Kept, Line, Problem, FINE_MS, HISTORY_MS, HOUR_MS, KEPT_LINES, MAX_PROBLEMS};
use crate::error::Result;
use crate::integrations::grafana::{Grafana, LogQuery, MAX_LIMIT};

/// Pages of `MAX_LIMIT` lines one read takes at most; past them the counts
/// are "at least".
const PAGES: usize = 5;
/// The first read of a source goes back this far: the default range.
pub const FIRST_READ_MS: i64 = super::DAY_MS;

/// The words the default error filter asks Loki for (SIG-3); `group::is_error`
/// then drops the lines whose own level says they are not errors.
const ERROR_FILTER: &str = r#"|~ "(?i)(error|exception|panic|fatal)""#;

/// The query for a source's error lines, and whether the default filter is
/// in it. A selector with a pipeline is the user's whole query.
pub fn query(selector: &str) -> (String, bool) {
    let selector = selector.trim();
    if selector.contains('|') {
        (selector.to_string(), false)
    } else {
        (format!("{selector} {ERROR_FILTER}"), true)
    }
}

/// How many of one problem's lines there were in each hour.
pub fn history_query(selector: &str, needle: &str) -> String {
    let escaped = needle.replace('\\', r"\\").replace('"', "\\\"");
    format!("sum(count_over_time({} |= \"{escaped}\" [1h]))", query(selector).0)
}

/// The lines from `from_ns` to `to_ns`, newest first, and whether there
/// were more than one read takes.
pub async fn lines(
    client: &Grafana,
    uid: &str,
    expr: &str,
    from_ns: i64,
    to_ns: i64,
) -> Result<(Vec<(i64, String, Value)>, bool)> {
    let mut all = Vec::new();
    let mut to = to_ns;
    // Lines at the nanosecond a page ended on come again on the next one.
    let mut edge: HashSet<(i64, String)> = HashSet::new();
    for _ in 0..PAGES {
        let page = client.raw_lines(uid, &LogQuery { expr, from_ns, to_ns: to, limit: MAX_LIMIT }).await?;
        let full = page.len() >= MAX_LIMIT as usize;
        let oldest = page.last().map(|r| r.0);
        all.extend(page.into_iter().filter(|r| !edge.contains(&(r.0, r.1.clone()))));
        let Some(oldest) = oldest.filter(|_| full) else { return Ok((all, false)) };
        edge = all.iter().filter(|r| r.0 == oldest).map(|r| (r.0, r.1.clone())).collect();
        to = oldest + 1;
    }
    Ok((all, true))
}

/// Count `rows` into the problems of `repo`'s `environment`, answering the
/// ids of those seen for the first time and whether some were left out
/// past `MAX_PROBLEMS`.
pub fn merge(
    kept: &mut Kept,
    repo: &str,
    environment: &str,
    rows: &[(i64, String, Value)],
    filtered: bool,
    now: i64,
) -> (Vec<String>, bool) {
    let mut fresh = Vec::new();
    // Oldest first, so a line after 7 quiet days is seen as one (SIG-11).
    for (ns, line, labels) in rows.iter().rev() {
        if filtered && !group::is_error(line, labels) {
            continue;
        }
        let g = group::group(line);
        let id = problem_id(repo, environment, &g.key);
        let at = ns / 1_000_000;
        let p = kept.problems.entry(id.clone()).or_insert_with(|| {
            fresh.push(id.clone());
            Problem {
                id: id.clone(),
                repo: repo.into(),
                environment: environment.into(),
                key: g.key.clone(),
                name: g.name.clone(),
                needle: g.needle.clone(),
                first_seen: at,
                last_seen: at,
                hours: Default::default(),
                fine: Default::default(),
                history_from: None,
                lines: Vec::new(),
                dismissed_at: None,
                back_from_dismissed: false,
            }
        });
        if p.dismissed_at.is_some() && at - p.last_seen >= 7 * super::DAY_MS {
            p.dismissed_at = None;
            p.back_from_dismissed = true;
        }
        p.first_seen = p.first_seen.min(at);
        p.last_seen = p.last_seen.max(at);
        *p.hours.entry(at - at.rem_euclid(HOUR_MS)).or_default() += 1;
        if now - at < 2 * HOUR_MS {
            *p.fine.entry(at - at.rem_euclid(FINE_MS)).or_default() += 1;
        }
        p.lines.push(Line { time_ns: *ns, line: line.clone(), labels: labels.clone() });
    }
    for p in kept.problems.values_mut().filter(|p| p.repo == repo && p.environment == environment) {
        p.lines.sort_by_key(|l| std::cmp::Reverse(l.time_ns));
        p.lines.dedup_by(|a, b| a.time_ns == b.time_ns && a.line == b.line);
        p.lines.truncate(KEPT_LINES);
    }
    let left_out = cap(kept, repo, environment);
    fresh.retain(|id| kept.problems.contains_key(id));
    (fresh, left_out)
}

/// Keep the `MAX_PROBLEMS` seen last of one repository's environment.
fn cap(kept: &mut Kept, repo: &str, environment: &str) -> bool {
    let mut mine: Vec<(i64, String)> = kept
        .problems
        .values()
        .filter(|p| p.repo == repo && p.environment == environment)
        .map(|p| (p.last_seen, p.id.clone()))
        .collect();
    if mine.len() <= MAX_PROBLEMS {
        return false;
    }
    mine.sort_by_key(|m| std::cmp::Reverse(m.0));
    for (_, id) in mine.into_iter().skip(MAX_PROBLEMS) {
        kept.problems.remove(&id);
    }
    true
}

/// The hours `series` holds become the problem's own: Loki counted every
/// line up to `to_ms`, which is where the lines read so far end, so the
/// lines read after it add to these without counting any twice.
pub fn take_history(p: &mut Problem, series: &[(i64, f64)], from_ms: i64) {
    // A point at t counts the hour before it. The hour after the last
    // point is not one Loki counted yet: the lines read keep it.
    let covered = series.last().map_or(i64::MAX, |&(secs, _)| secs * 1000);
    let mut hours: std::collections::BTreeMap<i64, u32> =
        series.iter().map(|&(secs, n)| (secs * 1000 - HOUR_MS, n.round() as u32)).filter(|&(_, n)| n > 0).collect();
    hours.extend(p.hours.iter().filter(|(h, _)| **h >= covered).map(|(h, n)| (*h, *n)));
    p.hours = hours;
    if let Some((&first, _)) = p.hours.iter().next() {
        if first < p.first_seen - p.first_seen.rem_euclid(HOUR_MS) {
            p.first_seen = first;
        }
    }
    p.history_from = Some(from_ms);
}

/// Where a problem's history query starts: eight days back, on the hour,
/// so each point counts one whole hour.
pub fn history_from(to_ms: i64) -> i64 {
    let from = to_ms - HISTORY_MS;
    from - from.rem_euclid(HOUR_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;

    fn row(at_ms: i64, line: &str) -> (i64, String, Value) {
        (at_ms * 1_000_000, line.to_string(), json!({}))
    }

    #[test]
    fn the_default_query_asks_for_error_words_and_a_pipeline_is_taken_as_it_is() {
        assert_eq!(
            query(r#"{app="api"}"#),
            (r#"{app="api"} |~ "(?i)(error|exception|panic|fatal)""#.to_string(), true)
        );
        assert_eq!(query(r#"{app="api"} |= "boom""#), (r#"{app="api"} |= "boom""#.to_string(), false));
    }

    #[test]
    fn the_history_query_escapes_the_needle() {
        assert_eq!(
            history_query(r#"{app="api"} |= "x""#, r#"say "hi""#),
            r#"sum(count_over_time({app="api"} |= "x" |= "say \"hi\"" [1h]))"#
        );
    }

    #[test]
    fn lines_of_one_message_are_one_problem_counted_by_the_hour() {
        let mut kept = Kept::default();
        let rows =
            [row(NOW, "ERROR order 2 failed"), row(NOW - 2 * HOUR_MS, "ERROR order 1 failed"), row(NOW, "INFO ok")];
        let (fresh, left_out) = merge(&mut kept, "api", "production", &rows, true, NOW);
        assert_eq!((fresh.len(), left_out), (1, false), "the INFO line is not an error");
        let p = kept.problems.values().next().expect("one problem");
        assert_eq!((p.first_seen, p.last_seen), (NOW - 2 * HOUR_MS, NOW));
        assert_eq!(p.hours.values().sum::<u32>(), 2);
        assert_eq!(p.lines[0].line, "ERROR order 2 failed", "newest first");
    }

    #[test]
    fn a_dismissed_problem_back_after_seven_quiet_days_is_no_longer_dismissed() {
        let mut kept = Kept::default();
        merge(&mut kept, "api", "production", &[row(NOW - 8 * super::super::DAY_MS, "ERROR x")], true, NOW);
        kept.problems.values_mut().for_each(|p| p.dismissed_at = Some(NOW - 7 * super::super::DAY_MS));
        merge(&mut kept, "api", "production", &[row(NOW, "ERROR x")], true, NOW);
        let p = kept.problems.values().next().expect("one problem");
        assert_eq!((p.dismissed_at, p.back_from_dismissed), (None, true));
    }

    #[test]
    fn past_two_hundred_problems_the_ones_seen_last_are_kept() {
        let mut kept = Kept::default();
        let rows: Vec<_> =
            (0..205).map(|i| row(NOW - i * 1000, &format!("ERROR {}", "x".repeat(i as usize + 1)))).collect();
        let (_, left_out) = merge(&mut kept, "api", "production", &rows, true, NOW);
        assert!(left_out);
        assert_eq!(kept.problems.len(), MAX_PROBLEMS);
        assert!(kept.problems.values().all(|p| p.last_seen > NOW - 200 * 1000));
    }

    #[test]
    fn lokis_count_replaces_the_hours_and_can_move_the_first_sighting_back() {
        let mut kept = Kept::default();
        merge(&mut kept, "api", "production", &[row(NOW, "ERROR x")], true, NOW);
        let p = kept.problems.values_mut().next().expect("one problem");
        let hour = NOW - NOW.rem_euclid(HOUR_MS);
        take_history(p, &[((hour - 2 * HOUR_MS) / 1000, 3.0), (hour / 1000, 1.0)], history_from(NOW));
        assert_eq!(p.first_seen, hour - 3 * HOUR_MS);
        assert_eq!(p.hours.values().sum::<u32>(), 5, "Loki's 4, and the line read in the hour it has not counted");
        assert!(p.history_from.is_some());
    }
}
