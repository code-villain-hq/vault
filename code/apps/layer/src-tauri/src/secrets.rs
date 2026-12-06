//! Tokens live in the macOS keychain, never in config.json.
//!
//! Every integration shares **one** keychain item rather than one each, and
//! it is read at most once per run. macOS prompts per item per process, so three
//! items read on every settings fetch meant a stack of password dialogs on every
//! launch. One item, cached, means at most one prompt — and none at all unless
//! something actually needs a token.

use std::collections::HashMap;

use parking_lot::Mutex;
use std::sync::OnceLock;

use crate::error::Result;

/// The release build's identifier, and the service its tokens were saved under.
const SERVICE: &str = "eu.codevillain.villain-layer";
static SERVICE_NAME: OnceLock<String> = OnceLock::new();

/// Keep tokens under this build's own identifier. The dev build has its own
/// config for the same reason: sharing one keychain item with the installed
/// app, each wrote back the whole bundle it had cached, and whichever wrote
/// last erased a token the other had just saved.
pub fn use_service(identifier: &str) {
    let _ = SERVICE_NAME.set(identifier.to_string());
}

fn service() -> &'static str {
    SERVICE_NAME.get().map(String::as_str).unwrap_or(SERVICE)
}
/// The single item holding every token, as a JSON object.
const BUNDLE: &str = "tokens";

pub const JIRA: &str = "jira-token";
pub const GITHUB: &str = "github-token";
/// Notifications' own Slack token, from before they were posted by the bot
/// (§24). Read only to forget it: `forget_old_slack`.
pub const SLACK: &str = "slack-token";
pub const GRAFANA: &str = "grafana-token";
/// A PostHog personal API key (`phx_`), read-only scopes (SIG-2).
pub const POSTHOG: &str = "posthog-key";
/// The Slack bot's own bot token (`xoxb-`), which notifications post with
/// too, and its app-level token (`xapp-`, which only opens the Socket Mode
/// connection) (§24).
pub const SLACK_BOT: &str = "slack-bot-token";
pub const SLACK_BOT_APP: &str = "slack-bot-app-token";

/// The session a workspace on a server signed in with (PROF-16).
pub const SESSION: &str = "layer-session";

/// Where a saved browser sign-in's password is kept (BRW-18).
pub fn sign_in_key(id: &str) -> String {
    format!("browser-sign-in-{id}")
}

/// The v1 layout: one keychain item per integration.
const LEGACY: [&str; 3] = [JIRA, GITHUB, SLACK];

type Bundle = HashMap<String, String>;

static CACHE: OnceLock<Mutex<Option<Bundle>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<Bundle>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

fn entry(account: &str) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(service(), account)?)
}

fn read_item(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write_item(account: &str, value: &str) -> Result<()> {
    entry(account)?.set_password(value)?;
    Ok(())
}

fn delete_item(account: &str) -> Result<()> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Read the bundle, falling back to a one-time migration of the v1 per-service
/// items. Cached for the life of the process.
///
/// The keychain is read outside the cache's lock. On an ad hoc build macOS
/// shows a prompt there and waits for an answer; with the lock held, every
/// worker that needed any token waited behind it, the MCP server's too.
fn load() -> Result<Bundle> {
    if let Some(bundle) = cache().lock().as_ref() {
        return Ok(bundle.clone());
    }
    // Tests keep the bundle in memory: a test run must not read, prompt
    // for or write the keychain the user's own tokens are in.
    if cfg!(test) {
        *cache().lock() = Some(Bundle::new());
        return Ok(Bundle::new());
    }

    let bundle = read_bundle()?;
    // Two first readers may both have asked the keychain; the first answer
    // stays, so a `set` that landed in between is not overwritten.
    Ok(cache().lock().get_or_insert(bundle).clone())
}

fn read_bundle() -> Result<Bundle> {
    Ok(match read_item(BUNDLE)? {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        None => {
            // Fold any v1 items into the bundle, then retire them. This is the
            // only time a launch can prompt more than once.
            let mut migrated = Bundle::new();
            for account in LEGACY {
                if let Ok(Some(value)) = read_item(account) {
                    migrated.insert(account.to_string(), value);
                }
            }
            if !migrated.is_empty() {
                write_item(BUNDLE, &serde_json::to_string(&migrated)?)?;
                for account in LEGACY {
                    let _ = delete_item(account);
                }
            }
            migrated
        }
    })
}

/// Read the keychain now, on a thread of its own, so the prompt (if any)
/// is answered once at startup and no tokio worker waits for it later.
// Called from the startup hook in lib.rs, which is another change's file.
#[allow(dead_code)]
pub fn warm() {
    if cfg!(test) {
        return;
    }
    std::thread::spawn(|| {
        let _ = load();
    });
}

fn store(bundle: Bundle) -> Result<()> {
    if cfg!(test) {
        *cache().lock() = Some(bundle);
        return Ok(());
    }
    if bundle.is_empty() {
        let _ = delete_item(BUNDLE);
    } else {
        write_item(BUNDLE, &serde_json::to_string(&bundle)?)?;
    }
    *cache().lock() = Some(bundle);
    Ok(())
}

/// Where a token's origin is kept in the bundle: not in the config, which a
/// workspace can change.
fn origin_key(key: &str) -> String {
    format!("{key}-origin")
}

/// The site the token under `key` was saved for, if it was recorded.
pub(crate) fn saved_for(key: &str) -> Option<String> {
    get(&origin_key(key)).ok().flatten()
}

/// Save a token together with the site it is for.
pub(crate) fn set_for(key: &str, secret: &str, url: &str) -> Result<()> {
    let _writing = WRITING.lock();
    let mut bundle = load()?;
    bundle.insert(key.to_string(), secret.to_string());
    match origin_of(url) {
        Some(origin) => bundle.insert(origin_key(key), origin),
        None => bundle.remove(&origin_key(key)),
    };
    store(bundle)
}

/// Fail unless the token under `key` may be sent to `url`. A token saved
/// before origins were kept is bound to `url` as it is now, once.
pub(crate) fn check_origin(key: &str, what: &str, url: &str) -> Result<()> {
    let recorded = saved_for(key);
    match binding(recorded.as_deref(), url) {
        Binding::Matches => Ok(()),
        Binding::Moved => Err(moved(what)),
        Binding::Record(origin) => {
            if get(key)?.is_some() {
                let _writing = WRITING.lock();
                let mut bundle = load()?;
                bundle.entry(origin_key(key)).or_insert(origin);
                store(bundle)?;
            }
            Ok(())
        }
    }
}

/// The origin (scheme, host, port) of `url`, as a token is bound to it.
pub(crate) fn origin_of(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    url.host_str()?;
    Some(url.origin().ascii_serialization())
}

/// Whether a saved token may be sent to `current`, given the origin it was
/// saved for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    Matches,
    /// Saved before origins were recorded: `current` is taken as the one.
    Record(String),
    Moved,
}

pub(crate) fn binding(recorded: Option<&str>, current: &str) -> Binding {
    let Some(now) = origin_of(current) else { return Binding::Moved };
    match recorded {
        None => Binding::Record(now),
        Some(old) if origin_of(old).as_deref() == Some(now.as_str()) => Binding::Matches,
        Some(_) => Binding::Moved,
    }
}

/// The error for a token whose site changed under it (a workspace sets the
/// site's address): the token is not sent, the person enters it again.
pub(crate) fn moved(what: &str) -> crate::error::Error {
    crate::error::Error::Other(format!(
        "The {what} address changed. Connect {what} again in Settings and enter its token for the new site."
    ))
}

pub fn get(key: &str) -> Result<Option<String>> {
    Ok(load()?.get(key).cloned())
}

/// Held across a read-change-write of the bundle.
///
/// Every token is in one item, so a change is read, edit, write back — and
/// two at once, connecting Jira while GitHub reconnects, each wrote back the
/// bundle it had read, and whichever landed second erased the other token.
static WRITING: Mutex<()> = Mutex::new(());

pub fn set(key: &str, secret: &str) -> Result<()> {
    let _writing = WRITING.lock();
    let mut bundle = load()?;
    bundle.insert(key.to_string(), secret.to_string());
    store(bundle)
}

/// Drop the token notifications had before the bot posted them. Their
/// channel and switches stay in the config and go on under the bot. Called
/// where the bundle is read anyway, so it never adds a keychain prompt.
pub fn forget_old_slack() -> Result<()> {
    if get(SLACK)?.is_some() {
        delete(SLACK)?;
    }
    Ok(())
}

pub fn delete(key: &str) -> Result<()> {
    let _writing = WRITING.lock();
    let mut bundle = load()?;
    bundle.remove(key);
    bundle.remove(&origin_key(key));
    store(bundle)
}

/// The original binding in config is fixed before workspace settings arrive.
/// Moving its token within the bundle is atomic and safe to retry.
pub(crate) fn migrate_github(key: &str) -> Result<Option<String>> {
    if let Some(token) = get(key)? {
        return Ok(Some(token));
    }
    let _writing = WRITING.lock();
    let mut bundle = load()?;
    if let Some(token) = bundle.get(key) {
        return Ok(Some(token.clone()));
    }
    let Some(token) = bundle.remove(GITHUB) else { return Ok(None) };
    bundle.insert(key.to_string(), token.clone());
    store(bundle)?;
    Ok(Some(token))
}

pub(crate) fn forget_github(key: &str, legacy: bool) -> Result<()> {
    let _writing = WRITING.lock();
    let mut bundle = load()?;
    let mut changed = bundle.remove(key).is_some();
    if legacy {
        changed |= bundle.remove(GITHUB).is_some();
    }
    if changed {
        store(bundle)?;
    }
    Ok(())
}

/// Delete every token saved under `service`: another profile's, as it is
/// deleted (PROF-9).
pub fn forget_service(service: &str) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    match keyring::Entry::new(service, BUNDLE)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Save `secret` under `key` in another profile's own item: a workspace
/// opened from this window keeps the session it signed in with (PROF-16).
/// The item is new, so nothing in it is lost.
pub fn seed(service: &str, key: &str, secret: &str) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let item = keyring::Entry::new(service, BUNDLE)?;
    let mut bundle: Bundle = match item.get_password() {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(keyring::Error::NoEntry) => Bundle::new(),
        Err(e) => return Err(e.into()),
    };
    bundle.insert(key.to_string(), secret.to_string());
    item.set_password(&serde_json::to_string(&bundle)?)?;
    Ok(())
}

/// Copy the tokens `from`, another identifier, saved into this build's own
/// item, unless this build has one already (DISK-4). Reading another
/// identifier's item is what prompts, once.
pub fn adopt(from: &str) -> Result<()> {
    let _writing = WRITING.lock();
    if read_item(BUNDLE)?.is_some() {
        return Ok(());
    }
    let saved = match keyring::Entry::new(from, BUNDLE)?.get_password() {
        Ok(v) => v,
        Err(keyring::Error::NoEntry) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    write_item(BUNDLE, &saved)?;
    *cache().lock() = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_sent_only_to_the_origin_it_was_saved_for() {
        let saved = Some("https://acme.atlassian.net");
        assert_eq!(binding(saved, "https://acme.atlassian.net"), Binding::Matches);
        assert_eq!(binding(saved, "https://ACME.atlassian.net/"), Binding::Matches);
        assert_eq!(binding(saved, "https://evil.example"), Binding::Moved);
        assert_eq!(binding(saved, "http://acme.atlassian.net"), Binding::Moved);
        assert_eq!(binding(saved, "https://acme.atlassian.net:8443"), Binding::Moved);
    }

    #[test]
    fn a_token_saved_before_origins_were_kept_binds_to_the_address_it_has_now() {
        assert_eq!(binding(None, "https://acme.atlassian.net/"), Binding::Record("https://acme.atlassian.net".into()));
        assert_eq!(binding(None, "not a url"), Binding::Moved);
    }

    #[test]
    fn a_synced_site_change_does_not_get_the_saved_token() {
        set_for("test-origin-token", "secret", "https://acme.atlassian.net").unwrap();
        assert!(check_origin("test-origin-token", "Jira", "https://acme.atlassian.net").is_ok());
        assert!(check_origin("test-origin-token", "Jira", "https://evil.example").is_err());
        delete("test-origin-token").unwrap();
        assert_eq!(saved_for("test-origin-token"), None);
    }

    #[test]
    fn a_token_saved_before_origins_were_kept_is_bound_on_first_use() {
        set("test-old-token", "secret").unwrap();
        assert!(check_origin("test-old-token", "Grafana", "https://acme.grafana.net").is_ok());
        assert_eq!(saved_for("test-old-token").as_deref(), Some("https://acme.grafana.net"));
        assert!(check_origin("test-old-token", "Grafana", "https://evil.example").is_err());
        delete("test-old-token").unwrap();
    }
}
