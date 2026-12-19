//! One ticket as the task's Ticket tab shows it (TKT-25): its fields, its
//! description and comments as Markdown, and who it can be given to.

use serde::Serialize;
use serde_json::{json, Value};

use super::{jira_time, segment, Jira};
use crate::error::Result;
use crate::integrations::str_at;

/// Comments read per ticket. Past this the tab says how many more there are.
pub const COMMENT_CAP: usize = 200;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Person {
    pub account_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TicketComment {
    pub id: String,
    pub author: String,
    pub created: Option<String>,
    /// Markdown, from the comment's ADF.
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TicketDetail {
    pub key: String,
    pub url: String,
    pub summary: String,
    /// Markdown, from the description's ADF.
    pub description: String,
    pub status: String,
    pub status_category: String,
    pub issue_type: String,
    pub priority: Option<String>,
    pub assignee: Option<Person>,
    pub epic_key: Option<String>,
    pub comments: Vec<TicketComment>,
    /// Comments Jira has beyond those read (COMMENT_CAP).
    pub comments_more: u32,
    /// Whose token this is, so the tab can say "you" and offer Assign to me.
    pub me: String,
}

impl Jira {
    pub async fn detail(&self, key: &str) -> Result<TicketDetail> {
        let path = format!("/rest/api/3/issue/{}", segment(key)?);
        let mut fields = vec!["summary", "description", "status", "issuetype", "priority", "assignee", "parent"];
        if let Some(f) = &self.epic_field {
            fields.push(f);
        }
        let v = self.json(self.req(reqwest::Method::GET, &path).query(&[("fields", fields.join(","))])).await?;
        let me = self.me().await?.account_id;
        let (comments, comments_more) = self.comments(key).await?;
        let f = v.get("fields").cloned().unwrap_or(Value::Null);
        let key = str_at(&v, "key");
        Ok(TicketDetail {
            url: format!("{}/browse/{}", self.base_url, key),
            key,
            summary: str_at(&f, "summary"),
            description: adf_to_markdown(f.get("description")),
            status: f.pointer("/status/name").and_then(|s| s.as_str()).unwrap_or_default().to_string(),
            status_category: f
                .pointer("/status/statusCategory/key")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string(),
            issue_type: f.pointer("/issuetype/name").and_then(|s| s.as_str()).unwrap_or_default().to_string(),
            priority: f.pointer("/priority/name").and_then(|s| s.as_str()).map(str::to_string),
            assignee: f.get("assignee").and_then(person),
            epic_key: super::epic_key(&f, self.epic_field.as_deref()),
            comments,
            comments_more,
            me,
        })
    }

    /// Oldest first, a page of 100 at a time, up to COMMENT_CAP.
    async fn comments(&self, key: &str) -> Result<(Vec<TicketComment>, u32)> {
        let path = format!("/rest/api/3/issue/{}/comment", segment(key)?);
        let mut out = Vec::new();
        let mut total: usize;
        loop {
            let want = (COMMENT_CAP - out.len()).min(100);
            let start = out.len().to_string();
            let v = self
                .json(self.req(reqwest::Method::GET, &path).query(&[
                    ("startAt", start.as_str()),
                    ("maxResults", &want.to_string()),
                    ("orderBy", "created"),
                ]))
                .await?;
            total = v.get("total").and_then(|t| t.as_u64()).unwrap_or(0) as usize;
            let page = v.get("comments").and_then(|c| c.as_array()).cloned().unwrap_or_default();
            if page.is_empty() {
                break;
            }
            out.extend(page.iter().map(comment));
            if out.len() >= total || out.len() >= COMMENT_CAP {
                break;
            }
        }
        let more = total.saturating_sub(out.len()) as u32;
        Ok((out, more))
    }

    /// The people Jira says this ticket can be given to, matching `query`.
    pub async fn assignable(&self, key: &str, query: &str) -> Result<Vec<Person>> {
        let v = self
            .json(self.req(reqwest::Method::GET, "/rest/api/3/user/assignable/search").query(&[
                ("issueKey", segment(key)?),
                ("query", query.trim()),
                ("maxResults", "20"),
            ]))
            .await?;
        Ok(v.as_array().map(|a| a.iter().filter_map(person).collect()).unwrap_or_default())
    }

    /// Give the ticket to someone, or to nobody.
    pub async fn set_assignee(&self, key: &str, account_id: Option<&str>) -> Result<()> {
        match account_id {
            Some(id) => self.assign_to(key, id).await,
            None => {
                let body = json!({ "accountId": Value::Null });
                self.json(
                    self.req(reqwest::Method::PUT, &format!("/rest/api/3/issue/{}/assignee", segment(key)?))
                        .json(&body),
                )
                .await?;
                Ok(())
            }
        }
    }
}

fn person(v: &Value) -> Option<Person> {
    let account_id = v.get("accountId")?.as_str()?.to_string();
    Some(Person { account_id, name: str_at(v, "displayName") })
}

fn comment(v: &Value) -> TicketComment {
    TicketComment {
        id: str_at(v, "id"),
        author: v.pointer("/author/displayName").and_then(|s| s.as_str()).unwrap_or("Someone").to_string(),
        created: v.get("created").and_then(|s| s.as_str()).and_then(jira_time),
        body: adf_to_markdown(v.get("body")),
    }
}

/// Atlassian Document Format as Markdown, for the Ticket tab's renderer
/// (`lib/markdown.ts`, which builds React elements and never HTML). Unlike
/// `adf_to_text`, which hands an agent the words, this keeps the shape:
/// headings, marks, nested lists, code, quotes, tables, and the names in
/// mentions, statuses and dates. A ticket's text is anyone's, so nothing
/// here is trusted to be HTML.
pub fn adf_to_markdown(node: Option<&Value>) -> String {
    let Some(node) = node else {
        return String::new();
    };
    if let Some(s) = node.as_str() {
        return s.to_string();
    }
    let mut out = String::new();
    blocks(node, "", &mut out);
    out.trim().to_string()
}

fn kids(node: &Value) -> &[Value] {
    node.get("content").and_then(|c| c.as_array()).map(Vec::as_slice).unwrap_or(&[])
}

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node.get("attrs").and_then(|a| a.get(name))
}

/// The block children of `node`, each line prefixed by `indent` (for lists
/// and quotes), separated by blank lines.
fn blocks(node: &Value, indent: &str, out: &mut String) {
    for child in kids(node) {
        block(child, indent, out);
    }
}

fn block(node: &Value, indent: &str, out: &mut String) {
    let push_lines = |text: &str, out: &mut String| {
        for line in text.lines() {
            out.push_str(indent);
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(indent.trim_end());
        out.push('\n');
    };
    match node.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
        "paragraph" => push_lines(&inline_all(node), out),
        "heading" => {
            let level = attr(node, "level").and_then(|l| l.as_u64()).unwrap_or(3).clamp(1, 6) as usize;
            push_lines(&format!("{} {}", "#".repeat(level), inline_all(node)), out);
        }
        "bulletList" | "orderedList" => {
            let ordered = node.get("type").and_then(|t| t.as_str()) == Some("orderedList");
            let start = attr(node, "order").and_then(|o| o.as_u64()).unwrap_or(1);
            for (i, item) in kids(node).iter().enumerate() {
                let marker = if ordered { format!("{}. ", start + i as u64) } else { "- ".to_string() };
                let pad = " ".repeat(marker.len());
                let mut inner = String::new();
                for (j, child) in kids(item).iter().enumerate() {
                    // A list item's paragraphs sit tight; a nested list
                    // follows on the next line, indented under the text.
                    let mut part = String::new();
                    block(child, "", &mut part);
                    for (k, line) in part.trim_end().lines().enumerate() {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if j == 0 && k == 0 {
                            inner.push_str(&marker);
                        } else {
                            inner.push_str(&pad);
                        }
                        inner.push_str(line);
                        inner.push('\n');
                    }
                }
                for line in inner.lines() {
                    out.push_str(indent);
                    out.push_str(line);
                    out.push('\n');
                }
            }
            out.push_str(indent.trim_end());
            out.push('\n');
        }
        "codeBlock" => {
            let lang = attr(node, "language").and_then(|l| l.as_str()).unwrap_or_default();
            let code: String = kids(node).iter().filter_map(|t| t.get("text").and_then(|s| s.as_str())).collect();
            let fence = if code.contains("```") { "````" } else { "```" };
            push_lines(&format!("{fence}{lang}\n{code}\n{fence}"), out);
        }
        "blockquote" | "panel" => {
            let mut inner = String::new();
            blocks(node, "", &mut inner);
            let quoted: String = inner.trim_end().lines().map(|l| format!("> {l}\n")).collect();
            push_lines(&quoted, out);
        }
        "rule" => push_lines("---", out),
        "table" => push_lines(&table(node), out),
        "mediaSingle" | "mediaGroup" | "media" => push_lines("*(a picture or attachment, on the website)*", out),
        "expand" | "nestedExpand" => {
            if let Some(title) = attr(node, "title").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) {
                push_lines(&format!("**{title}**"), out);
            }
            blocks(node, indent, out);
        }
        // An inline node where a block was expected, or a block we do not
        // know: keep its words.
        _ => {
            let text = inline(node);
            if text.trim().is_empty() {
                blocks(node, indent, out);
            } else {
                push_lines(&text, out);
            }
        }
    }
}

fn table(node: &Value) -> String {
    let rows: Vec<Vec<String>> = kids(node)
        .iter()
        .map(|row| {
            kids(row)
                .iter()
                .map(|cell| {
                    let mut text = String::new();
                    blocks(cell, "", &mut text);
                    text.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")
                })
                .collect()
        })
        .filter(|r: &Vec<String>| !r.is_empty())
        .collect();
    let Some(width) = rows.iter().map(Vec::len).max() else {
        return String::new();
    };
    let line = |r: &Vec<String>| {
        let mut cells = r.clone();
        cells.resize(width, String::new());
        format!("| {} |\n", cells.join(" | "))
    };
    let mut out = line(&rows[0]);
    out.push_str(&format!("|{}\n", " --- |".repeat(width)));
    for r in &rows[1..] {
        out.push_str(&line(r));
    }
    out
}

fn inline_all(node: &Value) -> String {
    kids(node).iter().map(inline).collect()
}

fn inline(node: &Value) -> String {
    match node.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
        "text" => marked(node.get("text").and_then(|t| t.as_str()).unwrap_or_default(), node),
        "hardBreak" => "  \n".to_string(),
        "mention" => {
            let name = attr(node, "text").and_then(|t| t.as_str()).unwrap_or("someone");
            if name.starts_with('@') {
                name.to_string()
            } else {
                format!("@{name}")
            }
        }
        "emoji" => attr(node, "text")
            .or_else(|| attr(node, "shortName"))
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_string(),
        "status" => attr(node, "text").and_then(|t| t.as_str()).map(|t| format!("`{t}`")).unwrap_or_default(),
        "date" => attr(node, "timestamp")
            .and_then(|t| t.as_str().and_then(|s| s.parse::<i64>().ok()).or_else(|| t.as_i64()))
            .and_then(|ms| code_villain_time::Timestamp::from_millisecond(ms).ok())
            .map(|d| d.strftime("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        "inlineCard" | "blockCard" | "embedCard" => {
            attr(node, "url").and_then(|u| u.as_str()).map(|u| format!("<{u}>")).unwrap_or_default()
        }
        _ => inline_all(node),
    }
}

/// Text with its marks. A link's target is kept; a code mark wins over the
/// others, since Markdown reads nothing inside backticks.
fn marked(text: &str, node: &Value) -> String {
    let marks = node.get("marks").and_then(|m| m.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let has = |name: &str| marks.iter().any(|m| m.get("type").and_then(|t| t.as_str()) == Some(name));
    if text.is_empty() {
        return String::new();
    }
    let mut s = if has("code") {
        let tick = if text.contains('`') { "`` " } else { "`" };
        let end = if tick.len() > 1 { " ``" } else { "`" };
        format!("{tick}{text}{end}")
    } else {
        let (lead, core, trail) = split_space(text);
        let mut core = core.to_string();
        if !core.is_empty() {
            if has("strong") {
                core = format!("**{core}**");
            }
            if has("em") {
                core = format!("*{core}*");
            }
            if has("strike") {
                core = format!("~~{core}~~");
            }
        }
        format!("{lead}{core}{trail}")
    };
    if let Some(href) = marks
        .iter()
        .find(|m| m.get("type").and_then(|t| t.as_str()) == Some("link"))
        .and_then(|m| m.pointer("/attrs/href"))
        .and_then(|h| h.as_str())
    {
        s = format!("[{s}]({})", href.replace(' ', "%20").replace(')', "%29"));
    }
    s
}

/// Markdown's emphasis does not open or close against a space, so the
/// spaces around a marked run stay outside its markers.
fn split_space(s: &str) -> (&str, &str, &str) {
    let core = s.trim();
    let lead = &s[..s.len() - s.trim_start().len()];
    let trail = &s[s.trim_end().len()..];
    (lead, core, trail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Value {
        json!({ "type": "text", "text": t })
    }

    #[test]
    fn a_description_keeps_its_headings_marks_and_lists_as_markdown() {
        let doc = json!({ "type": "doc", "content": [
            { "type": "heading", "attrs": { "level": 2 }, "content": [text("Steps")] },
            { "type": "paragraph", "content": [
                text("Both "),
                { "type": "text", "text": "overwrite ", "marks": [{ "type": "strong" }] },
                text("the "),
                { "type": "text", "text": "session", "marks": [{ "type": "code" }] },
            ]},
            { "type": "orderedList", "content": [
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [text("Open two tabs")] },
                    { "type": "bulletList", "content": [
                        { "type": "listItem", "content": [{ "type": "paragraph", "content": [text("in one browser")] }] }
                    ]}
                ]},
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [text("Submit both")] }] },
            ]},
        ]});
        assert_eq!(
            adf_to_markdown(Some(&doc)),
            "## Steps\n\nBoth **overwrite** the `session`\n\n1. Open two tabs\n   - in one browser\n2. Submit both"
        );
    }

    #[test]
    fn mentions_dates_statuses_and_links_keep_their_words() {
        let doc = json!({ "type": "doc", "content": [{ "type": "paragraph", "content": [
            { "type": "mention", "attrs": { "id": "x", "text": "@Ada Moreau" } },
            text(" by "),
            { "type": "date", "attrs": { "timestamp": "1767225600000" } },
            text(", "),
            { "type": "status", "attrs": { "text": "BLOCKED" } },
            text(", "),
            { "type": "text", "text": "the doc", "marks": [{ "type": "link", "attrs": { "href": "https://example.com/a b" } }] },
        ]}]});
        assert_eq!(
            adf_to_markdown(Some(&doc)),
            "@Ada Moreau by 2026-01-01, `BLOCKED`, [the doc](https://example.com/a%20b)"
        );
    }

    #[test]
    fn code_blocks_quotes_and_tables_come_through() {
        let cell = |t: &str| json!({ "type": "tableCell", "content": [{ "type": "paragraph", "content": [text(t)] }] });
        let doc = json!({ "type": "doc", "content": [
            { "type": "codeBlock", "attrs": { "language": "ts" }, "content": [text("let a = 1;")] },
            { "type": "blockquote", "content": [{ "type": "paragraph", "content": [text("quoted")] }] },
            { "type": "table", "content": [
                { "type": "tableRow", "content": [cell("A"), cell("B")] },
                { "type": "tableRow", "content": [cell("1"), cell("x|y")] },
            ]},
        ]});
        assert_eq!(
            adf_to_markdown(Some(&doc)),
            "```ts\nlet a = 1;\n```\n\n> quoted\n\n| A | B |\n| --- | --- |\n| 1 | x\\|y |"
        );
    }

    #[test]
    fn a_comment_names_its_author_and_time() {
        let c = comment(&json!({
            "id": "10",
            "author": { "displayName": "Ada" },
            "created": "2026-09-12T10:22:31.000+0200",
            "body": { "type": "doc", "content": [{ "type": "paragraph", "content": [text("Seen it")] }] },
        }));
        assert_eq!(c.author, "Ada");
        assert_eq!(c.body, "Seen it");
        assert_eq!(c.created.as_deref(), Some("2026-09-12T08:22:31Z"));
    }
}
