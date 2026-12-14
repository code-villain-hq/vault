//! Locize: connecting a project, and the tools agents read and write its
//! translations with (LOC-1..4). The key never reaches an agent.

use serde_json::{json, Map, Value};
use tauri::{AppHandle, State};

use crate::config::LocizeConfig;
use crate::error::{Error, Result};
use crate::integrations::locize::{self, Locize};
use crate::mcp::{arg, confirm_prop, required, str_prop, tool};
use crate::secrets;

use super::AppState;

/// Most keys one read returns or one write sends, so a whole namespace
/// never fills an agent's context (LOC-2) or goes out in one blind write.
const KEYS_MAX: usize = 200;

/// The client and the project and version it works in.
fn client(state: &AppState, args: &Value) -> Result<(Locize, String, String)> {
    let cfg = state.config.read().locize.ok_or(Error::NotConfigured("Locize"))?;
    let key = secrets::get(secrets::LOCIZE)?.ok_or(Error::NotConfigured("Locize"))?;
    let version = arg(args, "version").map_or(cfg.version.clone(), str::to_string);
    Ok((Locize::new(&key), cfg.project_id, locize::version(&version)?.to_string()))
}

/// Connect a project, checking its languages before anything is saved
/// (LOC-1); answers how many it has.
#[tauri::command]
pub async fn locize_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    version: String,
    key: String,
) -> Result<usize> {
    let project = locize::project_id(&project_id)?.to_string();
    let version = if version.trim().is_empty() { "latest".to_string() } else { locize::version(&version)?.to_string() };
    let was = state.config.read().locize.map(|l| l.project_id);
    let key = {
        let typed = key;
        // The key goes only to Locize's API, wherever the project id is.
        let (url, same) = (locize::API.to_string(), was.map(|_| locize::API.to_string()));
        super::blocking(app.clone(), move |_| {
            super::stored_or(secrets::LOCIZE, &typed, "Locize", same.as_deref(), &url)
        })
        .await?
    };
    let languages = Locize::new(&key).languages(&project).await?;
    let count = languages.as_object().map_or(0, Map::len);
    if count == 0 {
        return Err(Error::Other("Locize shows that project no language. Check its id.".into()));
    }
    super::blocking(app, move |state| {
        secrets::set(secrets::LOCIZE, &key)?;
        state.config.update(|c| c.locize = Some(LocizeConfig { project_id: project, version }))
    })
    .await?;
    Ok(count)
}

pub fn locize_owns(name: &str) -> bool {
    name.starts_with("locize_")
}

pub fn locize_tools() -> Vec<Value> {
    let version = str_prop("The Locize version. Default: the one set in Settings → Logs (usually latest)");
    let lng = str_prop("Language code, such as en or de-DE");
    let ns = str_prop("Namespace, such as common");
    vec![
        tool(
            "locize_languages",
            "The languages of the Locize project the user connected to Layer, with the reference \
             language marked. Reads only.",
            json!({}),
            vec![],
        ),
        tool(
            "locize_get",
            "The translations of one namespace in one language from the connected Locize project, \
             as key → text, at most 200 keys (more: true says there are more; narrow with prefix). \
             Reads only.",
            json!({
                "language": lng,
                "namespace": ns,
                "prefix": str_prop("Only keys starting with this"),
                "version": version,
            }),
            vec!["language", "namespace"],
        ),
        tool(
            "locize_update",
            "Set translations in one namespace and language of the connected Locize project: \
             a new key is created, an existing one overwritten. At most 200 keys. This changes the \
             shared project, so ask the user first and set confirm. Not live until locize_publish.",
            json!({
                "language": lng,
                "namespace": ns,
                "keys": { "type": "object", "description": "key → text", "additionalProperties": { "type": "string" } },
                "version": version,
                "confirm": confirm_prop(),
            }),
            vec!["language", "namespace", "keys"],
        ),
        tool(
            "locize_publish",
            "Publish a version of the connected Locize project, so its translations go live. \
             Ask the user first and set confirm.",
            json!({ "version": version, "confirm": confirm_prop() }),
            vec![],
        ),
    ]
}

pub async fn locize_call(state: &AppState, name: &str, args: Value) -> Result<Value> {
    let (locize, project, version) = client(state, &args)?;
    match name {
        "locize_languages" => locize.languages(&project).await,
        "locize_get" => {
            let all =
                locize.get(&project, &version, required(&args, "language")?, required(&args, "namespace")?).await?;
            let prefix = arg(&args, "prefix").unwrap_or("");
            let mut keys: Vec<_> = all.into_iter().filter(|(k, _)| k.starts_with(prefix)).collect();
            keys.sort_by(|a, b| a.0.cmp(&b.0));
            let more = keys.len() > KEYS_MAX;
            keys.truncate(KEYS_MAX);
            Ok(
                json!({ "project": project, "version": version, "more": more, "keys": keys.into_iter().collect::<Map<_, _>>() }),
            )
        }
        "locize_update" => {
            let keys =
                args.get("keys").and_then(Value::as_object).ok_or_else(|| Error::Other("keys is required".into()))?;
            if keys.is_empty() || keys.len() > KEYS_MAX || keys.values().any(|v| !v.is_string()) {
                return Err(Error::Other(format!("Send 1 to {KEYS_MAX} keys, each with text.")));
            }
            locize
                .update(&project, &version, required(&args, "language")?, required(&args, "namespace")?, keys)
                .await?;
            Ok(json!({ "updated": keys.len(), "published": false }))
        }
        "locize_publish" => {
            locize.publish(&project, &version).await?;
            Ok(json!({ "published": version }))
        }
        other => Err(Error::NotFound(format!("tool {other}"))),
    }
}
