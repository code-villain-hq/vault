//! PostHog: the projects a personal API key can read, and HogQL queries
//! over their exceptions (SIG-2, SIG-5). Only reads; nothing here changes
//! anything in PostHog.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http_client;
use crate::error::{Error, Result};

/// PostHog Cloud's two app addresses. `*.i.posthog.com` only takes events
/// in; the private API answers on these.
pub const US: &str = "https://us.posthog.com";
pub const EU: &str = "https://eu.posthog.com";
/// Pages of projects read at most while connecting.
const PROJECT_PAGES: usize = 10;

pub struct Posthog {
    host: String,
    auth: String,
    client: reqwest::Client,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Kept as text: it is only ever put back into a path.
    #[serde(deserialize_with = "id_text")]
    pub id: String,
    pub name: String,
}

fn id_text<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        other => other.to_string(),
    })
}

/// The address a user typed, as the app keeps it: https, no path, and the
/// app's address rather than the one events go in at.
pub fn host(typed: &str) -> Result<String> {
    let typed = typed.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(typed).map_err(|_| Error::Other(format!("PostHog's address is not one: {typed}")))?;
    let name = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if name.ends_with(".i.posthog.com") {
        return Err(Error::Other(format!(
            "{name} only takes events in. Use {} or {} for PostHog Cloud.",
            US.trim_start_matches("https://"),
            EU.trim_start_matches("https://")
        )));
    }
    let origin = url.origin().ascii_serialization();
    super::require_https(&origin, "PostHog's address")?;
    Ok(match name.as_str() {
        "app.posthog.com" => US.to_string(),
        _ => origin,
    })
}

/// A project id from outside (a link, a setting), before it goes in a path.
pub fn project_id(id: &str) -> Result<&str> {
    let id = id.trim();
    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(id)
    } else {
        Err(Error::Other(format!("{id} is not a PostHog project id: those are numbers")))
    }
}

impl Posthog {
    pub fn new(host: &str, key: &str) -> Result<Self> {
        let host = self::host(host)?;
        Ok(Self { host, auth: format!("Bearer {key}"), client: http_client() })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let res = req.header("Authorization", &self.auth).header("Accept", "application/json").send().await?;
        let status = res.status();
        let wait = res.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body = res.text().await?;
        if status.is_success() {
            return Ok(serde_json::from_str(&body)?);
        }
        Err(Error::Other(refused(status, &body, wait.as_deref())))
    }

    /// Every project the key can read, at most `PROJECT_PAGES` pages of
    /// them. Connecting asks this first, so a key that reads nothing is
    /// refused before it is saved (SIG-2).
    pub async fn projects(&self) -> Result<Vec<Project>> {
        let mut out = Vec::new();
        let mut url = format!("{}/api/projects/", self.host);
        for _ in 0..PROJECT_PAGES {
            let page = self.send(self.client.get(&url)).await?;
            let rows = page.get("results").cloned().unwrap_or(Value::Array(Vec::new()));
            out.extend(serde_json::from_value::<Vec<Project>>(rows)?);
            // The key goes only where it was saved for, whatever `next` says.
            match page.get("next").and_then(Value::as_str) {
                Some(next) if next.starts_with(&format!("{}/", self.host)) => url = next.to_string(),
                _ => break,
            }
        }
        Ok(out)
    }

    /// The rows of a HogQL query over one project, each a list of its
    /// columns in the order the query names them.
    pub async fn query(&self, project: &str, hogql: &str, name: &str) -> Result<Vec<Vec<Value>>> {
        let url = format!("{}/api/projects/{}/query/", self.host, project_id(project)?);
        let body = json!({ "query": { "kind": "HogQLQuery", "query": hogql }, "name": name });
        let v = self.send(self.client.post(url).json(&body)).await?;
        let rows = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(rows.into_iter().map(|r| r.as_array().cloned().unwrap_or_default()).collect())
    }
}

/// What a refusal says to the user: what to do about it, never the key.
fn refused(status: reqwest::StatusCode, body: &str, wait: Option<&str>) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("detail").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| trim(body));
    match status.as_u16() {
        401 => "PostHog does not accept the saved key (it may have expired or been deleted). \
                Create a new personal API key and enter it in Settings → Logs."
            .into(),
        403 => format!(
            "PostHog refused: {detail}. The personal API key needs the scopes error_tracking:read, \
             query:read and project:read."
        ),
        429 => match wait {
            Some(s) => format!("PostHog's query limit is reached; it can be read again in {s} s."),
            None => "PostHog's query limit is reached; it is read again later.".into(),
        },
        _ => format!("PostHog {status}: {detail}"),
    }
}

fn trim(body: &str) -> String {
    body.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_the_apps_origin_over_https() {
        assert_eq!(host("https://eu.posthog.com/project/1/").ok().as_deref(), Some(EU));
        assert_eq!(host("https://app.posthog.com").ok().as_deref(), Some(US));
        assert_eq!(host(" https://ph.acme.test/ ").ok().as_deref(), Some("https://ph.acme.test"));
        assert!(host("http://ph.acme.test").is_err(), "a key would travel unencrypted");
        assert!(host("eu.posthog.com").is_err());
    }

    #[test]
    fn the_ingestion_address_is_refused_with_the_one_to_use() {
        let Err(e) = host("https://eu.i.posthog.com") else { panic!("ingestion only") };
        assert!(e.to_string().contains("eu.posthog.com"), "{e}");
    }

    #[test]
    fn a_project_id_is_a_number_before_it_reaches_a_path() {
        assert_eq!(project_id(" 123385 ").ok(), Some("123385"));
        assert!(project_id("12/../34").is_err());
        assert!(project_id("").is_err());
    }

    #[test]
    fn a_refusal_says_what_to_do_and_never_carries_the_key() {
        let e = refused(reqwest::StatusCode::UNAUTHORIZED, "{}", None);
        assert!(e.contains("Settings → Logs"), "{e}");
        let e = refused(reqwest::StatusCode::FORBIDDEN, r#"{"detail":"missing scope query:read"}"#, None);
        assert!(e.contains("missing scope query:read") && e.contains("error_tracking:read"), "{e}");
        let e = refused(reqwest::StatusCode::TOO_MANY_REQUESTS, "{}", Some("30"));
        assert!(e.contains("30 s"), "{e}");
    }

    #[test]
    fn a_projects_id_is_read_as_text_whether_it_is_a_number_or_not() {
        let p: Vec<Project> =
            serde_json::from_value(json!([{ "id": 1, "name": "Web" }, { "id": "2", "name": "Api" }])).expect("parses");
        assert_eq!(p.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    }
}
