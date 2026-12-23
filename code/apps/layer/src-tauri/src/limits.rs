//! How much of each agent plan's limits is used, and when each window
//! starts over (§27). Claude Code reports its own through `/usage`
//! (LIMIT-2); the ChatGPT plan OpenCode signs in with is asked of OpenAI
//! with that sign-in (LIMIT-3). The latest of each is kept in `limits.json`
//! (LIMIT-4).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

mod claude;

/// One window of a plan: how much of it is used, and when it starts over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// From 0 to 100.
    pub used_percent: f64,
    /// Epoch milliseconds; None when the provider did not say.
    pub resets_at: Option<i64>,
}

/// Separately billed usage, in minor units of the reported currency.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageCredits {
    pub spent: Option<f64>,
    pub cap: Option<f64>,
    pub utilization: Option<f64>,
    pub currency: Option<String>,
}

/// What one provider last said of its plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanLimits {
    /// `claude` or `openai`.
    pub provider: String,
    /// The short window: five hours, for both.
    pub session: Option<Window>,
    /// The week.
    pub weekly: Option<Window>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<UsageCredits>,
    /// When it was read, epoch milliseconds.
    pub read_at: i64,
}

/// The latest of each provider, and where they are kept.
pub struct Limits {
    path: PathBuf,
    latest: parking_lot::Mutex<BTreeMap<String, PlanLimits>>,
    last_claude_attempt: parking_lot::Mutex<Option<Instant>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedLimits {
    Current(BTreeMap<String, PlanLimits>),
    Legacy(Vec<PlanLimits>),
}

impl Limits {
    /// What `dir`'s `limits.json` holds. A missing or unreadable file is
    /// nothing yet: it is only the last reading, and the next replaces it.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("limits.json");
        let latest = match std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            Some(SavedLimits::Current(readings)) => readings,
            // Older Claude readings came from the status line and can
            // disagree with the account; OpenAI's source didn't change.
            Some(SavedLimits::Legacy(readings)) => {
                readings.into_iter().filter(|l| l.provider != "claude").map(|l| (l.provider.clone(), l)).collect()
            }
            None => BTreeMap::new(),
        };
        Self { path, latest: parking_lot::Mutex::new(latest), last_claude_attempt: parking_lot::Mutex::new(None) }
    }

    /// Every provider's latest, in a steady order.
    pub fn list(&self) -> Vec<PlanLimits> {
        self.latest.lock().values().cloned().collect()
    }

    /// Keep `limits` as its provider's latest, and write the file. Under the
    /// lock, so two writes never cross.
    fn take(&self, limits: PlanLimits) {
        let mut latest = self.latest.lock();
        latest.insert(limits.provider.clone(), limits);
        if let Ok(bytes) = serde_json::to_vec_pretty(&*latest) {
            if let Err(e) = crate::agents::replace_file(&self.path, &bytes, None) {
                eprintln!("limits.json could not be written: {e}");
            }
        }
    }
}

fn now_ms() -> i64 {
    code_villain_time::Timestamp::now().as_millisecond()
}

fn keep(app: &AppHandle, limits: PlanLimits) {
    let store = app.state::<Limits>();
    store.take(limits);
    let _ = app.emit("limits:changed", store.list());
}

// ---------------------------------------------------------------------------
// Claude Code (LIMIT-2)

/// Only keep complete lookups. The cooldown also covers failed lookups,
/// since consecutive clicks can hit Claude's usage endpoint rate limit.
pub async fn refresh_claude(app: AppHandle) -> crate::error::Result<PlanLimits> {
    {
        let limits = app.state::<Limits>();
        let mut last_attempt = limits.last_claude_attempt.lock();
        if last_attempt.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
            return Err(crate::error::Error::Other(
                "Claude usage can be checked once a minute. Try again shortly.".into(),
            ));
        }
        *last_attempt = Some(Instant::now());
    }
    let reading = claude::ask().await?;
    crate::commands::off_runtime(move || {
        keep(&app, reading.clone());
        reading
    })
    .await
}

/// A time as epoch milliseconds, from seconds, milliseconds (anything past
/// 1e10, which as seconds is the year 2286) or an RFC 3339 date.
fn epoch_ms(v: Option<&Value>) -> Option<i64> {
    let n = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(n) => n,
            Err(_) => return s.trim().parse::<code_villain_time::Timestamp>().ok().map(|d| d.as_millisecond()),
        },
        _ => return None,
    };
    if !n.is_finite() || n <= 0.0 {
        return None;
    }
    Some(if n > 1e10 { n as i64 } else { (n * 1000.0) as i64 })
}

// ---------------------------------------------------------------------------
// OpenAI, for OpenCode signed in with ChatGPT (LIMIT-3)

/// How often OpenAI is asked while an OpenCode agent is running.
const OPENAI_EVERY: Duration = Duration::from_secs(5 * 60);

const CHATGPT_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

/// The ChatGPT sign-in OpenCode keeps: only what asking needs.
#[derive(Debug, PartialEq)]
struct SignIn {
    access: String,
    account: Option<String>,
    /// Epoch milliseconds.
    expires: Option<i64>,
}

/// OpenCode's data folder: `$XDG_DATA_HOME/opencode`, as it places it.
fn opencode_data() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
        .map(|d| d.join("opencode"))
}

/// OpenCode's ChatGPT sign-in, read and never changed: refreshing it would
/// hand OpenCode's refresh token a new one OpenCode does not know of, and
/// sign it out. It keeps it in `opencode.db` now, read with the system's
/// `sqlite3` read-only and through a pipe, never on a command line; before
/// that, in `auth.json`.
fn opencode_sign_in() -> Option<SignIn> {
    let data = opencode_data()?;
    let db = data.join("opencode.db");
    if db.exists() {
        let out = std::process::Command::new("/usr/bin/sqlite3")
            .arg("-readonly")
            .arg(&db)
            .arg("select value from credential where integration_id = 'openai' and active = 1 limit 1")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if out.status.success() {
            if let Some(sign_in) = sign_in_from(&String::from_utf8_lossy(&out.stdout)) {
                return Some(sign_in);
            }
        }
    }
    let auth: Value = serde_json::from_str(&std::fs::read_to_string(data.join("auth.json")).ok()?).ok()?;
    sign_in_from(&auth.get("openai")?.to_string())
}

/// A sign-in from OpenCode's record of it. Only an OAuth one has a plan to
/// read; an API key is billed by use and has no window.
fn sign_in_from(raw: &str) -> Option<SignIn> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    if v.get("type")?.as_str()? != "oauth" {
        return None;
    }
    let access = v.get("access")?.as_str()?.trim().to_string();
    let account =
        v.pointer("/metadata/accountID").or_else(|| v.get("accountId")).and_then(Value::as_str).map(str::to_string);
    (!access.is_empty()).then(|| SignIn { access, account, expires: v.get("expires").and_then(Value::as_i64) })
}

/// What OpenAI's answer says of the plan. Of its two windows, the one a day
/// long or shorter is the session's; without lengths, the first is.
fn from_chatgpt(body: &Value, read_at: i64) -> Option<PlanLimits> {
    let windows = body.get("rate_limit")?;
    let (mut session, mut weekly) = (None, None);
    for w in [windows.get("primary_window"), windows.get("secondary_window")].into_iter().flatten() {
        let Some(used) = w.get("used_percent").and_then(Value::as_f64) else { continue };
        let window = Window { used_percent: used.clamp(0.0, 100.0), resets_at: epoch_ms(w.get("reset_at")) };
        let long = w.get("limit_window_seconds").and_then(Value::as_f64).is_some_and(|s| s > 86_400.0);
        if long || session.is_some() {
            weekly = Some(window);
        } else {
            session = Some(window);
        }
    }
    (session.is_some() || weekly.is_some()).then(|| PlanLimits {
        provider: "openai".into(),
        session,
        weekly,
        credits: None,
        read_at,
    })
}

/// Ask OpenAI how much of the ChatGPT plan is used. None, saying why on
/// stderr, when there is no sign-in, it has run out (OpenCode renews it the
/// next time it runs) or the answer cannot be read.
async fn ask_openai() -> Option<PlanLimits> {
    let sign_in = tauri::async_runtime::spawn_blocking(opencode_sign_in).await.ok()??;
    if sign_in.expires.is_some_and(|e| e <= now_ms()) {
        return None;
    }
    let mut request = crate::integrations::http_client()
        .get(CHATGPT_USAGE_URL)
        .bearer_auth(&sign_in.access)
        .timeout(Duration::from_secs(10));
    if let Some(account) = &sign_in.account {
        request = request.header("ChatGPT-Account-Id", account);
    }
    let response = match request.send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            eprintln!("ChatGPT usage: {}", r.status());
            return None;
        }
        Err(e) => {
            eprintln!("ChatGPT usage: {e}");
            return None;
        }
    };
    from_chatgpt(&response.json::<Value>().await.ok()?, now_ms())
}

/// Ask OpenAI now, keeping what it says.
pub async fn refresh_openai(app: &AppHandle) {
    if let Some(limits) = ask_openai().await {
        keep(app, limits);
    }
}

/// Ask OpenAI once at start, then every `OPENAI_EVERY` while an OpenCode
/// agent is running: nothing else spends the plan.
pub fn spawn_openai_watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        refresh_openai(&app).await;
        loop {
            tokio::time::sleep(OPENAI_EVERY).await;
            let busy = app.try_state::<crate::commands::AppState>().is_some_and(|s| {
                s.ptys.list(None).iter().any(|p| p.running && p.agent_id.as_deref() == Some("opencode"))
            });
            if busy {
                refresh_openai(&app).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reset_timestamps_can_be_seconds_milliseconds_or_dates() {
        assert_eq!(epoch_ms(Some(&json!("2026-11-11T21:00:00Z"))), Some(1_794_430_800_000));
        assert_eq!(epoch_ms(Some(&json!(1_794_430_800_000_i64))), Some(1_794_430_800_000), "already milliseconds");
        assert_eq!(epoch_ms(Some(&json!("1794430800"))), Some(1_794_430_800_000));
        assert_eq!(epoch_ms(Some(&json!(null))), None);
    }

    #[test]
    fn openai_windows_are_told_apart_by_their_length() {
        let body = json!({
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": {"used_percent": 12, "limit_window_seconds": 604800, "reset_at": 1794851878},
                "secondary_window": {"used_percent": 55, "limit_window_seconds": 18000, "reset_at": 1794430800}
            }
        });
        let read = from_chatgpt(&body, 1).unwrap();
        assert_eq!(read.provider, "openai");
        assert_eq!(read.session, Some(Window { used_percent: 55.0, resets_at: Some(1_794_430_800_000) }));
        assert_eq!(read.weekly, Some(Window { used_percent: 12.0, resets_at: Some(1_794_851_878_000) }));
        // Without lengths, primary then secondary.
        let bare =
            json!({"rate_limit": {"primary_window": {"used_percent": 1}, "secondary_window": {"used_percent": 2}}});
        let read = from_chatgpt(&bare, 1).unwrap();
        assert_eq!(read.session.unwrap().used_percent, 1.0);
        assert_eq!(read.weekly.unwrap().used_percent, 2.0);
        assert_eq!(from_chatgpt(&json!({"plan_type": "free", "rate_limit": null}), 1), None);
    }

    #[test]
    fn only_a_chatgpt_sign_in_is_taken_from_opencodes_record() {
        let oauth = r#"{"type":"oauth","methodID":"chatgpt-browser","access":"a1","refresh":"r1","expires":5,"metadata":{"accountID":"acc"}}"#;
        assert_eq!(
            sign_in_from(oauth),
            Some(SignIn { access: "a1".into(), account: Some("acc".into()), expires: Some(5) })
        );
        // OpenCode's older auth.json.
        let old = r#"{"type":"oauth","access":"a2","refresh":"r2","expires":6,"accountId":"acc2"}"#;
        assert_eq!(sign_in_from(old).unwrap().account.as_deref(), Some("acc2"));
        assert_eq!(sign_in_from(r#"{"type":"api","key":"sk-1"}"#), None, "a key has no plan");
        assert_eq!(sign_in_from(r#"{"type":"oauth","access":""}"#), None);
        assert_eq!(sign_in_from(""), None);
    }

    #[test]
    fn old_status_line_readings_are_discarded_without_losing_openai() {
        let dir = std::env::temp_dir().join(format!("vl-legacy-limits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("limits.json"),
            r#"[
                {"provider":"claude","session":null,"weekly":{"used_percent":86,"resets_at":null},"read_at":1},
                {"provider":"openai","session":null,"weekly":{"used_percent":7,"resets_at":null},"read_at":2}
            ]"#,
        )
        .unwrap();
        let kept = Limits::load(&dir).list();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept.iter().map(|l| l.provider.as_str()).collect::<Vec<_>>(), ["openai"]);
        assert_eq!(kept[0].weekly.as_ref().unwrap().used_percent, 7.0);
    }

    #[test]
    fn the_latest_of_each_provider_is_kept_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("vl-limits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let reading = |provider: &str, used: f64, at: i64| PlanLimits {
            provider: provider.into(),
            session: Some(Window { used_percent: used, resets_at: None }),
            weekly: None,
            credits: None,
            read_at: at,
        };
        let limits = Limits::load(&dir);
        assert!(limits.list().is_empty());
        limits.take(reading("openai", 5.0, 1));
        limits.take(reading("claude", 10.0, 2));
        limits.take(reading("claude", 20.0, 3));
        let again = Limits::load(&dir);
        assert_eq!(again.list(), vec![reading("claude", 20.0, 3), reading("openai", 5.0, 1)]);
        std::fs::write(dir.join("limits.json"), "{ not json").unwrap();
        assert!(Limits::load(&dir).list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
