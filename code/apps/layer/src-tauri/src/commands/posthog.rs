//! PostHog: connecting it, the projects a repository's problems can be in,
//! and the tool agents read one of its issues with (SIG-2, SIG-13). The
//! tool is defined here, as Grafana's are, and `mcp.rs` hands it its calls.

use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use tauri::{AppHandle, State};

use crate::config::{PosthogConfig, SignalKind};
use crate::error::{Error, Result};
use crate::integrations::posthog::{self, Posthog, Project};
use crate::mcp::{arg, str_prop, tool};
use crate::secrets;
use crate::signals::posthog::{literal, names, names_query, stack};

use super::AppState;

pub(crate) fn posthog_client(state: &AppState) -> Result<Posthog> {
    let cfg = state.config.read().posthog.ok_or(Error::NotConfigured("PostHog"))?;
    let key = secrets::get(secrets::POSTHOG)?.ok_or(Error::NotConfigured("PostHog"))?;
    Posthog::new(&cfg.host, &key)
}

/// Connect PostHog, answering how many projects the key can read. Verified
/// before anything is saved (SIG-2), so a key that reads nothing never
/// looks like a working setup.
#[tauri::command]
pub async fn posthog_connect(app: AppHandle, state: State<'_, AppState>, host: String, key: String) -> Result<usize> {
    let host = posthog::host(&host)?;
    let was = state.config.read().posthog.map(|p| p.host);
    let key = {
        let (typed, url) = (key, host.clone());
        super::blocking(app.clone(), move |_| {
            super::stored_or(secrets::POSTHOG, &typed, "PostHog", was.as_deref(), &url)
        })
        .await?
    };
    let projects = Posthog::new(&host, &key)?.projects().await?;
    if projects.is_empty() {
        return Err(Error::Other(
            "The key can read no project. Give it access to the project your services send errors to.".into(),
        ));
    }
    super::blocking(app, move |state| {
        secrets::set(secrets::POSTHOG, &key)?;
        state.config.update(|c| c.posthog = Some(PosthogConfig { host }))
    })
    .await?;
    Ok(projects.len())
}

/// The projects the key can read, for choosing where a repository's
/// problems are (SIG-3).
#[tauri::command]
pub async fn posthog_projects(state: State<'_, AppState>) -> Result<Vec<Project>> {
    posthog_client(&state)?.projects().await
}

/// An issue's page in PostHog. PostHog's own route is `error-tracking`;
/// older links say `error_tracking`, which `parse_link` still reads.
pub fn issue_link(host: &str, project: &str, issue: &str) -> String {
    format!("{}/project/{project}/error-tracking/{issue}", host.trim_end_matches('/'))
}

pub fn posthog_owns(name: &str) -> bool {
    name == "posthog_issue"
}

pub fn posthog_tools() -> Vec<Value> {
    vec![tool(
        "posthog_issue",
        "One error tracking issue from the PostHog the user connected to Layer: its name, \
         status and when PostHog first saw it, how many times and to how many people it \
         happened each day of the last 7, and its 5 newest exceptions with their stack traces \
         (frames innermost first; in_app marks the service's own code). Give the issue's id \
         from signals_list, or a link to it in PostHog. Reads only.",
        json!({
            "issue": str_prop("The issue's id, or its PostHog link (…/project/<id>/error-tracking/<issue>)"),
            "project": str_prop("The PostHog project id. Default: the link's, or the one the repositories' sources use"),
        }),
        vec!["issue"],
    )]
}

/// An issue id from outside, before it goes in a query: PostHog's are UUIDs.
fn issue_id(id: &str) -> Result<&str> {
    let id = id.trim();
    if !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        Ok(id)
    } else {
        Err(Error::Other(format!("{id} is not a PostHog issue id")))
    }
}

/// The project and issue a link names, if it is a link to `host`.
fn parse_link(link: &str, host: &str) -> Result<Option<(String, String)>> {
    let Ok(url) = reqwest::Url::parse(link.trim()) else { return Ok(None) };
    if url.origin().ascii_serialization() != host {
        return Err(Error::Other(format!("That link is not to the PostHog Layer is connected to ({host}).")));
    }
    let parts: Vec<&str> = url.path_segments().map(Iterator::collect).unwrap_or_default();
    match parts.as_slice() {
        ["project", project, "error-tracking" | "error_tracking", issue, ..] => {
            Ok(Some((posthog::project_id(project)?.to_string(), issue_id(issue)?.to_string())))
        }
        _ => Err(Error::Other("That PostHog link is not to an error tracking issue.".into())),
    }
}

/// The project agents mean when they name none: the one the repositories'
/// PostHog sources use, when there is one.
fn default_project(state: &AppState) -> Result<String> {
    let mut used: Vec<String> = state.config.with(|c| {
        c.projects
            .iter()
            .flat_map(|p| p.signals.iter())
            .filter(|s| s.kind == SignalKind::Posthog)
            .filter_map(|s| s.project.clone())
            .collect()
    });
    used.sort();
    used.dedup();
    match used.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::Other("Name the PostHog project: no repository has a PostHog source yet.".into())),
        many => Err(Error::Other(format!("Name the PostHog project, one of {}.", many.join(", ")))),
    }
}

fn rfc3339(secs: i64) -> Value {
    Utc.timestamp_opt(secs, 0).single().map_or(Value::Null, |t| json!(t.to_rfc3339()))
}

pub async fn posthog_call(state: &AppState, name: &str, args: Value) -> Result<Value> {
    if name != "posthog_issue" {
        return Err(Error::NotFound(format!("tool {name}")));
    }
    let client = posthog_client(state)?;
    let given = arg(&args, "issue").ok_or_else(|| Error::Other("give the issue's id or link".into()))?;
    let (link_project, issue) = match parse_link(given, client.host())? {
        Some((p, i)) => (Some(p), i),
        None => (None, issue_id(given)?.to_string()),
    };
    let project = match arg(&args, "project").map(str::to_string).or(link_project) {
        Some(p) => posthog::project_id(&p)?.to_string(),
        None => default_project(state)?,
    };
    let id = literal(&issue);
    let named = names(&client.query(&project, &names_query(std::slice::from_ref(&issue)), "Layer: issue").await?);
    let of_issue = format!("event = '$exception' AND toString(properties.$exception_issue_id) = {id}");
    let days = client
        .query(
            &project,
            &format!(
                "SELECT intDiv(toUnixTimestamp(timestamp), 86400) * 86400 AS day, count(), uniq(person_id) \
                 FROM events WHERE {of_issue} AND timestamp > now() - INTERVAL 7 DAY GROUP BY day ORDER BY day"
            ),
            "Layer: issue by day",
        )
        .await?;
    let newest = client
        .query(
            &project,
            &format!(
                "SELECT toUnixTimestamp(timestamp), properties.$exception_list, properties.$lib, \
                 properties.$app_version FROM events WHERE {of_issue} AND timestamp > now() - INTERVAL 30 DAY \
                 ORDER BY timestamp DESC LIMIT 5"
            ),
            "Layer: newest exceptions",
        )
        .await?;
    let n = named.get(&issue);
    Ok(json!({
        "project": project,
        "issue": issue,
        "name": n.map(|n| n.name.clone()),
        "status": n.map(|n| n.status.clone()),
        "first_seen": n.map_or(Value::Null, |n| rfc3339(n.created_s)),
        "days": days.iter().map(|r| json!({
            "day": rfc3339(r.first().and_then(Value::as_i64).unwrap_or(0)),
            "times": r.get(1),
            "people": r.get(2),
        })).collect::<Vec<_>>(),
        "newest": newest.iter().map(|r| json!({
            "time": rfc3339(r.first().and_then(Value::as_i64).unwrap_or(0)),
            "exception": r.get(1).and_then(stack),
            "lib": r.get(2),
            "app_version": r.get(3),
        })).collect::<Vec<_>>(),
        "link": issue_link(client.host(), &project, &issue),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISSUE: &str = "01933c5e-6a0f-7c1b-9d7e-2f4a8b3c1d00";

    #[test]
    fn a_link_names_its_project_and_issue() {
        for path in ["error-tracking", "error_tracking"] {
            let link = format!("https://eu.posthog.com/project/123/{path}/{ISSUE}?tab=stack");
            assert_eq!(
                parse_link(&link, "https://eu.posthog.com").ok().flatten(),
                Some(("123".to_string(), ISSUE.to_string())),
                "{path}"
            );
        }
        assert_eq!(parse_link(ISSUE, "https://eu.posthog.com").ok().flatten(), None, "an id is not a link");
    }

    #[test]
    fn a_link_to_another_posthog_or_page_is_refused() {
        let other = format!("https://us.posthog.com/project/123/error-tracking/{ISSUE}");
        assert!(parse_link(&other, "https://eu.posthog.com").is_err());
        assert!(parse_link("https://eu.posthog.com/project/123/insights", "https://eu.posthog.com").is_err());
    }

    #[test]
    fn an_issue_id_is_checked_before_it_reaches_a_query() {
        assert!(issue_id(ISSUE).is_ok());
        assert!(issue_id("x' OR 1=1 --").is_err());
    }

    #[test]
    fn the_issue_link_is_its_page_in_the_project() {
        assert_eq!(
            issue_link("https://eu.posthog.com/", "123", ISSUE),
            format!("https://eu.posthog.com/project/123/error-tracking/{ISSUE}")
        );
    }
}
