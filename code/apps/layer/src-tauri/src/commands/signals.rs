//! Signals (§31): what the view shows, Refresh and Dismiss, and where each
//! repository's problems are.

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use super::{blocking, grafana_client, issue_link, posthog_client, AppState};
use crate::config::{SignalKind, SignalSource};
use crate::error::{Error, Result};
use crate::integrations::posthog::project_id;
use crate::mcp::{arg, str_prop, tool};
use crate::pty::PaneInfo;
use crate::signals::posthog::property_ok;
use crate::signals::{
    self, counts, decide, read, Filed, Problem, Release, Signals, Stack, State, DAY_MS, FINE_MS, HOUR_MS,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalsView {
    /// Grafana or PostHog is connected (Settings → Logs).
    pub connected: bool,
    /// The repositories that say nowhere where their problems are (SIG-14).
    pub unset: Vec<String>,
    pub sources: Vec<SourceView>,
    pub problems: Vec<ProblemView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
    pub repo: String,
    pub repo_name: String,
    pub environment: String,
    pub kind: SignalKind,
    pub read_at: Option<i64>,
    pub error: Option<String>,
    pub failures: u32,
    pub more: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProblemView {
    pub id: String,
    pub source: SignalKind,
    pub repo: String,
    pub repo_name: String,
    pub environment: String,
    pub name: String,
    pub state: State,
    pub first_seen: i64,
    pub last_seen: i64,
    /// Lines, or PostHog's exceptions, in the view's range; "at least"
    /// when `more`.
    pub count: u32,
    /// People it happened to in the range (PostHog only).
    pub people: Option<u32>,
    pub more: bool,
    /// The range in buckets of `step` milliseconds, oldest first.
    pub buckets: Vec<u32>,
    pub step: i64,
    pub release: Option<Release>,
    pub last_hour: u32,
    pub times_usual: Option<u32>,
    pub back_from_dismissed: bool,
    /// Its repository's releases in the range, for the chart (SIG-9).
    pub releases: Vec<Release>,
    pub lines: Vec<LineView>,
    pub stack: Option<Stack>,
    /// The problem in PostHog, or its query in Grafana Explore.
    pub link: Option<String>,
    /// Its source cannot be read now: why, and since when it last could.
    pub source_error: Option<String>,
    pub read_at: Option<i64>,
    /// The room of the chat its last Investigate opened, and the ticket
    /// that chat filed (SIG-10).
    pub chat: Option<String>,
    pub ticket: Option<Filed>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    /// Epoch milliseconds.
    pub time: i64,
    pub line: String,
    pub labels: serde_json::Value,
}

fn range_ms(range: &str) -> i64 {
    match range {
        "1h" => HOUR_MS,
        "7d" => 7 * DAY_MS,
        _ => DAY_MS,
    }
}

/// Everything the view shows for the last `range` (`1h`, `24h` or `7d`).
#[tauri::command]
pub async fn signals_view(app: AppHandle, range: String) -> Result<SignalsView> {
    let signals = app.clone();
    blocking(app, move |state| {
        Ok(view(
            state,
            &signals.state::<Signals>(),
            range_ms(&range),
            code_villain_time::Timestamp::now().as_millisecond(),
        ))
    })
    .await
}

fn view(state: &AppState, signals: &Signals, range: i64, now: i64) -> SignalsView {
    let (projects, grafana, posthog) =
        state.config.with(|c| (c.projects.clone(), c.grafana.clone(), c.posthog.clone()));
    let name = |id: &str| projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
    let source_of = |p: &Problem| {
        projects
            .iter()
            .find(|r| r.id == p.repo)
            .and_then(|r| r.signals.iter().find(|s| s.environment == p.environment))
            .cloned()
    };
    let link = |p: &Problem| {
        let src = source_of(p)?;
        match p.source {
            SignalKind::Loki => grafana.as_ref().and_then(|g| {
                explore_link(&g.base_url, g.datasource.as_deref(), &src.selector, p.needle.as_deref(), range)
            }),
            SignalKind::Posthog => Some(issue_link(&posthog.as_ref()?.host, src.project.as_deref()?, &p.key)),
        }
    };
    let kept = signals.kept.lock();
    let sources: Vec<SourceView> = kept
        .sources
        .iter()
        .map(|s| SourceView {
            repo: s.repo.clone(),
            repo_name: name(&s.repo),
            environment: s.environment.clone(),
            kind: s.kind,
            read_at: s.read_at,
            error: s.error.clone(),
            failures: s.failures,
            more: s.more,
        })
        .collect();
    let mut problems: Vec<ProblemView> = kept
        .problems
        .values()
        .filter(|p| p.last_seen >= now - range)
        .map(|p| {
            let all = kept.releases.get(&p.repo).map(Vec::as_slice).unwrap_or_default();
            let standing = decide(p, now, all, range);
            let (count, buckets) = counts(p, now, range);
            let source = kept.sources.iter().find(|s| s.repo == p.repo && s.environment == p.environment);
            ProblemView {
                id: p.id.clone(),
                source: p.source,
                repo: p.repo.clone(),
                repo_name: name(&p.repo),
                environment: p.environment.clone(),
                name: p.name.clone(),
                state: standing.state,
                first_seen: p.first_seen,
                last_seen: p.last_seen,
                count,
                people: p.people.map(|n| n.within(range)),
                more: source.is_some_and(|s| s.more),
                buckets,
                step: if range <= HOUR_MS { FINE_MS } else { HOUR_MS },
                release: standing.release,
                last_hour: standing.last_hour,
                times_usual: standing.times_usual,
                back_from_dismissed: p.back_from_dismissed,
                releases: all.iter().filter(|r| r.at >= now - range).cloned().collect(),
                lines: p
                    .lines
                    .iter()
                    .map(|l| LineView { time: l.time_ns / 1_000_000, line: l.line.clone(), labels: l.labels.clone() })
                    .collect(),
                stack: p.stack.clone(),
                link: link(p),
                source_error: source.and_then(|s| s.error.clone()),
                read_at: source.and_then(|s| s.read_at),
                chat: p.chat.clone(),
                ticket: p.ticket.clone(),
            }
        })
        .collect();
    problems.sort_by_key(|p| std::cmp::Reverse(p.last_seen));
    let unset = projects.iter().filter(|p| p.signals.is_empty()).map(|p| p.name.clone()).collect();
    SignalsView { connected: grafana.is_some() || posthog.is_some(), unset, sources, problems }
}

/// The problem's lines in Grafana Explore, for the view's range.
fn explore_link(base: &str, uid: Option<&str>, selector: &str, needle: Option<&str>, range: i64) -> Option<String> {
    let (mut expr, _) = read::query(selector);
    if let Some(n) = needle {
        expr = format!("{expr} |= \"{}\"", n.replace('\\', r"\\").replace('"', "\\\""));
    }
    let from = match range {
        r if r <= HOUR_MS => "now-1h",
        r if r <= DAY_MS => "now-24h",
        _ => "now-7d",
    };
    let mut query = json!({ "refId": "A", "expr": expr });
    if let Some(uid) = uid {
        query["datasource"] = json!({ "type": "loki", "uid": uid });
    }
    let mut pane = json!({ "queries": [query], "range": { "from": from, "to": "now" } });
    if let Some(uid) = uid {
        pane["datasource"] = json!(uid);
    }
    let mut url = reqwest::Url::parse(&format!("{}/explore", base.trim_end_matches('/'))).ok()?;
    url.query_pairs_mut().append_pair("schemaVersion", "1").append_pair("panes", &json!({ "a": pane }).to_string());
    Some(url.to_string())
}

/// Read every source now (SIG-5).
#[tauri::command]
pub async fn signals_refresh(app: AppHandle) {
    app.state::<Signals>().wake.notify_one();
}

/// Dismiss a problem, or with `dismissed` false restore it (SIG-11).
#[tauri::command]
pub async fn signal_dismiss(app: AppHandle, id: String, dismissed: bool) -> Result<()> {
    let handle = app.clone();
    blocking(app, move |_| {
        let signals = handle.state::<Signals>();
        {
            let mut kept = signals.kept.lock();
            let p =
                kept.problems.get_mut(&id).ok_or_else(|| Error::Other("That problem is no longer there.".into()))?;
            p.dismissed_at = dismissed.then(|| code_villain_time::Timestamp::now().as_millisecond());
            p.back_from_dismissed = false;
        }
        signals.save();
        Ok(())
    })
    .await
}

/// Investigate (SIG-10): a chat whose first prompt is the problem. The
/// problem keeps the chat's room, so a ticket its agent files shows on the
/// card; before, nothing tied the two and the card never said one existed.
#[tauri::command]
pub async fn signal_investigate(app: AppHandle, id: String, agent_id: String, prompt: String) -> Result<PaneInfo> {
    let handle = app.clone();
    blocking(app, move |state| {
        let pane =
            super::panes::open_chat(&handle, state, agent_id, Some(prompt), None, super::panes::Resume::No, false)?;
        let signals = handle.state::<Signals>();
        if let Some(p) = signals.kept.lock().problems.get_mut(&id) {
            p.chat = Some(pane.cwd.clone());
        }
        signals.save();
        Ok(pane)
    })
    .await
}

/// After an agent's `*_create_issue` in `chat`: the ticket is the problem's
/// that chat was opened for, if any. What the tool returned is passed on.
pub async fn signal_ticket_filed(app: &AppHandle, tool: &str, filed: Value, chat: Option<String>) -> Result<Value> {
    let (Some(room), Some(key)) =
        (chat, filed.get("key").and_then(Value::as_str).filter(|_| tool.ends_with("_create_issue")))
    else {
        return Ok(filed);
    };
    let key = key.to_string();
    let url = filed.get("url").and_then(Value::as_str).map(str::to_string);
    let handle = app.clone();
    blocking(app.clone(), move |state| {
        let url = url.or_else(|| state.config.with(|c| crate::tickets::url_of(c, &key)));
        let signals = handle.state::<Signals>();
        let took = signals.kept.lock().filed(&room, &key, url);
        if took {
            signals.save();
            let _ = handle.emit("signals:changed", ());
        }
        Ok(())
    })
    .await?;
    Ok(filed)
}

/// Say where a repository's problems are, per environment (SIG-3). Each
/// selector is checked against the site's labels, and each PostHog project
/// against the ones the key can read, before anything is saved, so one
/// that matches nothing is never kept.
#[tauri::command]
pub async fn set_signal_sources(app: AppHandle, project_id: String, sources: Vec<SignalSource>) -> Result<()> {
    let sources = tidy(sources)?;
    let state = app.state::<AppState>();
    let from_posthog: Vec<&SignalSource> = sources.iter().filter(|s| s.kind == SignalKind::Posthog).collect();
    if !from_posthog.is_empty() {
        let readable = posthog_client(&state)?.projects().await?;
        for s in from_posthog {
            let id = s.project.as_deref().unwrap_or_default();
            if !readable.iter().any(|p| p.id == id) {
                return Err(Error::Other(format!(
                    "{}: the PostHog key cannot read project {id}. Choose one of its projects.",
                    s.environment
                )));
            }
        }
    }
    let loki: Vec<&SignalSource> = sources.iter().filter(|s| s.kind == SignalKind::Loki).collect();
    if !loki.is_empty() {
        let (client, cfg) = grafana_client(&state)?;
        let uid = signals::run::datasource(&client, cfg.datasource).await?;
        let to = code_villain_time::Timestamp::now().as_millisecond() * 1_000_000;
        for s in loki {
            let selector = stream_selector(&s.selector);
            let labels = client.labels(&uid, None, Some(selector), to - 7 * DAY_MS * 1_000_000, to).await?;
            if labels.is_empty() {
                return Err(Error::Other(format!(
                    "No streams match {selector} in the last 7 days. Check the labels with grafana_labels, or in Grafana's Explore."
                )));
            }
        }
    }
    let handle = app.clone();
    blocking(app, move |state| {
        state.config.update(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.id == project_id) {
                p.signals = sources;
            }
        })?;
        handle.state::<Signals>().wake.notify_one();
        Ok(())
    })
    .await
}

/// Environments named once each, each with what its kind needs.
fn tidy(sources: Vec<SignalSource>) -> Result<Vec<SignalSource>> {
    let mut out: Vec<SignalSource> = Vec::new();
    let some = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    for s in sources {
        let environment = s.environment.trim().to_string();
        let selector = s.selector.trim().to_string();
        let (project, property, value) = (some(s.project), some(s.property), s.value);
        let blank = selector.is_empty() && project.is_none() && property.is_none();
        if environment.is_empty() && blank {
            continue;
        }
        if environment.is_empty() {
            return Err(Error::Other(format!("Name the environment {selector} is for.")));
        }
        if out.iter().any(|o| o.environment == environment) {
            return Err(Error::Other(format!("{environment} is named twice.")));
        }
        let source = match s.kind {
            SignalKind::Loki => {
                if !selector.starts_with('{') || !selector.contains('}') {
                    return Err(Error::Other(format!(
                        "{environment}: a stream selector starts with {{ and names labels, like {{app=\"api\"}}."
                    )));
                }
                SignalSource {
                    environment,
                    kind: SignalKind::Loki,
                    selector,
                    project: None,
                    property: None,
                    value: None,
                }
            }
            SignalKind::Posthog => {
                let project =
                    project.ok_or_else(|| Error::Other(format!("{environment}: choose a PostHog project.")))?;
                project_id(&project)?;
                let value = property.as_ref().and(value);
                if let Some(p) = &property {
                    if !property_ok(p) {
                        return Err(Error::Other(format!(
                            "{environment}: an event property is letters, digits, _ and $, like $app or service; {p} is not one."
                        )));
                    }
                    if value.is_none() {
                        return Err(Error::Other(format!("{environment}: give the value {p} has for this service.")));
                    }
                }
                SignalSource {
                    environment,
                    kind: SignalKind::Posthog,
                    selector: String::new(),
                    project: Some(project),
                    property,
                    value,
                }
            }
        };
        out.push(source);
    }
    Ok(out)
}

/// The `{…}` a query starts with: what the labels endpoint matches.
fn stream_selector(query: &str) -> &str {
    let q = query.trim();
    q.find('}').map_or(q, |end| &q[..=end])
}

pub fn signals_owns(name: &str) -> bool {
    matches!(name, "signals_list" | "signal_get" | "signal_dismiss")
}

pub fn signals_tools() -> Vec<Value> {
    let range = str_prop("1h, 24h or 7d: the counts' range. Default 24h");
    vec![
        tool(
            "signals_list",
            "The production problems Layer's Signals view shows: errors from PostHog's error \
             tracking and from Loki, per repository and environment, with where each stands \
             (release: started after a release; spiking; new; known; dismissed), how often it \
             happened in the range, and its link. The sources that cannot be read say why. Reads only.",
            json!({ "range": range }),
            vec![],
        ),
        tool(
            "signal_get",
            "One problem from signals_list, by its id: everything signals_list says, its counts \
             in buckets, its newest stack trace (PostHog: frames innermost first, in_app marks the \
             service's own code) or its newest log lines (Loki). For more of a PostHog issue, \
             posthog_issue; for more lines, grafana_logs. Reads only.",
            json!({ "id": str_prop("The problem's id from signals_list"), "range": range }),
            vec!["id"],
        ),
        tool(
            "signal_dismiss",
            "Dismiss a problem in Layer's Signals view, the same as its Dismiss button: it leaves \
             Needs a look until it spikes or comes back after 7 quiet days, and the person can \
             Restore it. Use it when the person says to dismiss it, and not otherwise.",
            json!({ "id": str_prop("The problem's id from signals_list") }),
            vec!["id"],
        ),
    ]
}

pub async fn signals_call(app: &AppHandle, name: &str, args: Value) -> Result<Value> {
    if name == "signal_dismiss" {
        let id =
            arg(&args, "id").ok_or_else(|| Error::Other("give the problem's id from signals_list".into()))?.to_string();
        signal_dismiss(app.clone(), id.clone(), true).await?;
        let _ = app.emit("signals:changed", ());
        return Ok(json!({ "dismissed": id }));
    }
    let range = range_ms(arg(&args, "range").unwrap_or("24h"));
    let id = arg(&args, "id").map(str::to_string);
    let name = name.to_string();
    let signals = app.clone();
    blocking(app.clone(), move |state| {
        let mut v =
            view(state, &signals.state::<Signals>(), range, code_villain_time::Timestamp::now().as_millisecond());
        match name.as_str() {
            "signals_list" => {
                for p in &mut v.problems {
                    p.lines.clear();
                    p.stack = None;
                    p.buckets.clear();
                }
                Ok(json!({ "sources": v.sources, "problems": v.problems, "unset": v.unset }))
            }
            _ => {
                let id = id.ok_or_else(|| Error::Other("give the problem's id from signals_list".into()))?;
                let p = v.problems.into_iter().find(|p| p.id == id).ok_or_else(|| {
                    Error::NotFound(format!("problem {id} (it may be quiet for longer than the range)"))
                })?;
                Ok(serde_json::to_value(p)?)
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(environment: &str, selector: &str) -> SignalSource {
        SignalSource {
            environment: environment.into(),
            kind: SignalKind::Loki,
            selector: selector.into(),
            project: None,
            property: None,
            value: None,
        }
    }

    fn posthog(environment: &str, project: &str, property: Option<&str>, value: Option<&str>) -> SignalSource {
        SignalSource {
            environment: environment.into(),
            kind: SignalKind::Posthog,
            selector: String::new(),
            project: Some(project.into()),
            property: property.map(str::to_string),
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn a_posthog_source_needs_a_project_and_a_property_needs_its_value() {
        let got = tidy(vec![posthog("production", " 12 ", Some(" $app "), Some("api"))]).expect("tidy");
        assert_eq!(got, vec![posthog("production", "12", Some("$app"), Some("api"))]);
        assert!(tidy(vec![posthog("production", "", None, None)]).is_err());
        assert!(tidy(vec![posthog("production", "../1", None, None)]).is_err());
        assert!(tidy(vec![posthog("production", "12", Some("app"), None)]).is_err());
        assert!(tidy(vec![posthog("production", "12", Some("a b"), Some("x"))]).is_err());
    }

    #[test]
    fn a_value_without_a_property_is_dropped() {
        let got = tidy(vec![posthog("production", "12", None, Some("api"))]).expect("tidy");
        assert_eq!(got, vec![posthog("production", "12", None, None)]);
    }

    #[test]
    fn sources_are_trimmed_and_blank_rows_dropped() {
        let got = tidy(vec![src(" production ", " {app=\"api\"} "), src("", "")]).expect("tidy");
        assert_eq!(got, vec![src("production", "{app=\"api\"}")]);
    }

    #[test]
    fn a_source_needs_an_environment_a_selector_and_no_twin() {
        assert!(tidy(vec![src("", "{app=\"api\"}")]).is_err());
        assert!(tidy(vec![src("production", "app=api")]).is_err());
        assert!(tidy(vec![src("production", "{a=\"1\"}"), src("production", "{a=\"2\"}")]).is_err());
    }

    #[test]
    fn the_labels_are_asked_with_the_selector_alone() {
        assert_eq!(stream_selector(r#"{app="api"} |= "boom""#), r#"{app="api"}"#);
    }

    #[test]
    fn the_explore_link_carries_the_problems_query() {
        let url = explore_link("https://g.example", Some("loki1"), r#"{app="api"}"#, Some("failed for"), DAY_MS)
            .expect("url");
        let parsed = reqwest::Url::parse(&url).expect("parses");
        let panes = parsed.query_pairs().find(|(k, _)| k == "panes").map(|(_, v)| v.to_string()).expect("panes");
        let panes: serde_json::Value = serde_json::from_str(&panes).expect("json");
        assert_eq!(panes["a"]["datasource"], "loki1");
        assert_eq!(panes["a"]["range"]["from"], "now-24h");
        assert!(panes["a"]["queries"][0]["expr"].as_str().is_some_and(|e| e.ends_with(r#"|= "failed for""#)));
    }
}
