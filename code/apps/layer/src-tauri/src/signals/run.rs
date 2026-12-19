//! The reader: every 5 minutes while the app runs, and on Refresh (SIG-5).
//! Never a timer in the window, which macOS throttles while it is hidden.

use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use super::read::{self, FIRST_READ_MS};
use super::{decide, posthog, Kept, Release, SignalKind, Signals, SourceRead, State, DAY_MS, HOUR_MS};
use crate::commands::{blocking, grafana_client, posthog_client, AppState};
use crate::config::SignalSource;
use crate::error::{Error, Result};
use crate::integrations::grafana::Grafana;
use crate::integrations::posthog::Posthog;

const EVERY: Duration = Duration::from_secs(300);
/// History queries one read asks at most; the rest wait for the next.
const HISTORIES: usize = 30;

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            read_all(&app).await;
            let signals = app.state::<Signals>();
            tokio::select! {
                _ = tokio::time::sleep(EVERY) => {}
                _ = signals.wake.notified() => {}
            }
        }
    });
}

/// Each repository's environments that say where their problems are: by
/// project id, its copy of the repository, and the source.
fn sources(state: &AppState) -> Vec<(String, std::path::PathBuf, SignalSource)> {
    state.config.with(|c| {
        c.projects.iter().flat_map(|p| p.signals.iter().map(move |s| (p.id.clone(), p.repo(), s.clone()))).collect()
    })
}

/// The Loki datasource Signals reads: the one chosen in Settings → Logs, or
/// the only one there is.
pub(crate) async fn datasource(client: &Grafana, chosen: Option<String>) -> Result<String> {
    if let Some(uid) = chosen {
        return Ok(uid);
    }
    let loki: Vec<_> = client.datasources().await?.into_iter().filter(|d| d.kind == "loki").collect();
    match loki.as_slice() {
        [one] => Ok(one.uid.clone()),
        [] => Err(Error::Other("This Grafana has no Loki datasource the token can see.".into())),
        _ => Err(Error::Other("Choose which Loki datasource holds your services' logs in Settings → Logs.".into())),
    }
}

async fn read_all(app: &AppHandle) {
    let state = app.state::<AppState>();
    let signals = app.state::<Signals>();
    let sources = sources(&state);
    let now = code_villain_time::Timestamp::now().as_millisecond();
    let (loki, from_posthog): (Vec<_>, Vec<_>) = sources.iter().cloned().partition(|s| s.2.kind == SignalKind::Loki);
    if !loki.is_empty() {
        match connect(&state).await {
            Ok((client, uid)) => {
                for (repo, _, src) in &loki {
                    read_one(&signals, &client, &uid, repo, src, now).await;
                }
                histories(&signals, &client, &uid, &loki).await;
            }
            Err(e) => fail_all(&signals, &loki, &e),
        }
    }
    if !from_posthog.is_empty() {
        match posthog_client(&state) {
            Ok(client) => {
                for (repo, _, src) in &from_posthog {
                    read_posthog(&signals, &client, repo, src, now).await;
                }
            }
            Err(e) => fail_all(&signals, &from_posthog, &e),
        }
    }
    if !sources.is_empty() {
        releases(app, &sources).await;
    }
    let live: Vec<(String, String)> = sources.iter().map(|(r, _, s)| (r.clone(), s.environment.clone())).collect();
    {
        let mut kept = signals.kept.lock();
        undismiss_spikes(&mut kept, now);
        kept.prune(now, &live);
        // An environment whose source changed keeps none of the old one's.
        kept.problems.retain(|_, p| {
            sources.iter().any(|(r, _, s)| *r == p.repo && s.environment == p.environment && s.kind == p.source)
        });
    }
    signals.save();
    let _ = app.emit("signals:changed", ());
}

async fn connect(state: &AppState) -> Result<(Grafana, String)> {
    let (client, cfg) = grafana_client(state)?;
    let uid = datasource(&client, cfg.datasource).await?;
    Ok((client, uid))
}

fn failed(source: &mut SourceRead, e: &Error) {
    source.error = Some(e.to_string());
    source.failures += 1;
}

fn fail_all(signals: &Signals, sources: &[(String, std::path::PathBuf, SignalSource)], e: &Error) {
    let mut kept = signals.kept.lock();
    for (repo, _, src) in sources {
        failed(read_of(&mut kept, repo, src), e);
    }
}

/// The read of one source, saying which kind it is.
fn read_of<'a>(kept: &'a mut Kept, repo: &str, src: &SignalSource) -> &'a mut SourceRead {
    let s = kept.source(repo, &src.environment);
    s.kind = src.kind;
    s
}

async fn read_posthog(signals: &Signals, client: &Posthog, repo: &str, src: &SignalSource, now: i64) {
    let got = posthog::read(client, src, now).await;
    let mut kept = signals.kept.lock();
    match got {
        Ok(found) => {
            let from = posthog::from_ms(now);
            let more = posthog::merge(&mut kept, repo, &src.environment, found, from);
            let s = read_of(&mut kept, repo, src);
            s.since = Some(s.since.unwrap_or(from));
            s.read_at = Some(now);
            s.error = None;
            s.failures = 0;
            s.more = more;
        }
        Err(e) => failed(read_of(&mut kept, repo, src), &e),
    }
}

async fn read_one(signals: &Signals, client: &Grafana, uid: &str, repo: &str, src: &SignalSource, now: i64) {
    let (expr, filtered) = read::query(&src.selector);
    let to_ns = now * 1_000_000;
    let from_ns = {
        let mut kept = signals.kept.lock();
        let s = read_of(&mut kept, repo, src);
        s.read_to_ns.max((now - FIRST_READ_MS) * 1_000_000)
    };
    let got = read::lines(client, uid, &expr, from_ns, to_ns).await;
    let mut kept = signals.kept.lock();
    match got {
        Ok((rows, more)) => {
            let (_, left_out) = read::merge(&mut kept, repo, &src.environment, &rows, filtered, now);
            let s = read_of(&mut kept, repo, src);
            s.since = Some(s.since.unwrap_or(from_ns / 1_000_000));
            s.read_to_ns = to_ns;
            s.read_at = Some(now);
            s.error = None;
            s.failures = 0;
            s.more = more || left_out;
        }
        Err(e) => failed(read_of(&mut kept, repo, src), &e),
    }
}

/// A problem still without Loki's own count: its id, needle and source's
/// selector, where the lines read end, and where the first read began.
struct Wanted {
    id: String,
    needle: Option<String>,
    selector: String,
    to: i64,
    since: Option<i64>,
}

/// Ask Loki for the hours of problems seen for the first time.
async fn histories(
    signals: &Signals,
    client: &Grafana,
    uid: &str,
    sources: &[(String, std::path::PathBuf, SignalSource)],
) {
    let wanted: Vec<Wanted> = {
        let kept = signals.kept.lock();
        kept.problems
            .values()
            .filter(|p| p.history_from.is_none() && p.source == SignalKind::Loki)
            .filter_map(|p| {
                let src = sources.iter().find(|(r, _, s)| *r == p.repo && s.environment == p.environment)?;
                let read = kept.sources.iter().find(|s| s.repo == p.repo && s.environment == p.environment)?;
                let to = read.read_to_ns / 1_000_000;
                Some(Wanted {
                    id: p.id.clone(),
                    needle: p.needle.clone(),
                    selector: src.2.selector.clone(),
                    to,
                    since: read.since,
                })
            })
            .take(HISTORIES)
            .collect()
    };
    for Wanted { id, needle, selector, to, since } in wanted {
        let from = read::history_from(to);
        let series = match &needle {
            Some(n) => {
                client
                    .metric_sum(
                        uid,
                        &read::history_query(&selector, n),
                        from * 1_000_000,
                        to * 1_000_000,
                        HOUR_MS / 1000,
                    )
                    .await
            }
            None => Ok(Vec::new()),
        };
        let mut kept = signals.kept.lock();
        let Some(p) = kept.problems.get_mut(&id) else { continue };
        match series {
            Ok(s) if !s.is_empty() => read::take_history(p, &s, from),
            // Nothing to find its lines by, or they were not found by it:
            // what is known is what this Mac has watched.
            Ok(_) => p.history_from = since.or(Some(to)),
            // Asked again on the next read.
            Err(e) => eprintln!("signals: no history for {id}: {e}"),
        }
    }
}

/// Each repository's releases, from its copy (SIG-8).
async fn releases(app: &AppHandle, sources: &[(String, std::path::PathBuf, SignalSource)]) {
    let mut repos: Vec<(String, std::path::PathBuf)> =
        sources.iter().map(|(r, dir, _)| (r.clone(), dir.clone())).collect();
    repos.dedup_by(|a, b| a.0 == b.0);
    let found = blocking(app.clone(), move |_| {
        Ok(repos
            .into_iter()
            .map(|(repo, dir)| {
                let tags = crate::git::release_tags(&dir)
                    .into_iter()
                    .map(|(tag, at)| Release { tag, at: at * 1000 })
                    .collect();
                (repo, tags)
            })
            .collect::<Vec<(String, Vec<Release>)>>())
    })
    .await;
    if let Ok(found) = found {
        let signals = app.state::<Signals>();
        let mut kept = signals.kept.lock();
        for (repo, tags) in found {
            kept.releases.insert(repo, tags);
        }
    }
}

/// A dismissed problem that spikes is back for good (SIG-11).
fn undismiss_spikes(kept: &mut Kept, now: i64) {
    let releases = kept.releases.clone();
    for p in kept.problems.values_mut().filter(|p| p.dismissed_at.is_some()) {
        let rel = releases.get(&p.repo).map(Vec::as_slice).unwrap_or_default();
        if decide(p, now, rel, DAY_MS).state == State::Spiking {
            p.dismissed_at = None;
            p.back_from_dismissed = true;
        }
    }
}
