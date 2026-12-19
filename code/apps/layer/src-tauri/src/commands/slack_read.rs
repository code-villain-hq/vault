//! Reading Slack (BOT-20): the channels, their messages and threads, and
//! the members the bot's token can see. Before, agents could only post to
//! Slack and delete their posts: asked to count what a channel's bug
//! reports were about, an agent could not read the channel, and asked the
//! person to paste it.
//!
//! Everything goes through the bot's own token (`xoxb-`), so an agent reads
//! exactly what the bot may: the conversations it was invited to, with the
//! scopes its app was given. Nothing here writes.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::AppState;
use crate::error::{Error, Result};
use crate::integrations::slack_bot::{from_slack, BotApi};
use crate::integrations::str_at;
use crate::mcp::{bool_prop, str_prop, tool};
use crate::secrets;

/// The most messages one `slack_history` call gives; `cursor` reads on.
const HISTORY_MAX: usize = 1000;
/// The most of a thread one `slack_thread` call gives.
const THREAD_MAX: usize = 1000;
/// The most channels or members a listing walks: a big workspace has tens
/// of thousands, and the list says when it stopped (`more`).
const LIST_MAX: usize = 5000;
/// The most members looked up by id in one call, to name who wrote what;
/// past it, a message names its writer by id.
const NAMES_MAX: usize = 150;

pub fn slack_read_owns(name: &str) -> bool {
    matches!(name, "slack_channels" | "slack_history" | "slack_thread" | "slack_users")
}

fn time_prop(what: &str) -> Value {
    str_prop(&format!(
        "{what}: a date (2026-11-01), a time (RFC 3339), Slack's epoch seconds, or how long ago (30m, 24h, 7d, 4w)"
    ))
}

pub fn slack_read_tools() -> Vec<Value> {
    vec![
        tool(
            "slack_channels",
            "The Slack conversations the app's bot can see: public and private channels, \
             direct and group messages, as far as its scopes allow. `member` says whether \
             the bot is in it: it reads the messages of only those, and is added with \
             `/invite @bot` in the channel.",
            json!({
                "query": str_prop("Only conversations whose name or topic contains this"),
                "member_only": bool_prop("Only the ones the bot is in"),
                "archived": bool_prop("Include archived channels"),
            }),
            vec![],
        ),
        tool(
            "slack_history",
            "A Slack channel's messages, newest first, with who wrote each, its time, its \
             thread's reply count, files and reactions. Threads' replies are not in it: \
             read them with slack_thread. For more, pass the answer's `next_cursor`.",
            json!({
                "channel": str_prop("#name, name, id (C…, G…, D…) or a message's permalink"),
                "oldest": time_prop("Only messages after this"),
                "latest": time_prop("Only messages before this"),
                "limit": { "type": "integer", "description": "How many, 1–1000. Default 200" },
                "cursor": str_prop("The next_cursor of the last answer"),
            }),
            vec!["channel"],
        ),
        tool(
            "slack_thread",
            "A Slack thread, oldest first: its first message and every reply, up to 1000.",
            json!({
                "link": str_prop("The permalink of any message in the thread (Copy link)"),
                "channel": str_prop("Instead of link: the channel, as for slack_history"),
                "ts": str_prop("Instead of link: the thread's first message's ts"),
            }),
            vec![],
        ),
        tool(
            "slack_users",
            "The Slack workspace's members: id, handle, display and full name, title, time \
             zone, and whether a bot or deactivated. To find who someone is, or a member's \
             id to look for.",
            json!({
                "query": str_prop("Only members whose name, handle or title contains this"),
                "include_gone": bool_prop("Include deactivated members and bots"),
            }),
            vec![],
        ),
    ]
}

pub async fn slack_read_call(state: &AppState, name: &str, args: Value) -> Result<Value> {
    if state.config.read().slack_bot.is_none() {
        return Err(Error::Other("Slack is not connected: the user connects the bot in Settings → Messaging".into()));
    }
    let token = secrets::get(secrets::SLACK_BOT)?.ok_or(Error::NotConfigured("Slack"))?;
    let api = BotApi::new(&token);
    let mut names = Names::default();
    match name {
        "slack_channels" => channels(&api, &mut names, &args).await,
        "slack_history" => history(&api, &mut names, &args).await,
        "slack_thread" => thread(&api, &mut names, &args).await,
        "slack_users" => users(&api, &args).await,
        other => Err(Error::Other(format!("unknown tool {other}"))),
    }
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The conversation types the token may list. Asking for one it has no
/// scope for fails the whole list with `missing_scope`.
fn types_for(scopes: &str) -> Vec<&'static str> {
    let has = |s: &str| scopes.split(',').any(|x| x.trim() == s);
    [("channels:read", "public_channel"), ("groups:read", "private_channel"), ("im:read", "im"), ("mpim:read", "mpim")]
        .into_iter()
        .filter(|(scope, _)| has(scope))
        .map(|(_, kind)| kind)
        .collect()
}

/// Members' names by id, looked up as messages name them.
#[derive(Default)]
struct Names {
    known: HashMap<String, String>,
    asked: usize,
}

impl Names {
    async fn of(&mut self, api: &BotApi, user: &str) -> String {
        if user.is_empty() {
            return String::new();
        }
        if let Some(n) = self.known.get(user) {
            return n.clone();
        }
        if self.asked >= NAMES_MAX {
            return user.to_string();
        }
        self.asked += 1;
        let name = api.member(user).await.map(|(n, _)| n).unwrap_or_else(|_| user.to_string());
        self.known.insert(user.to_string(), name.clone());
        name
    }

    /// Every member a text mentions, looked up, so the text reads with
    /// names instead of ids.
    async fn learn_mentions(&mut self, api: &BotApi, text: &str) {
        for part in text.split("<@").skip(1) {
            let id: String = part.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if !id.is_empty() {
                self.of(api, &id).await;
            }
        }
    }

    async fn read(&mut self, api: &BotApi, text: &str) -> String {
        self.learn_mentions(api, text).await;
        from_slack(text, |id| self.known.get(id).cloned())
    }
}

/// A channel as the person names it: an id, `#name`, `name`, or a message's
/// permalink. Names are looked up among the conversations the token sees.
#[derive(Debug, PartialEq)]
enum Wanted {
    Id(String),
    Name(String),
}

fn wanted(channel: &str) -> Wanted {
    if let Some(p) = crate::integrations::slack::parse_permalink(channel) {
        return Wanted::Id(p.channel);
    }
    let c = channel.trim().trim_start_matches('#');
    if c.len() >= 9 && c.starts_with(['C', 'G', 'D']) && c.chars().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit())
    {
        return Wanted::Id(c.to_string());
    }
    Wanted::Name(c.to_lowercase())
}

/// Every conversation the token can list, up to `LIST_MAX`, and whether
/// there were more.
async fn conversations(api: &BotApi, archived: bool) -> Result<(Vec<Value>, bool)> {
    let auth = api.scopes().await?;
    let kinds = types_for(&auth);
    if kinds.is_empty() {
        return Err(Error::Other(
            "the Slack app has none of channels:read, groups:read, im:read or mpim:read; make it again from \
             the manifest in Settings → Messaging and reinstall it"
                .into(),
        ));
    }
    let types = kinds.join(",");
    let mut out = Vec::new();
    let mut cursor = String::new();
    loop {
        let mut query = vec![("types", types.as_str()), ("limit", "1000")];
        if !archived {
            query.push(("exclude_archived", "true"));
        }
        if !cursor.is_empty() {
            query.push(("cursor", cursor.as_str()));
        }
        let body = api.get("conversations.list", &query).await?;
        for c in body.get("channels").and_then(Value::as_array).into_iter().flatten() {
            if out.len() == LIST_MAX {
                return Ok((out, true));
            }
            out.push(c.clone());
        }
        cursor = next_cursor(&body);
        if cursor.is_empty() {
            return Ok((out, false));
        }
    }
}

fn next_cursor(body: &Value) -> String {
    body.pointer("/response_metadata/next_cursor").and_then(Value::as_str).unwrap_or_default().to_string()
}

fn kind_of(c: &Value) -> &'static str {
    let is = |k: &str| c.get(k).and_then(Value::as_bool) == Some(true);
    if is("is_im") {
        "direct message"
    } else if is("is_mpim") {
        "group message"
    } else if is("is_private") {
        "private channel"
    } else {
        "channel"
    }
}

async fn channels(api: &BotApi, names: &mut Names, args: &Value) -> Result<Value> {
    let (all, more) = conversations(api, flag(args, "archived")).await?;
    let query = text_arg(args, "query").map(str::to_lowercase);
    let member_only = flag(args, "member_only");
    let mut out = Vec::new();
    for c in &all {
        let kind = kind_of(c);
        let member = c.get("is_member").and_then(Value::as_bool).unwrap_or(kind == "direct message");
        if member_only && !member {
            continue;
        }
        let name = if kind == "direct message" {
            format!("@{}", names.of(api, &str_at(c, "user")).await)
        } else {
            format!("#{}", str_at(c, "name"))
        };
        let topic = c.pointer("/topic/value").and_then(Value::as_str).unwrap_or_default();
        if query.as_ref().is_some_and(|q| !name.to_lowercase().contains(q) && !topic.to_lowercase().contains(q)) {
            continue;
        }
        let mut row = json!({ "id": str_at(c, "id"), "name": name, "kind": kind, "member": member });
        if !topic.is_empty() {
            row["topic"] = json!(topic);
        }
        if let Some(n) = c.get("num_members").and_then(Value::as_u64) {
            row["members"] = json!(n);
        }
        if c.get("is_archived").and_then(Value::as_bool) == Some(true) {
            row["archived"] = json!(true);
        }
        out.push(row);
    }
    Ok(json!({ "conversations": out, "more": more }))
}

/// A channel's id from however it was named.
async fn channel_id(api: &BotApi, channel: &str) -> Result<String> {
    match wanted(channel) {
        Wanted::Id(id) => Ok(id),
        Wanted::Name(name) => {
            let (all, _) = conversations(api, true).await?;
            all.iter().find(|c| str_at(c, "name").to_lowercase() == name).map(|c| str_at(c, "id")).ok_or_else(|| {
                Error::NotFound(format!(
                    "the bot can see no channel named #{name}; slack_channels lists the ones it can, and a \
                         private one shows only once it is invited"
                ))
            })
        }
    }
}

/// When Slack's `oldest`/`latest` wants: epoch seconds. Takes a date, an
/// RFC 3339 time, epoch seconds as they are, or how long before `now`.
fn slack_time(at: &str, now: code_villain_time::Timestamp) -> Result<String> {
    let at = at.trim();
    if at.chars().all(|c| c.is_ascii_digit() || c == '.') && at.chars().any(|c| c.is_ascii_digit()) {
        return Ok(at.to_string());
    }
    if let Ok(t) = at.parse::<code_villain_time::Timestamp>() {
        return Ok(t.as_second().to_string());
    }
    if let Ok(d) = at.parse::<code_villain_time::Date>() {
        if let Ok(t) = d.to_zoned_datetime(code_villain_time::TimeZone::UTC) {
            return Ok(t.timestamp().as_second().to_string());
        }
    }
    let (n, unit) = at.split_at(at.len().saturating_sub(1));
    let secs = match unit {
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => 0,
    };
    match n.parse::<i64>() {
        Ok(n) if secs > 0 && n >= 0 => Ok((now.as_second() - n * secs).to_string()),
        _ => Err(Error::Other(format!("cannot read the time {at:?}: give 2026-11-01, an RFC 3339 time, or 7d"))),
    }
}

/// Slack's `ts` as a time a person reads.
fn when(ts: &str) -> String {
    ts.split('.')
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .and_then(|s| code_villain_time::Timestamp::from_second(s).ok())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

/// One message as an agent is given it.
async fn message(api: &BotApi, names: &mut Names, m: &Value) -> Value {
    let user = str_at(m, "user");
    let who = if user.is_empty() {
        m.get("username")
            .or_else(|| m.pointer("/bot_profile/name"))
            .and_then(Value::as_str)
            .unwrap_or("an app")
            .to_string()
    } else {
        names.of(api, &user).await
    };
    let ts = str_at(m, "ts");
    let mut out = json!({ "ts": ts, "at": when(&ts), "from": who, "text": names.read(api, &str_at(m, "text")).await });
    if let Some(n) = m.get("reply_count").and_then(Value::as_u64) {
        out["replies"] = json!(n);
    }
    let files: Vec<String> = m
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|f| str_at(f, "name"))
        .filter(|n| !n.is_empty())
        .collect();
    if !files.is_empty() {
        out["files"] = json!(files);
    }
    let reactions: Vec<String> = m
        .get("reactions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| format!(":{}: {}", str_at(r, "name"), r.get("count").and_then(Value::as_u64).unwrap_or(1)))
        .collect();
    if !reactions.is_empty() {
        out["reactions"] = json!(reactions);
    }
    if let Some(sub) = m.get("subtype").and_then(Value::as_str) {
        out["kind"] = json!(sub);
    }
    out
}

async fn history(api: &BotApi, names: &mut Names, args: &Value) -> Result<Value> {
    let channel =
        channel_id(api, text_arg(args, "channel").ok_or_else(|| Error::Other("give `channel`".into()))?).await?;
    let now = code_villain_time::Timestamp::now();
    let oldest = text_arg(args, "oldest").map(|t| slack_time(t, now)).transpose()?;
    let latest = text_arg(args, "latest").map(|t| slack_time(t, now)).transpose()?;
    let limit = args.get("limit").and_then(Value::as_u64).map_or(200, |n| n.clamp(1, HISTORY_MAX as u64)) as usize;
    let mut cursor = text_arg(args, "cursor").unwrap_or_default().to_string();
    let mut out = Vec::new();
    loop {
        let page = (limit - out.len()).min(200).to_string();
        let mut query = vec![("channel", channel.as_str()), ("limit", page.as_str())];
        if let Some(o) = &oldest {
            query.push(("oldest", o));
        }
        if let Some(l) = &latest {
            query.push(("latest", l));
        }
        if !cursor.is_empty() {
            query.push(("cursor", cursor.as_str()));
        }
        let body = api.get("conversations.history", &query).await.map_err(|e| not_in(e, &channel))?;
        for m in body.get("messages").and_then(Value::as_array).into_iter().flatten() {
            out.push(message(api, names, m).await);
        }
        cursor = next_cursor(&body);
        if cursor.is_empty() || out.len() >= limit {
            break;
        }
    }
    Ok(json!({ "channel": channel, "messages": out, "next_cursor": cursor }))
}

/// Slack's `not_in_channel`, said so an agent knows what the person can do.
fn not_in(e: Error, channel: &str) -> Error {
    let text = e.to_string();
    if text.contains("not_in_channel") || text.contains("channel_not_found") {
        return Error::Other(format!(
            "the bot is not in {channel}, so it cannot read it. Ask the person to `/invite` the bot there."
        ));
    }
    e
}

/// The channel and thread a permalink is in. A reply's link names its
/// thread in `thread_ts`: the reply's own ts would read a thread of one.
fn thread_of(link: &str) -> Option<(String, String)> {
    let p = crate::integrations::slack::parse_permalink(link)?;
    let thread = link.split("thread_ts=").nth(1).map(|t| t.split('&').next().unwrap_or(t).to_string());
    Some((p.channel, thread.filter(|t| !t.is_empty()).unwrap_or(p.ts)))
}

async fn thread(api: &BotApi, names: &mut Names, args: &Value) -> Result<Value> {
    let (channel, ts) = match text_arg(args, "link").and_then(thread_of) {
        Some(at) => at,
        None => {
            let (Some(c), Some(ts)) = (text_arg(args, "channel"), text_arg(args, "ts")) else {
                return Err(Error::Other("give `link`, or `channel` and `ts`".into()));
            };
            (channel_id(api, c).await?, ts.to_string())
        }
    };
    let (messages, more) = api
        .replies(&channel, &ts, "", THREAD_MAX)
        .await
        .map_err(|e| not_in(e, &channel))?
        .ok_or_else(|| Error::NotFound("Slack has no such thread, or the bot cannot see it".into()))?;
    let mut out = Vec::new();
    for m in &messages {
        let who = if m.user.is_empty() {
            m.bot_name.clone().unwrap_or_else(|| "an app".into())
        } else {
            names.of(api, &m.user).await
        };
        out.push(json!({ "ts": m.ts, "at": when(&m.ts), "from": who, "text": names.read(api, &m.text).await }));
    }
    Ok(json!({ "channel": channel, "thread": ts, "messages": out, "more": more }))
}

async fn users(api: &BotApi, args: &Value) -> Result<Value> {
    let query = text_arg(args, "query").map(str::to_lowercase);
    let gone = flag(args, "include_gone");
    let mut out = Vec::new();
    let mut cursor = String::new();
    let mut seen = 0;
    loop {
        let mut q = vec![("limit", "200")];
        if !cursor.is_empty() {
            q.push(("cursor", cursor.as_str()));
        }
        let body = api.get("users.list", &q).await?;
        for u in body.get("members").and_then(Value::as_array).into_iter().flatten() {
            seen += 1;
            if seen > LIST_MAX {
                return Ok(json!({ "members": out, "more": true }));
            }
            let is = |k: &str| u.get(k).and_then(Value::as_bool) == Some(true);
            if !gone && (is("deleted") || is("is_bot") || str_at(u, "id") == "USLACKBOT") {
                continue;
            }
            let p =
                |k: &str| u.pointer(&format!("/profile/{k}")).and_then(Value::as_str).unwrap_or_default().to_string();
            let row = json!({
                "id": str_at(u, "id"),
                "handle": str_at(u, "name"),
                "display_name": p("display_name"),
                "real_name": p("real_name"),
                "title": p("title"),
                "tz": str_at(u, "tz"),
                "bot": is("is_bot"),
                "deactivated": is("deleted"),
            });
            let hay = format!("{} {} {} {}", row["handle"], row["display_name"], row["real_name"], row["title"])
                .to_lowercase();
            if query.as_ref().is_none_or(|q| hay.contains(q)) {
                out.push(row);
            }
        }
        cursor = next_cursor(&body);
        if cursor.is_empty() {
            return Ok(json!({ "members": out, "more": false }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_conversation_kinds_the_token_has_scopes_for_are_listed() {
        assert_eq!(
            types_for("app_mentions:read,channels:history,channels:read,groups:read,im:read,mpim:read"),
            vec!["public_channel", "private_channel", "im", "mpim"]
        );
        assert_eq!(types_for("chat:write, channels:read"), vec!["public_channel"]);
        assert!(types_for("chat:write").is_empty());
    }

    #[test]
    fn a_channel_is_found_by_id_name_or_link() {
        assert_eq!(wanted("C01ABCDEF"), Wanted::Id("C01ABCDEF".into()));
        assert_eq!(wanted("D0123456789"), Wanted::Id("D0123456789".into()));
        assert_eq!(wanted("#Dev-Duty"), Wanted::Name("dev-duty".into()));
        assert_eq!(wanted("dev-duty"), Wanted::Name("dev-duty".into()));
        assert_eq!(wanted("https://acme.slack.com/archives/C01ABCD/p1758271234567890"), Wanted::Id("C01ABCD".into()));
    }

    #[test]
    fn a_replys_link_reads_its_whole_thread() {
        let top = "https://acme.slack.com/archives/C01ABCD/p1758271234567890";
        assert_eq!(thread_of(top), Some(("C01ABCD".into(), "1758271234.567890".into())));
        let reply = "https://acme.slack.com/archives/C01ABCD/p1758279999000100?thread_ts=1758271234.567890&cid=C01ABCD";
        assert_eq!(thread_of(reply), Some(("C01ABCD".into(), "1758271234.567890".into())));
        assert_eq!(thread_of("not a link"), None);
    }

    #[test]
    fn times_are_read_as_dates_times_epochs_or_how_long_ago() {
        let now: code_villain_time::Timestamp = "2026-12-11T12:00:00Z".parse().unwrap();
        assert_eq!(slack_time("1758271234.567890", now).unwrap(), "1758271234.567890");
        assert_eq!(slack_time("2026-12-01", now).unwrap(), "1796083200");
        assert_eq!(slack_time("2026-12-11T11:00:00Z", now).unwrap(), (now.as_second() - 3600).to_string());
        assert_eq!(slack_time("7d", now).unwrap(), (now.as_second() - 7 * 86_400).to_string());
        assert_eq!(slack_time("30m", now).unwrap(), (now.as_second() - 1800).to_string());
        assert!(slack_time("last tuesday", now).is_err());
        assert!(slack_time("7y", now).is_err());
    }

    #[test]
    fn a_conversation_says_what_kind_it_is() {
        assert_eq!(kind_of(&json!({ "is_im": true })), "direct message");
        assert_eq!(kind_of(&json!({ "is_mpim": true, "is_private": true })), "group message");
        assert_eq!(kind_of(&json!({ "is_private": true })), "private channel");
        assert_eq!(kind_of(&json!({ "is_channel": true })), "channel");
    }

    #[test]
    fn slacks_ts_reads_as_a_time() {
        assert_eq!(when("1796083200.000100"), "2026-12-01T00:00:00Z");
        assert_eq!(when(""), "");
    }
}
