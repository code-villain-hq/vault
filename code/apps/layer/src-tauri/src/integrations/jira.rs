//! Jira Cloud REST v3. Auth is Basic <email:api-token>; the token lives in the
//! keychain. Descriptions arrive as ADF, so they get flattened for agent prompts.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{http_client, str_at};

pub mod detail;
mod flow;
pub mod gateway;
mod order;
pub mod people;
use crate::config::JiraConfig;
use crate::error::{Error, Result};
use crate::tickets::{AllowedValue, RequiredField, Ticket, TicketPage, TicketType};
pub use flow::ProjectStatus;
pub use order::Order;

pub struct Jira {
    /// The site: what a person opens, and what links to tickets point at.
    base_url: String,
    /// Where the API is asked: the site, or Atlassian's address for it when
    /// the token has scopes (SET-17).
    api_url: String,
    auth: String,
    client: reqwest::Client,
    /// This site's Epic Link field, when it has one. Ids are allocated per
    /// site, so the same field is a different number on every Jira — it has to
    /// be discovered rather than written down.
    epic_field: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transition {
    pub id: String,
    pub name: String,
    pub to_status: String,
    pub to_id: String,
    /// The category the target status sits in: "new", "indeterminate" or
    /// "done". Status *names* differ between sites and workflows; the three
    /// categories are Jira's own and mean the same everywhere, which is what
    /// makes it safe to pick a transition without being told which one.
    pub to_category: String,
}

#[derive(Debug, Deserialize)]
pub struct Myself {
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "accountId", default)]
    pub account_id: String,
}

const ICON_MAX: usize = 256 * 1024;

fn public_icon_client() -> Option<reqwest::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            code_villain_net::client(code_villain_net::Reach::Public)
                .timeout(std::time::Duration::from_secs(30))
                .connect_timeout(std::time::Duration::from_secs(10))
                .user_agent("villain-layer")
                .build()
                .ok()
        })
        .clone()
}

/// The body, or None once it passes `max` bytes (the rest is not read).
async fn read_capped(res: &mut reqwest::Response, max: usize) -> Option<Vec<u8>> {
    if res.content_length().is_some_and(|n| n > max as u64) {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if body.len() + chunk.len() > max {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

impl Jira {
    pub fn new(cfg: &JiraConfig, token: &str) -> Result<Self> {
        super::require_https(&cfg.base_url, "The Jira site")?;
        let base_url = cfg.base_url.trim_end_matches('/').to_string();
        let api_url = match cfg.api_url.as_deref().map(|u| u.trim_end_matches('/')) {
            Some(u) if !u.is_empty() => {
                super::require_https(u, "Jira's API address")?;
                u.to_string()
            }
            _ => base_url.clone(),
        };
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", cfg.email, token));
        Ok(Self {
            base_url,
            api_url,
            auth: format!("Basic {auth}"),
            client: http_client(),
            epic_field: cfg.epic_field.clone(),
        })
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.api_url))
            .header("Authorization", &self.auth)
            .header("Accept", "application/json")
    }

    async fn json(&self, rb: reqwest::RequestBuilder) -> Result<Value> {
        let res = rb.send().await?;
        // A token Jira no longer accepts (expired, revoked) is not refused:
        // the request is served as an anonymous visitor's. Searches came back
        // empty with a 200 ("No issues matched your JQL"), a ticket that
        // exists was a 404, and only /myself said 401. This header is the
        // one sign that the credentials were seen and rejected.
        if seraph_refused(res.headers()) {
            return Err(token_refused(""));
        }
        let status = res.status();
        let body = res.text().await?;
        // Atlassian's own address serves nobody anonymously: a token it no
        // longer takes is a 401, and so is one without the scope a call needs.
        if status == reqwest::StatusCode::UNAUTHORIZED && self.api_url != self.base_url {
            return Err(token_refused(&body));
        }
        if !status.is_success() {
            return Err(super::failed_error("Jira", status, &body, trim));
        }
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&body)?)
    }

    /// Who the token belongs to, or what this address said when it refused
    /// the token: 401, 403, or Jira's login header saying it failed. Only on
    /// connect, to tell a token for another address from a broken site.
    async fn whoami(&self) -> Result<std::result::Result<Myself, String>> {
        let res = self.req(reqwest::Method::GET, "/rest/api/3/myself").send().await?;
        let status = res.status();
        let refused = seraph_refused(res.headers())
            || matches!(status, reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN);
        let body = res.text().await?;
        if refused {
            let said = trim(body.trim());
            return Ok(Err(if said.is_empty() { status.to_string() } else { format!("{status}: {said}") }));
        }
        if !status.is_success() {
            return Err(Error::Other(super::failed("Jira", status, &body, trim)));
        }
        Ok(Ok(serde_json::from_str(&body)?))
    }

    /// Who the token belongs to, as tickets name their assignee.
    pub async fn me(&self) -> Result<Myself> {
        self.whoami().await?.map_err(|said| Error::Other(format!("Jira refused the token: {said}")))
    }

    /// Give a ticket to this account (ROUT-14).
    pub async fn assign_to(&self, key: &str, account_id: &str) -> Result<()> {
        let body = json!({ "accountId": account_id });
        self.json(self.req(reqwest::Method::PUT, &format!("/rest/api/3/issue/{}/assignee", segment(key)?)).json(&body))
            .await?;
        Ok(())
    }

    /// Every issue type this site defines, with its icon inlined.
    pub async fn issue_types(&self) -> Result<Vec<TicketType>> {
        let v = self.json(self.req(reqwest::Method::GET, "/rest/api/3/issuetype")).await?;
        let raw = v.as_array().cloned().unwrap_or_default();

        let mut out: Vec<TicketType> = Vec::new();
        let mut icons: Vec<String> = Vec::new();
        for t in raw {
            let name = str_at(&t, "name");
            // A site repeats a type per project scheme; one entry each is enough.
            if name.is_empty() || out.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) {
                continue;
            }
            icons.push(str_at(&t, "iconUrl"));
            out.push(TicketType {
                id: str_at(&t, "id"),
                subtask: t.get("subtask").and_then(|b| b.as_bool()).unwrap_or(false),
                hierarchy_level: t.get("hierarchyLevel").and_then(|h| h.as_i64()).unwrap_or(0) as i32,
                icon: None,
                name,
            });
        }
        // Together, not in turn: a site with thirty types was thirty round
        // trips before the Tickets view could draw its first badge.
        let fetched = futures_util::future::join_all(icons.iter().map(|url| self.fetch_icon(url))).await;
        for (t, icon) in out.iter_mut().zip(fetched) {
            t.icon = icon;
        }
        Ok(out)
    }

    /// Best-effort: a missing icon degrades to a generated badge, it is never
    /// worth failing the whole list over.
    async fn fetch_icon(&self, url: &str) -> Option<String> {
        if url.is_empty() {
            return None;
        }
        // Credentials go only to this site. An icon URL is whatever the
        // site says, and on some that is a CDN or another host entirely.
        let icon = reqwest::Url::parse(url).ok();
        let own = icon
            .as_ref()
            .zip(reqwest::Url::parse(&self.base_url).ok())
            .is_some_and(|(icon, site)| icon.origin() == site.origin());
        // A token with scopes is refused at the site, so the site's own REST
        // icons are asked of the address that takes it (SET-17).
        let url = match icon.filter(|i| own && self.api_url != self.base_url && i.path().starts_with("/rest/")) {
            Some(i) => {
                format!("{}{}{}", self.api_url, i.path(), i.query().map(|q| format!("?{q}")).unwrap_or_default())
            }
            None => url.to_string(),
        };
        // An icon of another host is whatever the site says: a loopback or
        // intranet address too. Those go through a client that reaches public
        // addresses only (checked on the resolved address and every redirect).
        let client = if own {
            self.client.clone()
        } else {
            code_villain_net::public(&reqwest::Url::parse(&url).ok()?).then_some(())?;
            public_icon_client()?
        };
        let mut req = client.get(&url);
        if own {
            req = req.header("Authorization", &self.auth);
        }
        let mut res = req.send().await.ok()?;
        if !res.status().is_success() {
            return None;
        }

        let mime = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/png")
            .split(';')
            .next()
            .unwrap_or("image/png")
            .to_string();

        // Read only up to the cap: `bytes()` took the whole body first, so a
        // site could send gigabytes as an "icon".
        let bytes = read_capped(&mut res, ICON_MAX).await?;
        if bytes.is_empty() {
            return None;
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Some(format!("data:{mime};base64,{b64}"))
    }

    /// Issues matching `jql`, following Jira's paging up to `max`.
    ///
    /// Jira returns a page at a time whatever is asked for, so a single request
    /// quietly truncates: a queue of seventy issues came back as fifty, with
    /// nothing to say twenty were missing. `TicketPage::more` says whether
    /// Jira still had results when the cap was reached, so a caller can tell the
    /// difference between "that is all of it" and "that is all you asked for".
    pub async fn search(&self, jql: &str, max: u32) -> Result<TicketPage> {
        let mut fields = json!([
            "summary",
            "description",
            "status",
            "issuetype",
            "priority",
            "assignee",
            "labels",
            "components",
            "parent",
            "created",
            "updated",
        ]);
        // Asked for only when this site has one; its id differs per site.
        if let Some(field) = &self.epic_field {
            if let Some(list) = fields.as_array_mut() {
                list.push(json!(field));
            }
        }

        let mut issues: Vec<Ticket> = Vec::new();
        let mut token: Option<String> = None;
        let mut more = false;

        while issues.len() < max as usize {
            let want = (max as usize - issues.len()).min(100);
            let mut body = json!({ "jql": jql, "maxResults": want, "fields": fields });
            if let Some(t) = &token {
                body["nextPageToken"] = json!(t);
            }

            // The modern endpoint; older Jira instances still serve /search,
            // which has no page token — so those stop after one page, as before.
            // Only a missing endpoint falls back: a bad JQL or a rejected token
            // retried against the old endpoint would come back as *its* error,
            // hiding the one that says what is actually wrong.
            let v = match self.json(self.req(reqwest::Method::POST, "/rest/api/3/search/jql").json(&body)).await {
                Ok(v) => v,
                Err(Error::Other(msg)) if msg.starts_with("Jira 404") => {
                    self.json(self.req(reqwest::Method::POST, "/rest/api/3/search").json(&body)).await?
                }
                Err(e) => return Err(e),
            };

            let page = v.get("issues").and_then(|i| i.as_array()).cloned().unwrap_or_default();
            // A token with an empty page would otherwise loop for ever.
            if page.is_empty() {
                break;
            }
            issues.extend(page.iter().map(|i| self.to_issue(i)));

            token = v.get("nextPageToken").and_then(|t| t.as_str()).map(str::to_string);
            if token.is_none() {
                break;
            }
            more = true;
        }

        // Only truthfully "more" if we stopped at the cap with a page to spare.
        Ok(TicketPage { more: more && token.is_some() && issues.len() >= max as usize, issues })
    }

    pub async fn issue(&self, key: &str) -> Result<Ticket> {
        let v = self.json(self.req(reqwest::Method::GET, &format!("/rest/api/3/issue/{}", segment(key)?))).await?;
        Ok(self.to_issue(&v))
    }

    pub async fn transitions(&self, key: &str) -> Result<Vec<Transition>> {
        let v = self
            .json(self.req(reqwest::Method::GET, &format!("/rest/api/3/issue/{}/transitions", segment(key)?)))
            .await?;

        Ok(v.get("transitions")
            .and_then(|t| t.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|t| Transition {
                        id: str_at(t, "id"),
                        name: str_at(t, "name"),
                        to_status: t.pointer("/to/name").and_then(|s| s.as_str()).unwrap_or_default().to_string(),
                        to_id: str_at(t.get("to").unwrap_or(&Value::Null), "id"),
                        to_category: t
                            .pointer("/to/statusCategory/key")
                            .and_then(|s| s.as_str())
                            .unwrap_or_default()
                            .to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn transition(&self, key: &str, transition_id: &str) -> Result<()> {
        self.json(
            self.req(reqwest::Method::POST, &format!("/rest/api/3/issue/{}/transitions", segment(key)?))
                .json(&json!({ "transition": { "id": transition_id } })),
        )
        .await?;
        Ok(())
    }

    /// Create an issue. `description` is plain text; Jira wants ADF, so it is
    /// wrapped into one paragraph per line.
    pub async fn create_issue(
        &self,
        project_key: &str,
        summary: &str,
        description: &str,
        issue_type: &str,
        parent_key: Option<&str>,
        extra: &Value,
    ) -> Result<String> {
        let mut fields = json!({
            "project": { "key": project_key },
            "summary": summary,
            "issuetype": { "name": issue_type },
            "description": text_to_adf(description),
        });
        if let Some(parent) = parent_key.filter(|p| !p.is_empty()) {
            fields["parent"] = json!({ "key": parent });
        }
        // Whatever else this project demands. Shaped by the caller from the
        // metadata Jira itself reported, so nothing about any one site's
        // required fields is written down here.
        if let (Some(extra), Some(into)) = (extra.as_object(), fields.as_object_mut()) {
            for (k, v) in extra {
                into.insert(k.clone(), v.clone());
            }
        }

        let v =
            self.json(self.req(reqwest::Method::POST, "/rest/api/3/issue").json(&json!({ "fields": fields }))).await?;
        Ok(str_at(&v, "key"))
    }

    /// Put an existing issue under `parent`, an epic (EPIC-7).
    pub async fn set_parent(&self, key: &str, parent: &str) -> Result<()> {
        self.json(
            self.req(reqwest::Method::PUT, &format!("/rest/api/3/issue/{}", segment(key)?))
                .json(&json!({ "fields": { "parent": { "key": parent } } })),
        )
        .await?;
        Ok(())
    }

    /// The tickets under `parent`, oldest first (EPIC-14). Cloud puts an
    /// epic's on `parent`; a site that still has the Epic Link field is asked
    /// by it too, and one that refuses that query still has the first.
    pub async fn children(&self, parent: &str, max: u32) -> Result<TicketPage> {
        let mut page = self.search(&children_jql(parent, None)?, max).await?;
        let Some(field) = self.epic_field.as_deref() else { return Ok(page) };
        let Ok(linked) = self.search(&children_jql(parent, Some(field))?, max).await else { return Ok(page) };
        for issue in linked.issues {
            if !page.issues.iter().any(|i| i.key == issue.key) {
                page.issues.push(issue);
            }
        }
        page.issues.sort_by(|a, b| a.created.cmp(&b.created));
        page.more |= linked.more;
        Ok(page)
    }

    /// The id this site uses for the Epic Link field, if it still has one.
    ///
    /// Matched on the field's `schema.custom`, which is the same string on
    /// every Jira; the numeric id after `customfield_` is not.
    ///
    /// `Ok(None)` is an answer — the site has no such field — and an error is
    /// not, so the two can be remembered differently.
    pub async fn epic_link_field(&self) -> Result<Option<String>> {
        const EPIC_LINK: &str = "com.pyxis.greenhopper.jira:gh-epic-link";
        let v = self.json(self.req(reqwest::Method::GET, "/rest/api/3/field")).await?;
        Ok(v.as_array().and_then(|fields| {
            fields.iter().find_map(|f| {
                (f.pointer("/schema/custom").and_then(|c| c.as_str()) == Some(EPIC_LINK))
                    .then(|| str_at(f, "id"))
                    .filter(|id| !id.is_empty())
            })
        }))
    }

    /// What this project demands before it will create an issue of this type.
    ///
    /// Asked of Jira rather than assumed: one project makes components
    /// mandatory, another a custom field, most neither. The only way to build a
    /// form that works on every site is to be told what the form is.
    pub async fn create_fields(&self, project_key: &str, issue_type_id: &str) -> Result<Vec<RequiredField>> {
        // Paged, fifty to a page by default. Reading the first page alone
        // lost whatever came after it — and a required field past the
        // fiftieth never reached the form, so creating failed with "X is
        // required" for a field nobody had been asked about.
        let path =
            format!("/rest/api/3/issue/createmeta/{}/issuetypes/{}", segment(project_key)?, segment(issue_type_id)?);
        let mut fields: Vec<Value> = Vec::new();
        for _ in 0..20 {
            let at = fields.len().to_string();
            let v = self
                .json(self.req(reqwest::Method::GET, &path).query(&[("startAt", at.as_str()), ("maxResults", "100")]))
                .await?;
            let page = v.get("fields").and_then(|f| f.as_array()).cloned().unwrap_or_default();
            let total = v.get("total").and_then(Value::as_u64);
            let got = page.len();
            fields.extend(page);
            let done = match total {
                Some(total) => fields.len() as u64 >= total,
                None => true,
            };
            if got == 0 || done {
                break;
            }
        }

        Ok(fields
            .iter()
            .map(|f| RequiredField {
                id: str_at(f, "fieldId"),
                name: str_at(f, "name"),
                required: f.get("required").and_then(Value::as_bool).unwrap_or(false),
                kind: f.pointer("/schema/type").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
                allowed: f
                    .get("allowedValues")
                    .and_then(|a| a.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|v| AllowedValue {
                                id: str_at(v, "id"),
                                // Components use `name`, many custom fields use
                                // `value`, versions use `name` too.
                                name: match v.get("name").and_then(Value::as_str) {
                                    Some(n) => n.to_string(),
                                    None => str_at(v, "value"),
                                },
                            })
                            .filter(|v| !v.id.is_empty())
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect())
    }

    /// The issue types one project offers, as (id, name).
    pub async fn project_issue_types(&self, project_key: &str) -> Result<Vec<(String, String)>> {
        let v = self
            .json(
                self.req(
                    reqwest::Method::GET,
                    &format!("/rest/api/3/issue/createmeta/{}/issuetypes", segment(project_key)?),
                )
                .query(&[("maxResults", "200")]),
            )
            .await?;
        Ok(v.get("issueTypes")
            .and_then(|t| t.as_array())
            .map(|a| a.iter().map(|t| (str_at(t, "id"), str_at(t, "name"))).collect())
            .unwrap_or_default())
    }

    /// Move an issue into whatever this workflow calls "in progress".
    ///
    /// Picked by status category rather than by name: "In Progress", "Doing",
    /// "In Bearbeitung" and whatever else a team has called it all share the
    /// `indeterminate` category, so nothing here has to be told about a
    /// particular Jira.
    ///
    /// Returns the status it moved to, or None when there was nothing to do —
    /// already in progress, or no transition offered.
    pub async fn start_progress(&self, key: &str) -> Result<Option<String>> {
        let issue = self.issue(key).await?;
        if issue.status_category == "indeterminate" {
            return Ok(None);
        }

        let available = self.transitions(key).await?;
        let Some(wanted) = available.iter().find(|t| t.to_category == "indeterminate") else {
            return Ok(None);
        };
        self.transition(key, &wanted.id).await?;
        Ok(Some(wanted.to_status.clone()))
    }

    pub async fn comment(&self, key: &str, text: &str) -> Result<()> {
        // A paragraph per line. One text node holding newlines is not
        // something ADF breaks on, so a list of PR links, or an agent's
        // multi-line note, arrived as one run-on line.
        let body = json!({ "body": text_to_adf(text) });
        self.json(self.req(reqwest::Method::POST, &format!("/rest/api/3/issue/{}/comment", segment(key)?)).json(&body))
            .await?;
        Ok(())
    }

    fn to_issue(&self, v: &Value) -> Ticket {
        let f = v.get("fields").cloned().unwrap_or(Value::Null);
        let key = str_at(v, "key");
        Ticket {
            url: format!("{}/browse/{}", self.base_url, key),
            key,
            summary: str_at(&f, "summary"),
            description: adf_to_text(f.get("description")),
            status: f.pointer("/status/name").and_then(|s| s.as_str()).unwrap_or_default().to_string(),
            status_id: str_at(f.get("status").unwrap_or(&Value::Null), "id"),
            status_category: f
                .pointer("/status/statusCategory/key")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string(),
            issue_type: f.pointer("/issuetype/name").and_then(|s| s.as_str()).unwrap_or_default().to_string(),
            priority: f.pointer("/priority/name").and_then(|s| s.as_str()).map(str::to_string),
            assignee: f.pointer("/assignee/displayName").and_then(|s| s.as_str()).map(str::to_string),
            labels: f
                .get("labels")
                .and_then(|l| l.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            components: f
                .get("components")
                .and_then(|c| c.as_array())
                .map(|a| a.iter().filter_map(|c| c.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect())
                .unwrap_or_default(),
            epic_key: epic_key(&f, self.epic_field.as_deref()),
            epic_summary: f.pointer("/parent/fields/summary").and_then(|s| s.as_str()).map(str::to_string),
            created: f.get("created").and_then(|s| s.as_str()).and_then(jira_time),
            updated: f.get("updated").and_then(|s| s.as_str()).and_then(jira_time),
        }
    }
}

/// Jira Cloud unified epics onto `parent`, but older company-managed projects
/// still carry the Epic Link in a custom field named per site.
fn epic_key(fields: &Value, epic_field: Option<&str>) -> Option<String> {
    if let Some(key) = fields.pointer("/parent/key").and_then(|k| k.as_str()) {
        return Some(key.to_string());
    }
    fields.get(epic_field?).and_then(|v| v.as_str()).filter(|s| s.contains('-')).map(str::to_string)
}

/// Plain text as a minimal ADF document: one paragraph per non-empty line.
pub fn text_to_adf(text: &str) -> Value {
    let content: Vec<Value> = text
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                json!({ "type": "paragraph", "content": [] })
            } else {
                json!({
                    "type": "paragraph",
                    "content": [{ "type": "text", "text": line }]
                })
            }
        })
        .collect();

    json!({ "type": "doc", "version": 1, "content": content })
}

/// Jira's `2026-09-12T10:22:31.000+0200` as RFC 3339. The webview's
/// `Date.parse` is WebKit's, which reads an offset without its colon as no
/// date at all.
fn jira_time(s: &str) -> Option<String> {
    code_villain_time::jiff::Timestamp::strptime("%Y-%m-%dT%H:%M:%S%.f%z", s)
        .map(code_villain_time::Timestamp::from)
        .or_else(|_| s.parse::<code_villain_time::Timestamp>())
        .ok()
        .map(|t| t.to_string())
}

/// Jira's sign that it saw the credentials and rejected them. Without it, a
/// token the site no longer accepts is served as an anonymous visitor.
fn seraph_refused(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get("x-seraph-loginreason")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("FAILED") || v.contains("DENIED"))
}

/// SET-4's error, with what Jira said when it said anything.
fn token_refused(said: &str) -> Error {
    let said = trim(said.trim());
    let said = if said.is_empty() { String::new() } else { format!(" Jira said: {said}") };
    Error::Other(format!(
        "Jira no longer accepts the saved API token (it may have expired, been revoked, or lack a scope this needs). \
         Create a new one and enter it in Settings → Tickets.{said}"
    ))
}

fn trim(s: &str) -> String {
    s.chars().take(400).collect()
}

/// Walk an Atlassian Document Format tree into readable plain text. Good enough
/// to hand an agent as context; not a faithful renderer.
pub fn adf_to_text(node: Option<&Value>) -> String {
    let Some(node) = node else {
        return String::new();
    };
    // Some endpoints return a plain string description.
    if let Some(s) = node.as_str() {
        return s.to_string();
    }

    let mut out = String::new();
    walk(node, &mut out);
    out.trim().to_string()
}

fn walk(node: &Value, out: &mut String) {
    match node.get("type").and_then(|t| t.as_str()) {
        Some("text") => {
            if let Some(t) = node.get("text").and_then(|t| t.as_str()) {
                out.push_str(t);
            }
        }
        Some("hardBreak") => out.push('\n'),
        Some("paragraph") | Some("heading") => {
            children(node, out);
            out.push_str("\n\n");
        }
        Some("listItem") => {
            out.push_str("- ");
            children(node, out);
        }
        Some("codeBlock") => {
            out.push_str("```\n");
            children(node, out);
            out.push_str("\n```\n\n");
        }
        Some("rule") => out.push_str("\n---\n"),
        Some("inlineCard") => {
            if let Some(url) = node.pointer("/attrs/url").and_then(|u| u.as_str()) {
                out.push_str(url);
            }
        }
        _ => children(node, out),
    }
}

fn children(node: &Value, out: &mut String) {
    if let Some(arr) = node.get("content").and_then(|c| c.as_array()) {
        for child in arr {
            walk(child, out);
        }
    }
}

/// A key or id as one segment of a REST path.
///
/// Keys reach here from agents through the MCP server, and one reading a
/// poisoned ticket could be steered into passing `../../…`: an authenticated
/// GET anywhere on the site. Keys, ids and project keys are all letters,
/// digits, `-` and `_`.
fn segment(raw: &str) -> Result<&str> {
    let raw = raw.trim();
    if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(Error::Other(format!("{raw:?} is not a Jira key")));
    }
    Ok(raw)
}

/// The JQL used when the user has not written their own.
pub fn default_jql(project_key: Option<&str>) -> String {
    let scope = project_key
        // Quoted: a key that is a JQL word — IT, DO, IF — failed the whole
        // queue with "'it' is a reserved JQL word".
        .map(|k| format!("project = {} AND ", jql_string(k)))
        .unwrap_or_default();
    format!("{scope}assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC")
}

/// A routine's tickets (ROUT-13): in `project`, with `label`, not done, and
/// nobody's or yours, oldest first.
pub fn labelled_jql(project: &str, label: &str) -> String {
    format!(
        "project = {} AND labels = {} AND statusCategory != Done \
         AND (assignee IS EMPTY OR assignee = currentUser()) ORDER BY created ASC",
        jql_string(project),
        jql_string(label)
    )
}

/// Quote a value as a JQL string literal.
///
/// Search text comes from a text box, and a stray quote would otherwise end
/// the literal and let the rest of what was typed be read as query syntax.
pub(crate) fn jql_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for c in raw.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether something reads as an issue key rather than words to search for.
pub(crate) fn looks_like_a_key(text: &str) -> bool {
    let Some((project, number)) = text.split_once('-') else {
        return false;
    };
    !project.is_empty()
        && project.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && project.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// The key a bare number stands for in the configured project (TKT-12).
///
/// Jira's text search does not look at keys, so "4826" alone found nothing
/// while "ACME-4826" found the ticket.
pub(crate) fn number_as_key(project_key: Option<&str>, text: &str) -> Option<String> {
    let project = project_key.map(str::trim).filter(|k| !k.is_empty())?;
    let number = text.trim();
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let key = format!("{}-{number}", project.to_ascii_uppercase());
    looks_like_a_key(&key).then_some(key)
}

/// Who a browse query is looking at, beyond your own queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// Nobody has picked it up.
    Unassigned,
    /// Anyone but you, including nobody.
    NotMine,
    /// Everyone, yourself included.
    Anyone,
}

impl Whose {
    pub fn parse(s: &str) -> Self {
        match s {
            "unassigned" => Whose::Unassigned,
            "anyone" => Whose::Anyone,
            _ => Whose::NotMine,
        }
    }

    fn clause(self) -> Option<&'static str> {
        match self {
            Whose::Unassigned => Some("assignee IS EMPTY"),
            // `assignee != currentUser()` alone drops unassigned issues, which
            // are the ones most worth finding.
            Whose::NotMine => Some("(assignee IS EMPTY OR assignee != currentUser())"),
            Whose::Anyone => None,
        }
    }
}

/// JQL for looking past your own queue.
///
/// An issue key is matched exactly — typing one is asking for that ticket, and
/// a full-text search for it often finds everything that merely mentions it.
pub fn browse_jql(
    project_key: Option<&str>,
    text: Option<&str>,
    whose: Whose,
    include_done: bool,
    types: &[String],
    order: Order,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(key) = project_key.map(str::trim).filter(|k| !k.is_empty()) {
        parts.push(format!("project = {}", jql_string(key)));
    }
    if let Some(clause) = whose.clause() {
        parts.push(clause.to_string());
    }
    if !include_done {
        parts.push("statusCategory != Done".into());
    }
    // Names, not ids: they are what the site reported and what the user picked.
    let types: Vec<String> = types.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).map(jql_string).collect();
    if !types.is_empty() {
        parts.push(format!("issuetype IN ({})", types.join(", ")));
    }
    if let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) {
        parts.push(if looks_like_a_key(text) {
            format!("key = {}", jql_string(text))
        } else {
            format!("text ~ {}", jql_string(text))
        });
    }

    let order = order.clause();
    if parts.is_empty() {
        return order.into();
    }
    format!("{} {order}", parts.join(" AND "))
}

/// JQL for exactly these tickets, or none when no key is one. The keys come
/// from branch names and PR titles other people wrote, so only a key's shape
/// reaches the query.
pub fn keys_jql(keys: &[String]) -> Option<String> {
    let mut keys: Vec<&str> = keys.iter().map(|k| k.trim()).filter(|k| looks_like_a_key(k)).collect();
    keys.sort_unstable();
    keys.dedup();
    (!keys.is_empty()).then(|| format!("key IN ({})", keys.join(", ")))
}

/// JQL for the tickets under `parent`: by `parent`, or by this site's Epic
/// Link field (`customfield_10014`). The key comes from a task, so only its
/// shape reaches the query.
pub fn children_jql(parent: &str, epic_field: Option<&str>) -> Result<String> {
    let parent = parent.trim();
    if !looks_like_a_key(parent) {
        return Err(Error::Other(format!("{parent} is not a Jira key")));
    }
    let by = match epic_field {
        Some(field) => {
            let id =
                field.strip_prefix("customfield_").filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            format!("cf[{}]", id.ok_or_else(|| Error::Other(format!("{field} is not a custom field")))?)
        }
        None => "parent".into(),
    };
    Ok(format!("{by} = {parent} ORDER BY created ASC"))
}

#[cfg(test)]
mod browse_tests {
    use super::*;

    #[test]
    fn an_epics_tickets_are_asked_for_by_its_key_alone() {
        assert_eq!(children_jql(" ACME-264 ", None).unwrap(), "parent = ACME-264 ORDER BY created ASC");
        assert_eq!(
            children_jql("ACME-264", Some("customfield_10014")).unwrap(),
            "cf[10014] = ACME-264 ORDER BY created ASC"
        );
        assert!(children_jql("ACME-1 OR project = X", None).is_err());
        assert!(children_jql("ACME-1", Some("customfield_1] OR x")).is_err());
    }

    #[test]
    fn a_ticket_s_date_reaches_the_webview_in_a_form_it_can_read() {
        assert_eq!(jira_time("2026-09-12T10:22:31.000+0200").as_deref(), Some("2026-09-12T08:22:31Z"));
        assert_eq!(jira_time("2026-09-12T08:22:31Z").as_deref(), Some("2026-09-12T08:22:31Z"));
        assert_eq!(jira_time("last Tuesday"), None);
    }

    #[test]
    fn only_a_key_goes_into_a_path() {
        assert_eq!(segment(" ACME-12 ").unwrap(), "ACME-12");
        assert_eq!(segment("10042").unwrap(), "10042");
        assert!(segment("../../rest/api/3/myself").is_err());
        assert!(segment("ACME-1?expand=x").is_err());
        assert!(segment("").is_err());
    }

    #[test]
    fn a_key_is_looked_up_rather_than_searched_for() {
        assert!(looks_like_a_key("ACME-21042"));
        assert!(looks_like_a_key("AB1-7"));
        assert!(!looks_like_a_key("acme-21042"), "lower case is prose, not a key");
        assert!(!looks_like_a_key("ACME-"));
        assert!(!looks_like_a_key("-21042"));
        assert!(!looks_like_a_key("rounding error"));
        assert!(!looks_like_a_key("ACME-21042-fix"));

        assert!(
            browse_jql(None, Some("ACME-9"), Whose::Anyone, false, &[], Order::Updated).contains(r#"key = "ACME-9""#)
        );
        assert!(browse_jql(None, Some("rounding"), Whose::Anyone, false, &[], Order::Updated)
            .contains("text ~ \"rounding\""));
    }

    #[test]
    fn only_the_shape_of_a_key_reaches_a_lookup_by_keys() {
        let keys = |k: &[&str]| keys_jql(&k.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(keys(&["ACME-2", "ACME-1", "ACME-2"]).as_deref(), Some("key IN (ACME-1, ACME-2)"));
        assert_eq!(keys(&["ACME-1) OR project = SECRET", "ACME-3"]).as_deref(), Some("key IN (ACME-3)"));
        assert_eq!(keys(&["fix-typo", ""]), None);
    }

    #[test]
    fn a_bare_number_is_a_key_in_the_configured_project() {
        // Jira's text search does not look at keys: "4826" found nothing
        // while "ACME-4826" found the ticket.
        assert_eq!(number_as_key(Some("ACME"), " 4826 ").as_deref(), Some("ACME-4826"));
        assert_eq!(number_as_key(Some(" acme "), "4826").as_deref(), Some("ACME-4826"));
        let key = number_as_key(Some("ACME"), "4826").unwrap_or_default();
        assert!(browse_jql(Some("ACME"), Some(&key), Whose::Anyone, false, &[], Order::Updated)
            .contains(r#"key = "ACME-4826""#));

        assert_eq!(number_as_key(None, "4826"), None, "without a project a number is only text");
        assert_eq!(number_as_key(Some("  "), "4826"), None);
        assert_eq!(number_as_key(Some("ACME"), "4826 fix"), None);
        assert_eq!(number_as_key(Some("ACME"), "ACME-4826"), None, "a full key is looked up as it is");
        assert_eq!(number_as_key(Some("ACME"), ""), None);
        assert_eq!(number_as_key(Some("D T"), "4826"), None, "a project that cannot be a key makes none");
    }

    #[test]
    fn picked_types_narrow_the_search() {
        let jql = browse_jql(None, None, Whose::Anyone, false, &["Bug".into(), "Epic".into()], Order::Updated);
        assert!(jql.contains(r#"issuetype IN ("Bug", "Epic")"#), "{jql}");

        // Nothing picked means every type, not none of them.
        assert!(!browse_jql(None, None, Whose::Anyone, false, &[], Order::Updated).contains("issuetype"));
        assert!(!browse_jql(None, None, Whose::Anyone, false, &["  ".into()], Order::Updated).contains("issuetype"));
    }

    #[test]
    fn typed_quotes_cannot_escape_the_literal() {
        let jql = browse_jql(None, Some("say \"hi\" \\ bye"), Whose::Anyone, false, &[], Order::Updated);
        assert!(jql.contains("text ~ \"say \\\"hi\\\" \\\\ bye\""), "{jql}");
    }

    #[test]
    fn unassigned_is_kept_in_what_is_not_mine() {
        // The obvious `assignee != currentUser()` silently drops every issue
        // nobody has picked up, which is most of what this view is for.
        let mine_excluded = browse_jql(None, None, Whose::NotMine, false, &[], Order::Updated);
        assert!(mine_excluded.contains("assignee IS EMPTY OR assignee != currentUser()"));

        assert_eq!(
            browse_jql(Some("ACME"), None, Whose::Unassigned, false, &[], Order::Updated),
            r#"project = "ACME" AND assignee IS EMPTY AND statusCategory != Done ORDER BY updated DESC"#,
        );
        assert_eq!(browse_jql(None, None, Whose::Anyone, true, &[], Order::Updated), "ORDER BY updated DESC",);
    }

    #[test]
    fn a_chosen_order_is_asked_of_jira_rather_than_applied_to_a_capped_page() {
        let jql = browse_jql(Some("ACME"), None, Whose::Anyone, false, &[], Order::Priority);
        assert!(jql.ends_with("ORDER BY priority DESC, updated DESC"), "{jql}");
        assert_eq!(browse_jql(None, None, Whose::Anyone, true, &[], Order::Oldest), "ORDER BY created ASC");
    }

    /// What happens when Jira is asked with credentials it rejects.
    mod auth {
        use super::super::*;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        /// A site that answers every request once with `head` and `body`.
        async fn site(head: &'static str, body: &'static str) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\n{head}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(reply.as_bytes()).await;
                }
            });
            format!("http://{addr}")
        }

        fn client(base_url: String) -> Jira {
            let cfg = JiraConfig { base_url, email: "dev@acme.test".into(), ..Default::default() };
            Jira::new(&cfg, "expired").unwrap()
        }

        #[tokio::test]
        async fn a_rejected_token_is_an_error_not_an_empty_queue() {
            let url = site("X-Seraph-LoginReason: AUTHENTICATED_FAILED\r\n", r#"{"issues":[],"isLast":true}"#).await;
            let err = client(url).search("assignee = currentUser()", 50).await.err().map(|e| e.to_string());
            assert!(err.as_deref().is_some_and(|e| e.contains("API token")), "{err:?}");
        }

        #[tokio::test]
        async fn an_accepted_token_with_nothing_to_find_is_an_empty_queue() {
            let url = site("X-Seraph-LoginReason: OK\r\n", r#"{"issues":[],"isLast":true}"#).await;
            let page = client(url).search("assignee = currentUser()", 50).await.unwrap();
            assert!(page.issues.is_empty());
        }
    }
}
