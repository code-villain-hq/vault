//! Slack notifications, posted with the Slack bot's token (`xoxb-`, §24).

use serde_json::json;

use super::http_client;
use crate::error::{Error, Result};

pub struct Slack {
    token: String,
    client: reqwest::Client,
}

/// What Slack accepts in one section block's text.
const SECTION_LIMIT: usize = 3000;

/// `text` cut to at most `max` characters, ending with an ellipsis if cut.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

impl Slack {
    pub fn new(token: &str) -> Self {
        Self { token: token.trim().to_string(), client: http_client() }
    }

    /// Where a posted message landed, so the app can retract it later. Only a
    /// bot can delete a bot's messages, so without this the app leaves litter
    /// nobody else is able to clear up.
    pub async fn post(&self, channel: &str, text: &str, context: Option<&str>) -> Result<Option<Posted>> {
        // Slack refuses a section over 3000 characters with `invalid_blocks`,
        // which an agent's longer `slack_post` ran into. The block is cut;
        // `text`, which has no such limit, keeps all of it for notifications.
        // An agent's `slack_post` and a notification are the bot speaking
        // too (BOT-18).
        let text = &super::hide_home(text);
        let context = context.map(super::hide_home);
        let mut blocks = vec![json!({
            "type": "section",
            "text": { "type": "mrkdwn", "text": clip(text, SECTION_LIMIT) }
        })];
        if let Some(ctx) = context.filter(|c| !c.is_empty()) {
            blocks.push(json!({
                "type": "context",
                "elements": [{ "type": "mrkdwn", "text": ctx }]
            }));
        }

        let res = self
            .client
            .post("https://slack.com/api/chat.postMessage")
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&json!({ "channel": channel, "text": text, "blocks": blocks }))
            .send()
            .await?;

        let body: serde_json::Value = res.json().await?;
        if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
            let code = body.get("error").and_then(|e| e.as_str()).unwrap_or("unknown");
            return Err(Error::Other(explain(code, channel)));
        }

        // postMessage resolves a channel name to its id, which is what
        // chat.delete needs later.
        Ok(Some(Posted {
            channel: body.get("channel").and_then(|c| c.as_str()).unwrap_or(channel).to_string(),
            ts: body.get("ts").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
        }))
    }

    /// Delete one of the app's own messages.
    pub async fn delete(&self, channel: &str, ts: &str) -> Result<()> {
        let res = self
            .client
            .post("https://slack.com/api/chat.delete")
            .header("Authorization", format!("Bearer {}", self.token))
            .json(&json!({ "channel": channel, "ts": ts }))
            .send()
            .await?;

        let body: serde_json::Value = res.json().await?;
        if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
            let code = body.get("error").and_then(|e| e.as_str()).unwrap_or("unknown");
            return Err(Error::Other(match code {
                "message_not_found" => "already gone".to_string(),
                "cant_delete_message" => "Slack will not let this token delete that message; it can only \
                     delete messages the same bot posted."
                    .to_string(),
                other => format!("Slack rejected the delete: {other}"),
            }));
        }
        Ok(())
    }
}

impl Slack {
    /// Which scopes this token actually carries, straight from Slack's own
    /// response header. Saves guessing when a call is refused.
    pub async fn scopes(&self) -> Result<(String, String)> {
        let res = self
            .client
            .post("https://slack.com/api/auth.test")
            .header("Authorization", format!("Bearer {}", self.token))
            .send()
            .await?;
        let scopes = res.headers().get("x-oauth-scopes").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let body: serde_json::Value = res.json().await?;
        // A revoked or mistyped token has no bot id either, and was reported
        // as "not a bot token", which sends people looking for the wrong fix.
        if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
            return Err(Error::Other(explain(
                body.get("error").and_then(|e| e.as_str()).unwrap_or("unknown"),
                "the channel",
            )));
        }
        let bot = body.get("bot_id").and_then(|b| b.as_str()).unwrap_or_default().to_string();
        Ok((bot, scopes))
    }

    /// Resolve a channel name to its id. Needs channels:read.
    pub async fn channel_id(&self, name: &str) -> Result<String> {
        let wanted = name.trim().trim_start_matches('#');
        // Configured as an id already — the only way to name a private
        // channel, since listing those needs a scope the manifest does not ask
        // for. Asking for them anyway failed the whole list.
        if wanted.len() >= 9
            && wanted.starts_with(['C', 'G'])
            && wanted.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Ok(wanted.to_string());
        }
        // Paged: a workspace with more channels than one page holds had the
        // rest reported as not existing.
        let mut cursor = String::new();
        for _ in 0..20 {
            let mut query = vec![("limit", "1000"), ("types", "public_channel"), ("exclude_archived", "true")];
            if !cursor.is_empty() {
                query.push(("cursor", cursor.as_str()));
            }
            let res = self
                .client
                .get("https://slack.com/api/conversations.list")
                .header("Authorization", format!("Bearer {}", self.token))
                .query(&query)
                .send()
                .await?;
            let body: serde_json::Value = res.json().await?;
            if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
                return Err(Error::Other(format!(
                    "cannot list channels: {}",
                    body.get("error").and_then(|e| e.as_str()).unwrap_or("unknown")
                )));
            }
            let found = body.get("channels").and_then(|c| c.as_array()).and_then(|a| {
                a.iter()
                    .find(|c| c.get("name").and_then(|n| n.as_str()) == Some(wanted))
                    .and_then(|c| c.get("id").and_then(|i| i.as_str()))
                    .map(str::to_string)
            });
            if let Some(id) = found {
                return Ok(id);
            }
            cursor =
                body.pointer("/response_metadata/next_cursor").and_then(|c| c.as_str()).unwrap_or_default().to_string();
            if cursor.is_empty() {
                break;
            }
        }
        Err(Error::Other(format!("no public channel named {name}; for a private one, set the channel to its id (C…)")))
    }

    /// The app's own recent messages in a channel. Needs channels:history.
    pub async fn own_recent(&self, channel: &str, bot_id: &str) -> Result<Vec<Posted>> {
        let res = self
            .client
            .get("https://slack.com/api/conversations.history")
            .header("Authorization", format!("Bearer {}", self.token))
            .query(&[("channel", channel), ("limit", "200")])
            .send()
            .await?;
        let body: serde_json::Value = res.json().await?;
        if body.get("ok").and_then(|o| o.as_bool()) != Some(true) {
            return Err(Error::Other(format!(
                "cannot read history: {}",
                body.get("error").and_then(|e| e.as_str()).unwrap_or("unknown")
            )));
        }
        Ok(body
            .get("messages")
            .and_then(|m| m.as_array())
            .map(|a| {
                a.iter()
                    .filter(|m| m.get("bot_id").and_then(|b| b.as_str()) == Some(bot_id))
                    .filter_map(|m| {
                        Some(Posted { channel: channel.to_string(), ts: m.get("ts")?.as_str()?.to_string() })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// A message the app posted, recorded so it can be taken back.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Posted {
    pub channel: String,
    pub ts: String,
}

/// Pull the channel and timestamp out of a Slack permalink, e.g.
/// https://acme.slack.com/archives/C01ABCD/p1758271234567890
pub fn parse_permalink(link: &str) -> Option<Posted> {
    let (_, rest) = link.split_once("/archives/")?;
    let mut parts = rest.split('/');
    let channel = parts.next()?.to_string();
    let p = parts.next()?;
    let digits: String = p.trim_start_matches('p').chars().take_while(|c| c.is_ascii_digit()).collect();
    if channel.is_empty() || digits.len() < 7 {
        return None;
    }
    // p1758271234567890 -> 1758271234.567890
    let (secs, micros) = digits.split_at(digits.len() - 6);
    Some(Posted { channel, ts: format!("{secs}.{micros}") })
}

/// The channel and thread a permalink is in. A reply's link names its
/// thread in `thread_ts`: the reply's own ts would read a thread of one.
pub fn thread_of(link: &str) -> Option<(String, String)> {
    let p = parse_permalink(link)?;
    let thread = link.split("thread_ts=").nth(1).map(|t| t.split('&').next().unwrap_or(t).to_string());
    Some((p.channel, thread.filter(|t| !t.is_empty()).unwrap_or(p.ts)))
}

/// A thread as an agent names it: a permalink, or a channel's id and a
/// timestamp, which is all some Slack tools give for a post. The channel, the
/// thread as far as the name tells, and the message named.
pub fn named_thread(named: &str) -> Option<(String, String, String)> {
    let named = named.trim();
    let (channel, thread, ts) = match (thread_of(named), parse_permalink(named)) {
        (Some((channel, thread)), Some(p)) => (channel, thread, p.ts),
        _ => {
            let (c, t) = named.split_once(char::is_whitespace)?;
            (c.to_string(), t.trim().to_string(), t.trim().to_string())
        }
    };
    let id = channel.len() >= 9 && channel.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    (id && ts_parts(&thread).is_some() && ts_parts(&ts).is_some()).then_some((channel, thread, ts))
}

/// A message's timestamp as (seconds, microseconds), to tell which is later.
pub fn ts_parts(ts: &str) -> Option<(i64, u32)> {
    let (secs, micros) = ts.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    (digits(secs) && digits(micros)).then(|| Some((secs.parse().ok()?, micros.parse().ok()?)))?
}

/// Slack's error codes are terse and the fix is rarely obvious from them.
fn explain(code: &str, channel: &str) -> String {
    match code {
        "not_in_channel" => format!(
            "The bot is not in {channel}. It posts only where it is invited: \
             `/invite @your-bot` in the channel."
        ),
        "channel_not_found" => format!(
            "Slack cannot see {channel}. Check the name, and note that private channels need the \
             bot invited before it can post."
        ),
        "missing_scope" | "not_allowed_token_type" => {
            "The bot token is missing the chat:write scope. Add it under OAuth & Permissions, \
             then reinstall the app to your workspace."
                .to_string()
        }
        "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive" => {
            "Slack rejected the bot's token. Connect the bot again with its Bot User OAuth Token \
             (xoxb-, from OAuth & Permissions)."
                .to_string()
        }
        "is_archived" => format!("{channel} is archived."),
        "rate_limited" => "Slack rate-limited the request; try again shortly.".to_string(),
        other => format!("Slack rejected the message: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_post_is_cut_to_what_a_block_takes() {
        assert_eq!(clip("short", SECTION_LIMIT), "short");
        let long = "é".repeat(SECTION_LIMIT + 10);
        let cut = clip(&long, SECTION_LIMIT);
        assert_eq!(cut.chars().count(), SECTION_LIMIT);
        assert!(cut.ends_with('…'));
    }
}
