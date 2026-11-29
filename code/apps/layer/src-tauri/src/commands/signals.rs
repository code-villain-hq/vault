//! Signals (§31): what the view shows, Refresh and Dismiss, and where each
//! repository's problems are.

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{blocking, grafana_client, AppState};
use crate::config::SignalSource;
use crate::error::{Error, Result};
use crate::signals::{self, counts, decide, read, Problem, Release, Signals, State, DAY_MS, FINE_MS, HOUR_MS};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalsView {
    /// Grafana is connected (Settings → Logs).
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
    pub read_at: Option<i64>,
    pub error: Option<String>,
    pub failures: u32,
    pub more: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProblemView {
    pub id: String,
    pub repo: String,
    pub repo_name: String,
    pub environment: String,
    pub name: String,
    pub state: State,
    pub first_seen: i64,
    pub last_seen: i64,
    /// Lines in the view's range; "at least" when `more`.
    pub count: u32,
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
    pub explore: Option<String>,
    /// Its source cannot be read now: why, and since when it last could.
    pub source_error: Option<String>,
    pub read_at: Option<i64>,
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
        Ok(view(state, &signals.state::<Signals>(), range_ms(&range), chrono::Utc::now().timestamp_millis()))
    })
    .await
}

fn view(state: &AppState, signals: &Signals, range: i64, now: i64) -> SignalsView {
    let (projects, grafana) = state.config.with(|c| (c.projects.clone(), c.grafana.clone()));
    let name = |id: &str| projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
    let selector = |p: &Problem| {
        projects
            .iter()
            .find(|r| r.id == p.repo)
            .and_then(|r| r.signals.iter().find(|s| s.environment == p.environment))
            .map(|s| s.selector.clone())
    };
    let kept = signals.kept.lock();
    let sources: Vec<SourceView> = kept
        .sources
        .iter()
        .map(|s| SourceView {
            repo: s.repo.clone(),
            repo_name: name(&s.repo),
            environment: s.environment.clone(),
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
                repo: p.repo.clone(),
                repo_name: name(&p.repo),
                environment: p.environment.clone(),
                name: p.name.clone(),
                state: standing.state,
                first_seen: p.first_seen,
                last_seen: p.last_seen,
                count,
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
                explore: grafana.as_ref().zip(selector(p)).and_then(|(g, sel)| {
                    explore_link(&g.base_url, g.datasource.as_deref(), &sel, p.needle.as_deref(), range)
                }),
                source_error: source.and_then(|s| s.error.clone()),
                read_at: source.and_then(|s| s.read_at),
            }
        })
        .collect();
    problems.sort_by_key(|p| std::cmp::Reverse(p.last_seen));
    let unset = projects.iter().filter(|p| p.signals.is_empty()).map(|p| p.name.clone()).collect();
    SignalsView { connected: grafana.is_some(), unset, sources, problems }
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
            p.dismissed_at = dismissed.then(|| chrono::Utc::now().timestamp_millis());
            p.back_from_dismissed = false;
        }
        signals.save();
        Ok(())
    })
    .await
}

/// Say where a repository's problems are, per environment (SIG-3). Each
/// selector is checked against the site's labels before anything is
/// saved, so one that matches no stream is never kept.
#[tauri::command]
pub async fn set_signal_sources(app: AppHandle, project_id: String, sources: Vec<SignalSource>) -> Result<()> {
    let sources = tidy(sources)?;
    if !sources.is_empty() {
        let state = app.state::<AppState>();
        let (client, cfg) = grafana_client(&state)?;
        let uid = signals::run::datasource(&client, cfg.datasource).await?;
        let to = chrono::Utc::now().timestamp_millis() * 1_000_000;
        for s in &sources {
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

/// Environments named once each, with a selector each.
fn tidy(sources: Vec<SignalSource>) -> Result<Vec<SignalSource>> {
    let mut out: Vec<SignalSource> = Vec::new();
    for s in sources {
        let environment = s.environment.trim().to_string();
        let selector = s.selector.trim().to_string();
        if environment.is_empty() && selector.is_empty() {
            continue;
        }
        if environment.is_empty() {
            return Err(Error::Other(format!("Name the environment {selector} is for.")));
        }
        if !selector.starts_with('{') || !selector.contains('}') {
            return Err(Error::Other(format!(
                "{environment}: a stream selector starts with {{ and names labels, like {{app=\"api\"}}."
            )));
        }
        if out.iter().any(|o| o.environment == environment) {
            return Err(Error::Other(format!("{environment} is named twice.")));
        }
        out.push(SignalSource { environment, selector });
    }
    Ok(out)
}

/// The `{…}` a query starts with: what the labels endpoint matches.
fn stream_selector(query: &str) -> &str {
    let q = query.trim();
    q.find('}').map_or(q, |end| &q[..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(environment: &str, selector: &str) -> SignalSource {
        SignalSource { environment: environment.into(), selector: selector.into() }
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
