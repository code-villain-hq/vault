//! Locize: a project's translations, read and written with its API key.
//! The key stays in the keychain; agents reach this only through the
//! `locize_*` MCP tools (LOC-1..4).

use serde_json::{json, Map, Value};

use super::http_client;
use crate::error::{Error, Result};

/// Locize's API. The key is only ever sent here.
pub const API: &str = "https://api.locize.app";

pub struct Locize {
    auth: String,
    client: reqwest::Client,
}

/// A path part from outside (a setting, a tool's argument), before it goes
/// in a URL: letters, digits and `-_.` only, so no `/` or `..` gets through.
pub fn part<'a>(what: &str, value: &'a str, max: usize) -> Result<&'a str> {
    let v = value.trim();
    let ok = !v.is_empty()
        && v.len() <= max
        && v != ".."
        && v != "."
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok {
        Ok(v)
    } else {
        Err(Error::Other(format!("{value:?} is not a Locize {what}")))
    }
}

pub fn project_id(v: &str) -> Result<&str> {
    part("project id", v, 64)
}
pub fn version(v: &str) -> Result<&str> {
    part("version", v, 40)
}
pub fn language(v: &str) -> Result<&str> {
    part("language", v, 20)
}
pub fn namespace(v: &str) -> Result<&str> {
    part("namespace", v, 100)
}

impl Locize {
    pub fn new(key: &str) -> Self {
        Self { auth: format!("Bearer {}", key.trim()), client: http_client() }
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let res = req.header("Authorization", &self.auth).header("Accept", "application/json").send().await?;
        let status = res.status();
        let body = res.text().await?;
        if status.is_success() {
            return Ok(serde_json::from_str(&body).unwrap_or_else(|_| json!({})));
        }
        Err(Error::Other(refused(status, &body)))
    }

    /// The project's languages, by code. Connecting asks this first.
    pub async fn languages(&self, project: &str) -> Result<Value> {
        self.send(self.client.get(format!("{API}/languages/{}", project_id(project)?))).await
    }

    /// One namespace in one language, as a flat key → text object.
    pub async fn get(&self, project: &str, version_: &str, lng: &str, ns: &str) -> Result<Map<String, Value>> {
        let url =
            format!("{API}/{}/{}/{}/{}", project_id(project)?, version(version_)?, language(lng)?, namespace(ns)?);
        match self.send(self.client.get(url)).await? {
            Value::Object(m) => Ok(m),
            _ => Ok(Map::new()),
        }
    }

    /// Set keys of one namespace in one language; a new key is created.
    pub async fn update(
        &self,
        project: &str,
        version_: &str,
        lng: &str,
        ns: &str,
        keys: &Map<String, Value>,
    ) -> Result<()> {
        let url = format!(
            "{API}/update/{}/{}/{}/{}",
            project_id(project)?,
            version(version_)?,
            language(lng)?,
            namespace(ns)?
        );
        self.send(self.client.post(url).json(keys)).await.map(|_| ())
    }

    /// Publish a version's translations to the CDN.
    pub async fn publish(&self, project: &str, version_: &str) -> Result<()> {
        let url = format!("{API}/publish/{}/{}", project_id(project)?, version(version_)?);
        self.send(self.client.post(url)).await.map(|_| ())
    }
}

/// What a refusal says to the user: what to do about it, never the key.
fn refused(status: reqwest::StatusCode, body: &str) -> String {
    let detail: String = body.chars().take(300).collect();
    match status.as_u16() {
        401 | 403 => "Locize does not accept the saved API key for this project. \
                      Create one in the project's Settings → API Keys and enter it in Settings → Logs."
            .into(),
        404 => "Locize has no such project, version, language or namespace.".into(),
        429 => "Locize's request limit is reached; try again in a moment.".into(),
        _ => format!("Locize {status}: {detail}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_part_cannot_leave_its_place_in_the_url() {
        assert!(namespace("common").is_ok());
        assert!(language("de-DE").is_ok());
        for bad in ["", "..", "a/b", "a?b", "a b", "x#y"] {
            assert!(namespace(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_refusal_says_what_to_do_and_never_carries_the_key() {
        let e = refused(reqwest::StatusCode::UNAUTHORIZED, "{}");
        assert!(e.contains("API Keys") && !e.contains("Bearer"), "{e}");
    }
}
