//! Connecting with a token the site refuses: one with scopes (SET-17).
//!
//! Atlassian's "API token with scopes" works only through its own address
//! for the site, `https://api.atlassian.com/ex/jira/<cloudId>`. Sent to the
//! site itself it is refused, and Layer used to say only that Jira did not
//! take it. The plain token still works at the site, so that is asked first.

use serde_json::Value;

use super::{Jira, Myself};
use crate::config::JiraConfig;
use crate::error::{Error, Result};
use crate::integrations::http_client;

/// Atlassian's address for every Jira Cloud site, followed by its cloudId.
pub const ATLASSIAN: &str = "https://api.atlassian.com/ex/jira";

/// A client for `cfg` that the token works with, and whose token it is.
/// Sets `cfg.api_url`: none when the site took the token, Atlassian's address
/// for the site when only that did.
pub async fn connect(cfg: &mut JiraConfig, token: &str, atlassian: &str) -> Result<(Jira, Myself)> {
    cfg.api_url = None;
    let site = Jira::new(cfg, token)?;
    let site_said = match site.whoami().await? {
        Ok(me) => return Ok((site, me)),
        Err(said) => said,
    };
    let refused = |more: String| {
        Error::Other(format!(
            "Jira did not accept this email and API token. The site said {site_said}{more}. \
             Check both, or create a new token in Settings → Tickets."
        ))
    };
    // Not a scoped token's site, or not Jira Cloud: what the site said is
    // the answer.
    let Some(cloud_id) = cloud_id(&cfg.base_url).await else {
        return Err(refused(String::new()));
    };
    cfg.api_url = Some(format!("{}/{cloud_id}", atlassian.trim_end_matches('/')));
    let via = Jira::new(cfg, token)?;
    match via.whoami().await? {
        Ok(me) => Ok((via, me)),
        Err(said) => {
            cfg.api_url = None;
            Err(refused(format!("; through Atlassian's API, {said}")))
        }
    }
}

/// The site's cloudId, which it gives anyone who asks: no token goes with
/// the question. Only an id that cannot leave its path segment is taken.
async fn cloud_id(site: &str) -> Option<String> {
    let url = format!("{}/_edge/tenant_info", site.trim_end_matches('/'));
    let res = http_client().get(url).header("Accept", "application/json").send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let v: Value = res.json().await.ok()?;
    let id = v.get("cloudId")?.as_str()?.trim();
    (!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use base64::Engine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// One request as the mock saw it: its path and Authorization header.
    #[derive(Debug, Clone)]
    struct Seen {
        path: String,
        auth: Option<String>,
    }

    type Answer = fn(&str, Option<&str>) -> (u16, &'static str, String);

    /// A server answering each request with `answer(path, auth)`: status, extra
    /// header lines and body. Returns its address and what it was asked.
    async fn server(answer: Answer) -> (String, Arc<Mutex<Vec<Seen>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let auth = req
                    .lines()
                    .find_map(|l| l.strip_prefix("authorization: ").or_else(|| l.strip_prefix("Authorization: ")))
                    .map(str::to_string);
                log.lock().unwrap().push(Seen { path: path.clone(), auth: auth.clone() });
                let (status, head, body) = answer(&path, auth.as_deref());
                let reply = format!(
                    "HTTP/1.1 {status} X\r\n{head}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            }
        });
        (format!("http://{addr}"), seen)
    }

    fn basic(token: &str) -> String {
        format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("dev@acme.test:{token}")))
    }

    fn acme(base_url: &str) -> JiraConfig {
        JiraConfig { base_url: base_url.into(), email: "dev@acme.test".into(), ..Default::default() }
    }

    const ME: &str = r#"{"displayName":"Dev Acme"}"#;
    const ONE_ISSUE: &str = r#"{"issues":[{"key":"ACME-7","fields":{"summary":"Fix it"}}],"isLast":true}"#;
    const CLOUD: &str = "0b5c1f0e-acme-4d2a-9e1b-000000000001";

    /// A site that takes only the plain token, and gives its cloudId.
    fn site(path: &str, auth: Option<&str>) -> (u16, &'static str, String) {
        if path == "/_edge/tenant_info" {
            return (200, "", format!(r#"{{"cloudId":"{CLOUD}"}}"#));
        }
        if auth == Some(basic("plain").as_str()) {
            return (200, "X-Seraph-LoginReason: OK\r\n", ME.into());
        }
        (401, "X-Seraph-LoginReason: AUTHENTICATED_FAILED\r\n", String::new())
    }

    /// Atlassian's address, which takes only the scoped token, for this site.
    fn atlassian(path: &str, auth: Option<&str>) -> (u16, &'static str, String) {
        let Some(rest) = path.strip_prefix(&format!("/ex/jira/{CLOUD}")) else {
            return (404, "", String::new());
        };
        if auth != Some(basic("scoped").as_str()) {
            return (401, "", r#"{"code":401,"message":"Unauthorized; scope does not match"}"#.into());
        }
        if rest.starts_with("/rest/api/3/search") {
            return (200, "", ONE_ISSUE.into());
        }
        (200, "", ME.into())
    }

    #[tokio::test]
    async fn a_plain_token_connects_at_the_site_and_never_leaves_it() {
        let (url, _) = server(site).await;
        let (gw, gw_seen) = server(atlassian).await;
        let mut cfg = acme(&url);
        cfg.api_url = Some("https://left.over.example".into());

        let (_, me) = connect(&mut cfg, "plain", &format!("{gw}/ex/jira")).await.unwrap();

        assert_eq!(me.display_name, "Dev Acme");
        assert_eq!(cfg.api_url, None, "a connect starts over at the site");
        assert!(gw_seen.lock().unwrap().is_empty(), "the token went to Atlassian's address unasked");
    }

    #[tokio::test]
    async fn a_scoped_token_connects_through_atlassian_s_address_for_the_site() {
        let (url, site_seen) = server(site).await;
        let (gw, _) = server(atlassian).await;
        let mut cfg = acme(&url);

        let (_, me) = connect(&mut cfg, "scoped", &format!("{gw}/ex/jira")).await.unwrap();

        assert_eq!(me.display_name, "Dev Acme");
        assert_eq!(cfg.api_url.as_deref(), Some(format!("{gw}/ex/jira/{CLOUD}").as_str()));
        let asked = site_seen.lock().unwrap().clone();
        let tenant = asked.iter().find(|s| s.path == "/_edge/tenant_info").cloned();
        assert!(tenant.is_some_and(|t| t.auth.is_none()), "the cloudId is asked without the token: {asked:?}");

        // What was found is what every later call uses; links stay on the site.
        let page = Jira::new(&cfg, "scoped").unwrap().search("assignee = currentUser()", 50).await.unwrap();
        assert_eq!(page.issues.len(), 1);
        assert_eq!(page.issues[0].url, format!("{url}/browse/ACME-7"));
    }

    #[tokio::test]
    async fn a_token_neither_address_takes_says_what_each_said() {
        let (url, _) = server(site).await;
        let (gw, _) = server(atlassian).await;
        let mut cfg = acme(&url);

        let err = connect(&mut cfg, "wrong", &format!("{gw}/ex/jira")).await.err().map(|e| e.to_string());

        let err = err.unwrap_or_default();
        assert!(err.contains("401"), "{err}");
        assert!(err.contains("scope does not match"), "{err}");
        assert_eq!(cfg.api_url, None);
    }

    #[tokio::test]
    async fn a_cloud_id_that_could_leave_its_path_is_not_used() {
        fn crooked(path: &str, _: Option<&str>) -> (u16, &'static str, String) {
            match path {
                "/_edge/tenant_info" => (200, "", r#"{"cloudId":"../../evil"}"#.into()),
                _ => (401, "", String::new()),
            }
        }
        let (url, _) = server(crooked).await;
        let (gw, gw_seen) = server(atlassian).await;

        let res = connect(&mut acme(&url), "scoped", &format!("{gw}/ex/jira")).await;

        assert!(res.is_err());
        assert!(gw_seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_scoped_token_atlassian_no_longer_takes_is_an_error_not_an_empty_queue() {
        fn expired(_: &str, _: Option<&str>) -> (u16, &'static str, String) {
            (401, "", r#"{"code":401,"message":"Unauthorized"}"#.into())
        }
        let (gw, _) = server(expired).await;
        let mut cfg = acme("https://acme.atlassian.example");
        cfg.api_url = Some(format!("{gw}/ex/jira/{CLOUD}"));

        let err = Jira::new(&cfg, "scoped").unwrap().search("assignee = currentUser()", 50).await.err();

        let err = err.map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("API token"), "{err}");
    }

    #[tokio::test]
    async fn an_api_address_over_plain_http_is_refused_like_the_site() {
        let mut cfg = acme("https://acme.atlassian.example");
        cfg.api_url = Some("http://api.atlassian.example/ex/jira/x".into());
        assert!(Jira::new(&cfg, "scoped").is_err());
    }
}
