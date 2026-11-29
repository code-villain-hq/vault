//! Reading one repository's environment from PostHog (SIG-4, SIG-5): its
//! error tracking issues are the problems, each counted by the hour from
//! its `$exception` events.
//!
//! Each read asks PostHog again for the last 8 days, so a problem's first
//! sighting and usual rate are PostHog's from its first read, and nothing
//! has to be added up across reads. Three HogQL queries: the issues with
//! their people and newest stack, their counts by the hour (by five
//! minutes for the last two hours), and their names and status.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{problem_id, read, Frame, Kept, People, Problem, SignalKind, Stack, FINE_MS, HOUR_MS};
use crate::config::SignalSource;
use crate::error::{Error, Result};
use crate::integrations::posthog::Posthog;

/// Issues one read asks for: one more than `MAX_PROBLEMS`, to know there
/// were more.
const ISSUES: usize = super::MAX_PROBLEMS + 1;
/// Rows of counts one read takes; 200 issues by 8 days of hours fit.
const COUNT_ROWS: usize = 50_000;
/// Frames kept of a stack, the innermost first.
const FRAMES: usize = 40;
/// The first 200 characters name a problem (SIG-4).
const NAME_CHARS: usize = 200;
/// Statuses whose issues PostHog's own list hides.
const HIDDEN: [&str; 2] = ["suppressed", "archived"];

/// A HogQL string literal.
pub fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The condition picking this service out of a shared project (SIG-3), or
/// nothing. A property name is put in the query as it is, so it may only
/// be letters, digits, `_` and `$`.
pub fn filter(src: &SignalSource) -> Result<String> {
    match (src.property.as_deref().map(str::trim), src.value.as_deref()) {
        (None | Some(""), _) => Ok(String::new()),
        (Some(p), Some(v)) if property_ok(p) => Ok(format!(" AND toString(properties.{p}) = {}", literal(v))),
        (Some(p), Some(_)) => Err(Error::Other(format!(
            "{}: an event property is letters, digits, _ and $, like $app or service; {p} is not one.",
            src.environment
        ))),
        (Some(p), None) => Err(Error::Other(format!("{}: give the value {p} has for this service.", src.environment))),
    }
}

pub fn property_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// The issue an event belongs to, as PostHog's error tracking set it.
const ISSUE: &str = "toString(properties.$exception_issue_id)";

fn exceptions(filter: &str, since: &str) -> String {
    format!("FROM events WHERE event = '$exception' AND timestamp > {since} AND {ISSUE} != ''{filter}")
}

/// The issues seen in the last 8 days, newest first: first and last
/// sighting in that time, people in the last hour, day and week, and the
/// newest exception list.
pub fn issues_query(filter: &str) -> String {
    format!(
        "SELECT {ISSUE} AS issue, toUnixTimestamp(min(timestamp)), toUnixTimestamp(max(timestamp)), \
         uniqIf(person_id, timestamp > now() - INTERVAL 1 HOUR), \
         uniqIf(person_id, timestamp > now() - INTERVAL 1 DAY), \
         uniqIf(person_id, timestamp > now() - INTERVAL 7 DAY), \
         argMax(properties.$exception_list, timestamp) \
         {} GROUP BY issue ORDER BY max(timestamp) DESC LIMIT {ISSUES}",
        exceptions(filter, "now() - INTERVAL 8 DAY")
    )
}

/// `ids` counted by the hour since `from_s`, and by five minutes for the
/// last two hours: (issue, bucket start in seconds, fine or not, count).
/// Buckets are cut from epoch seconds, so a project's time zone cannot
/// move them off the hour.
pub fn counts_query(filter: &str, ids: &[String], from_s: i64) -> String {
    let ts = "toUnixTimestamp(timestamp)";
    let fine = "timestamp > now() - INTERVAL 2 HOUR";
    format!(
        "SELECT {ISSUE} AS issue, if({fine}, intDiv({ts}, 300) * 300, intDiv({ts}, 3600) * 3600) AS bucket, \
         {fine} AS fine, count() \
         {} AND {ISSUE} IN ({}) GROUP BY issue, bucket, fine LIMIT {COUNT_ROWS}",
        exceptions(filter, &format!("fromUnixTimestamp({from_s})")),
        in_list(ids)
    )
}

/// The issues' names and status, and when PostHog first saw them.
pub fn names_query(ids: &[String]) -> String {
    format!(
        "SELECT toString(id), toUnixTimestamp(created_at), status, name, description \
         FROM system.error_tracking_issues WHERE toString(id) IN ({})",
        in_list(ids)
    )
}

fn in_list(ids: &[String]) -> String {
    ids.iter().map(|i| literal(i)).collect::<Vec<_>>().join(", ")
}

fn int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// One issue as the first query has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub id: String,
    pub first_s: i64,
    pub last_s: i64,
    pub people: People,
    pub stack: Option<Stack>,
}

pub fn issues(rows: &[Vec<Value>]) -> Vec<Issue> {
    rows.iter()
        .filter_map(|r| {
            let id = text(r.first()).trim().to_string();
            (!id.is_empty()).then(|| Issue {
                id,
                first_s: int(r.get(1)),
                last_s: int(r.get(2)),
                people: People {
                    hour: int(r.get(3)).max(0) as u32,
                    day: int(r.get(4)).max(0) as u32,
                    week: int(r.get(5)).max(0) as u32,
                },
                stack: r.get(6).and_then(stack),
            })
        })
        .collect()
}

/// The first exception of an `$exception_list`, as text or as JSON: its
/// type, message and frames. PostHog lists frames outermost first, as
/// Sentry does; the card wants the innermost first.
pub fn stack(list: &Value) -> Option<Stack> {
    let parsed;
    let list = match list {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).ok()?;
            &parsed
        }
        other => other,
    };
    let first = list.as_array()?.first()?;
    let frames = first
        .pointer("/stacktrace/frames")
        .and_then(Value::as_array)
        .map(|fs| {
            fs.iter()
                .rev()
                .take(FRAMES)
                .map(|f| {
                    let s = |keys: &[&str]| {
                        keys.iter().find_map(|k| f.get(*k).and_then(Value::as_str)).unwrap_or_default().to_string()
                    };
                    Frame {
                        function: s(&["resolved_name", "function", "mangled_name"]),
                        file: s(&["source", "filename", "abs_path", "module"]),
                        line: ["line", "lineno"].iter().find_map(|k| f.get(*k)?.as_u64()).map(|n| n as u32),
                        in_app: f.get("in_app").and_then(Value::as_bool).unwrap_or(false),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Stack { kind: text(first.get("type")), message: text(first.get("value")), frames })
}

/// What PostHog says of an issue besides its events.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub created_s: i64,
    pub status: String,
    pub name: String,
}

pub fn names(rows: &[Vec<Value>]) -> BTreeMap<String, Named> {
    rows.iter()
        .map(|r| {
            let (name, description) = (text(r.get(3)), text(r.get(4)));
            let name = match (name.trim(), description.trim()) {
                ("", d) => d.to_string(),
                (n, "") => n.to_string(),
                (n, d) if d.starts_with(n) => d.to_string(),
                (n, d) => format!("{n}: {d}"),
            };
            (text(r.first()), Named { created_s: int(r.get(1)), status: text(r.get(2)), name })
        })
        .collect()
}

/// Counts by issue: hours, and five minutes for the last two hours.
pub type Counts = BTreeMap<String, (BTreeMap<i64, u32>, BTreeMap<i64, u32>)>;

/// The counts query's rows by issue. A fine bucket adds to its hour too,
/// since the hours of the last two come only as fine ones.
pub fn counts(rows: &[Vec<Value>]) -> Counts {
    let mut out = Counts::new();
    for r in rows {
        let (at, n) = (int(r.get(1)) * 1000, int(r.get(3)).max(0) as u32);
        let fine = matches!(r.get(2), Some(Value::Bool(true))) || int(r.get(2)) == 1;
        let (hours, fines) = out.entry(text(r.first())).or_default();
        *hours.entry(at - at.rem_euclid(HOUR_MS)).or_default() += n;
        if fine {
            *fines.entry(at - at.rem_euclid(FINE_MS)).or_default() += n;
        }
    }
    out
}

/// What one read found, put into the kept problems of `repo`'s
/// `environment`, answering whether some were left out.
pub fn merge(kept: &mut Kept, repo: &str, environment: &str, found: Found, from_ms: i64) -> bool {
    let Found { issues, names, mut counts, more } = found;
    for issue in issues {
        let named = names.get(&issue.id);
        if named.is_some_and(|n| HIDDEN.contains(&n.status.as_str())) {
            continue;
        }
        let id = problem_id(repo, environment, &format!("posthog:{}", issue.id));
        let last = issue.last_s * 1000;
        let fallback =
            || issue.stack.as_ref().map(|s| format!("{}: {}", s.kind, s.message)).unwrap_or_else(|| issue.id.clone());
        let name: String = named.map(|n| n.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(fallback);
        let p = kept.problems.entry(id.clone()).or_insert_with(|| Problem {
            id,
            source: SignalKind::Posthog,
            repo: repo.into(),
            environment: environment.into(),
            key: issue.id.clone(),
            first_seen: last,
            last_seen: last,
            ..Problem::default()
        });
        if p.dismissed_at.is_some() && last - p.last_seen >= 7 * super::DAY_MS {
            p.dismissed_at = None;
            p.back_from_dismissed = true;
        }
        p.name = name.chars().take(NAME_CHARS).collect();
        let created = named.map(|n| n.created_s * 1000).filter(|&c| c > 0);
        p.first_seen = created.unwrap_or(issue.first_s * 1000).min(issue.first_s * 1000).min(p.first_seen);
        p.last_seen = p.last_seen.max(last);
        let (hours, fine) = counts.remove(&issue.id).unwrap_or_default();
        p.hours = hours;
        p.fine = fine;
        p.history_from = Some(from_ms);
        p.people = Some(issue.people);
        if issue.stack.is_some() {
            p.stack = issue.stack;
        }
    }
    read::cap(kept, repo, environment) || more
}

/// What one read found.
#[derive(Debug, Default)]
pub struct Found {
    pub issues: Vec<Issue>,
    pub names: BTreeMap<String, Named>,
    pub counts: Counts,
    /// There were more issues, or more counts, than one read takes.
    pub more: bool,
}

/// Where a read's hours start: 8 days back, on the hour.
pub fn from_ms(now: i64) -> i64 {
    read::history_from(now)
}

/// Ask PostHog for one source's issues.
pub async fn read(client: &Posthog, src: &SignalSource, now: i64) -> Result<Found> {
    let project = src.project.as_deref().ok_or_else(|| Error::Other("Choose a PostHog project in Repos.".into()))?;
    let filter = filter(src)?;
    let mut issues = issues(&client.query(project, &issues_query(&filter), "Layer Signals: issues").await?);
    let more = issues.len() >= ISSUES;
    issues.truncate(super::MAX_PROBLEMS);
    if issues.is_empty() {
        return Ok(Found::default());
    }
    let ids: Vec<String> = issues.iter().map(|i| i.id.clone()).collect();
    let from = from_ms(now);
    let count_rows = client.query(project, &counts_query(&filter, &ids, from / 1000), "Layer Signals: counts").await?;
    let names = names(&client.query(project, &names_query(&ids), "Layer Signals: names").await?);
    Ok(Found { more: more || count_rows.len() >= COUNT_ROWS, counts: counts(&count_rows), issues, names })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;

    fn src(property: Option<&str>, value: Option<&str>) -> SignalSource {
        SignalSource {
            environment: "production".into(),
            kind: SignalKind::Posthog,
            selector: String::new(),
            project: Some("1".into()),
            property: property.map(str::to_string),
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn a_property_and_value_pick_one_service_out_of_a_shared_project() {
        assert_eq!(filter(&src(None, None)).ok().as_deref(), Some(""));
        assert_eq!(
            filter(&src(Some("$app"), Some("it's api"))).ok().as_deref(),
            Some(r" AND toString(properties.$app) = 'it\'s api'")
        );
        assert!(filter(&src(Some("app) OR (1"), Some("x"))).is_err(), "a name goes in the query as it is");
        assert!(filter(&src(Some("app"), None)).is_err(), "a property needs its value");
    }

    #[test]
    fn the_newest_stack_is_read_innermost_frame_first() {
        let list = json!([{
            "type": "TypeError",
            "value": "Cannot read properties of undefined",
            "stacktrace": { "type": "resolved", "frames": [
                { "mangled_name": "main", "source": "node_modules/react/index.js", "line": 1, "in_app": false },
                { "resolved_name": "quote", "source": "src/bookings/quote.ts", "line": 42, "in_app": true },
            ] }
        }]);
        let s = stack(&Value::String(list.to_string())).expect("a stack");
        assert_eq!((s.kind.as_str(), s.frames.len()), ("TypeError", 2));
        assert_eq!(
            s.frames[0],
            Frame { function: "quote".into(), file: "src/bookings/quote.ts".into(), line: Some(42), in_app: true }
        );
    }

    #[test]
    fn a_fine_bucket_counts_in_its_hour_too() {
        let hour = NOW - NOW.rem_euclid(HOUR_MS);
        let rows = vec![
            vec![json!("i1"), json!((hour - HOUR_MS) / 1000), json!(false), json!(4)],
            vec![json!("i1"), json!(hour / 1000), json!(true), json!(2)],
            vec![json!("i1"), json!((hour + FINE_MS) / 1000), json!(1), json!("3")],
        ];
        let c = counts(&rows);
        let (hours, fine) = &c["i1"];
        assert_eq!(hours.get(&hour), Some(&5));
        assert_eq!(hours.get(&(hour - HOUR_MS)), Some(&4));
        assert_eq!(fine.values().sum::<u32>(), 5);
    }

    fn found(status: &str) -> Found {
        let hour = NOW - NOW.rem_euclid(HOUR_MS);
        Found {
            issues: vec![Issue {
                id: "i1".into(),
                first_s: (NOW - 2 * HOUR_MS) / 1000,
                last_s: NOW / 1000,
                people: People { hour: 1, day: 3, week: 4 },
                stack: None,
            }],
            names: BTreeMap::from([(
                "i1".into(),
                Named {
                    created_s: (NOW - 20 * super::super::DAY_MS) / 1000,
                    status: status.into(),
                    name: "TypeError: x".into(),
                },
            )]),
            counts: Counts::from([("i1".into(), (BTreeMap::from([(hour, 7)]), BTreeMap::new()))]),
            more: false,
        }
    }

    #[test]
    fn a_posthog_issue_is_one_problem_first_seen_when_posthog_first_saw_it() {
        let mut kept = Kept::default();
        let left_out = merge(&mut kept, "api", "production", found("active"), from_ms(NOW));
        assert!(!left_out);
        let p = kept.problems.values().next().expect("one problem");
        assert_eq!((p.source, p.name.as_str(), p.key.as_str()), (SignalKind::Posthog, "TypeError: x", "i1"));
        assert_eq!(p.first_seen, NOW - 20 * super::super::DAY_MS, "older than the 8 days read");
        assert_eq!((p.hours.values().sum::<u32>(), p.people.map(|p| p.day)), (7, Some(3)));
        assert!(p.history_from.is_some(), "its history is PostHog's from the first read");
    }

    #[test]
    fn an_issue_suppressed_in_posthog_is_not_a_problem() {
        let mut kept = Kept::default();
        merge(&mut kept, "api", "production", found("suppressed"), from_ms(NOW));
        assert!(kept.problems.is_empty());
    }

    #[test]
    fn names_join_the_type_and_message_once() {
        let rows = vec![
            vec![json!("a"), json!(1), json!("active"), json!("TypeError"), json!("boom")],
            vec![json!("b"), json!(1), json!("active"), json!("Boom"), json!("Boom at x")],
        ];
        let n = names(&rows);
        assert_eq!((n["a"].name.as_str(), n["b"].name.as_str()), ("TypeError: boom", "Boom at x"));
    }

    #[test]
    fn ids_reach_the_query_only_as_literals() {
        let q = names_query(&["a'b".into()]);
        assert!(q.ends_with(r"IN ('a\'b')"), "{q}");
    }
}
