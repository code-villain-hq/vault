//! One run of Layer's review (§30): what it is given, the read-only copies
//! it reads, its three stages and a verifier per finding. The model is a
//! closure (`Runner`), so the tests run it with a fake one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::config::Task;
use crate::error::{Error, Result};
use crate::git;
use crate::oneshot::{oneshot_watched, Oneshot};

use super::review::{
    self, Action, Check, Checking, Report, ReviewFinding, ReviewRecord, ReviewedRepo, Trigger, AUTO_LIMIT,
};
use super::review_prompts::{self as prompts, Said};
use super::AppState;

mod guidance;
mod ids;
use ids::{assign_ids, carry_disputes};

/// Which model a run asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Model {
    Review,
    Verify,
}

/// One model call: a prompt in, the answer out, in `cwd`, saying each file
/// it reads or searches as it goes.
pub(crate) type Runner<'a> = dyn Fn(&Path, Model, &str, &dyn Fn(Action)) -> Result<String> + Sync + 'a;

const COPYING: &str = "Copying the branch";
const TICKET: &str = "Reading the ticket";
const ACROSS: &str = "Across repositories";
const CHECKING: &str = "Checking findings";

fn reviewing(repo: &str) -> String {
    format!("Reviewing {repo}")
}

fn findings_note(n: usize) -> String {
    match n {
        0 => "nothing found".into(),
        1 => "1 finding".into(),
        n => format!("{n} findings"),
    }
}

/// Verifiers at once (REVW-6).
const VERIFIERS: usize = 4;
/// The patch a stage is given, per repository; it reads the rest itself.
const PATCH_CAP: usize = 60_000;
const TICKET_CAP: usize = 30_000;
/// Left out of the patch: generated, long, and read by the risk floor.
const NOT_IN_PATCH: &[&str] = &[":!*.lock", ":!package-lock.json", ":!go.sum", ":!*.min.js", ":!*.snap"];
/// The reviewer's instructions in a copy are the branch point's (REVW-4).
const INSTRUCTION_FILES: &[&str] = &["CLAUDE.md", "AGENTS.md", "GEMINI.md", "CLAUDE.local.md"];

/// One repository's committed work.
pub(crate) struct RepoInput {
    pub checkout_id: String,
    pub repo: String,
    pub dir: PathBuf,
    pub from: String,
    pub to: String,
    pub touched: Vec<git::Touched>,
    pub patch: String,
    /// What it wrote for other review tools (REVW-25).
    pub guidance: String,
}

/// Everything a review needs, read from the task before it starts.
pub(crate) struct Inputs {
    pub branch: String,
    /// TICKET.md and the spec's Markdown, for S-1; empty when there is none.
    pub ticket: String,
    pub repos: Vec<RepoInput>,
    pub earlier: Option<ReviewRecord>,
}

/// What `start` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    Started,
    /// One is running already.
    Running,
    /// No repository has commits since its branch point.
    Nothing,
    /// The automatic reviews ran out; Review on the tab runs the next.
    Held,
}

fn cap(text: String, max: usize, what: &str) -> String {
    if text.len() <= max {
        return text;
    }
    let mut at = max;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    format!("{}\n[… {what} cut here; read the files for the rest]", &text[..at])
}

/// The spec's Markdown files, at most `TICKET_CAP` in all.
fn spec_text(dir: &Path) -> String {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                found.push(p);
            }
        }
    }
    found.sort();
    let mut out = String::new();
    for p in found {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let rel = p.strip_prefix(dir).unwrap_or(&p).display().to_string();
        out.push_str(&format!("\n## spec/{rel}\n\n{text}\n"));
        if out.len() > TICKET_CAP {
            break;
        }
    }
    out
}

/// What the task gives a review: each repository's commits since its
/// branch point (REVW-2), the ticket and the spec (REVW-3).
pub(crate) fn gather(state: &AppState, task: &Task) -> Result<Inputs> {
    let mut repos = Vec::new();
    for checkout in state.config.checkouts_of(&task.id) {
        let dir = PathBuf::from(&checkout.path);
        let Ok(to) = git::head_commit(&dir) else { continue };
        let from = git::baseline(&dir, &checkout.base, checkout.base_commit.as_deref());
        if git::commits_between(&dir, &from, &to) == 0 {
            continue;
        }
        let touched = git::touched_between(&dir, &from, &to)?;
        let patch = cap(git::patch_between(&dir, &from, &to, NOT_IN_PATCH)?, PATCH_CAP, "patch");
        let repo = state.config.project(&checkout.project_id).map(|p| p.name).unwrap_or_else(|_| checkout.id.clone());
        let guidance = guidance::read(&dir, &from, &touched);
        repos.push(RepoInput { checkout_id: checkout.id.clone(), repo, dir, from, to, touched, patch, guidance });
    }
    let mut ticket = super::agent_file_dir(state, task)
        .and_then(|d| std::fs::read_to_string(d.join(super::task_context::TICKET_FILE)).ok())
        .unwrap_or_default();
    ticket.push_str(&spec_text(&super::spec_copy::spec_dir(state, task)));
    Ok(Inputs {
        branch: task.branch.clone(),
        ticket: cap(ticket, TICKET_CAP, "ticket"),
        repos,
        earlier: review::load(&review::reviews_dir(state, task)),
    })
}

/// A folder name for a repository's copy: its name, made safe, and unique.
fn folder_names(repos: &[RepoInput]) -> Vec<String> {
    let mut seen = HashSet::new();
    repos
        .iter()
        .map(|r| {
            let base: String = r
                .repo
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
                .collect();
            let base = if base.trim_matches('-').is_empty() { "repo".to_string() } else { base };
            let mut name = base.clone();
            let mut n = 2;
            while !seen.insert(name.clone()) {
                name = format!("{base}-{n}");
                n += 1;
            }
            name
        })
        .collect()
}

/// The copy of a repository at its reviewed commit, with nothing the branch
/// wrote that would instruct the reviewer (REVW-4). Returns the instruction
/// files it holds back at the branch point, which the reviewer is told of.
fn make_copy(r: &RepoInput, into: &Path) -> Result<Vec<String>> {
    git::export_tree(&r.dir, &r.to, into)?;
    let _ = std::fs::remove_dir_all(into.join(".claude"));
    let mut held = Vec::new();
    for t in &r.touched {
        let name = t.path.rsplit('/').next().unwrap_or_default();
        if t.path.starts_with(".claude/") || t.path.contains("/.claude/") {
            continue; // the folder is gone already, nested ones below
        }
        if !INSTRUCTION_FILES.contains(&name) || t.path.contains("..") {
            continue;
        }
        let at = into.join(&t.path);
        match git::text_at(&r.dir, &r.from, &t.path) {
            Some(before) => std::fs::write(&at, before)?,
            None => {
                let _ = std::fs::remove_file(&at);
            }
        }
        held.push(t.path.clone());
    }
    // A `.claude/` deeper down, which Claude Code would also read.
    for t in &r.touched {
        if let Some(i) = t.path.find("/.claude/") {
            let _ = std::fs::remove_dir_all(into.join(&t.path[..i + 8]));
        }
    }
    Ok(held)
}

/// The review of `inputs`, with copies under `work`. Returns the record and
/// the brief the stages were given. A stage that fails is named in the
/// record's error; what the others found is kept.
pub(crate) fn run(inputs: &Inputs, work: &Path, runner: &Runner, report: &dyn Report) -> (ReviewRecord, String) {
    let mut errors: Vec<String> = Vec::new();
    let mut record = ReviewRecord::default();
    let has_ticket = !inputs.ticket.trim().is_empty();
    let mut plan = vec![COPYING.to_string()];
    if has_ticket {
        plan.push(TICKET.into());
    }
    plan.extend(inputs.repos.iter().map(|r| reviewing(&r.repo)));
    if inputs.repos.len() > 1 {
        plan.push(ACROSS.into());
    }
    plan.push(CHECKING.into());
    report.plan(plan);

    report.start(COPYING);
    let names = folder_names(&inputs.repos);
    let mut copies: Vec<Option<PathBuf>> = Vec::new();
    // Per repository, the files its copy holds at the branch point.
    let mut held: Vec<Vec<String>> = Vec::new();
    for (r, name) in inputs.repos.iter().zip(&names) {
        let into = work.join(name);
        match make_copy(r, &into) {
            Ok(files) => {
                copies.push(Some(into));
                held.push(files);
            }
            Err(e) => {
                errors.push(format!("{}: could not copy the commit: {e}", r.repo));
                copies.push(None);
                held.push(Vec::new());
            }
        }
    }
    report.end(COPYING, "");

    // S-1: the requirements.
    let brief = if has_ticket {
        report.start(TICKET);
        let said = |a: Action| report.action(TICKET, a);
        let brief = match runner(work, Model::Review, &prompts::brief_prompt(&inputs.ticket), &said) {
            Ok(list) if !list.trim().is_empty() => list.trim().to_string(),
            Ok(_) | Err(_) => {
                errors.push("the ticket could not be read into requirements; the stages got it as written".into());
                inputs.ticket.clone()
            }
        };
        report.end(TICKET, "");
        brief
    } else {
        "No ticket or spec. Judge the change as code, and by what its commits say it does.".to_string()
    };

    // S-2, each repository at once; then S-3 across them.
    let earlier = inputs.earlier.as_ref();
    let said: Vec<(String, Result<Said>)> = std::thread::scope(|s| {
        let handles: Vec<_> = inputs
            .repos
            .iter()
            .zip(&copies)
            .zip(&names)
            .zip(&held)
            .filter_map(|(((r, copy), name), held)| {
                let copy = copy.as_ref()?;
                let brief = &brief;
                Some((
                    r.repo.clone(),
                    s.spawn(move || {
                        let step = reviewing(&r.repo);
                        report.start(&step);
                        let prompt = prompts::repo_prompt(
                            name,
                            &inputs.branch,
                            brief,
                            &r.patch,
                            &r.guidance,
                            held,
                            &prompts::earlier_of(earlier, Some(&r.repo)),
                        );
                        let said = |a: Action| report.action(&step, a);
                        let read = runner(copy, Model::Review, &prompt, &said).and_then(|answer| {
                            prompts::parse_review(&answer, Some(&r.repo))
                                .ok_or_else(|| Error::Other("its answer held no findings to read".into()))
                        });
                        let note = read.as_ref().map(|s| findings_note(s.found.len()));
                        report.end(&step, note.as_deref().unwrap_or("failed"));
                        read
                    }),
                ))
            })
            .collect();
        handles
            .into_iter()
            .map(|(repo, h)| (repo, h.join().unwrap_or_else(|_| Err(Error::Other("the reviewer stopped".into())))))
            .collect()
    });
    let mut found = Vec::new();
    let mut parts = Vec::new();
    let mut risk = review::Risk::Unknown;
    for (repo, s) in said {
        match s {
            Ok(s) => {
                parts.extend(s.part((inputs.repos.len() > 1).then_some(repo.as_str())));
                risk = risk.at_least(s.risk);
                found.extend(s.found);
            }
            Err(e) => errors.push(format!("{repo}: {e}")),
        }
    }
    let reviewed: Vec<(String, String)> = inputs
        .repos
        .iter()
        .zip(&copies)
        .zip(&names)
        .filter(|((_, c), _)| c.is_some())
        .map(|((r, _), name)| (name.clone(), r.patch.clone()))
        .collect();
    // From the folder that holds every copy, each held file is under its copy's.
    let held_in_work: Vec<String> =
        names.iter().zip(&held).flat_map(|(name, files)| files.iter().map(move |f| format!("{name}/{f}"))).collect();
    if reviewed.len() > 1 {
        report.start(ACROSS);
        let prompt = prompts::cross_prompt(
            &inputs.branch,
            &brief,
            &reviewed,
            &held_in_work,
            &prompts::earlier_of(earlier, None).into_iter().filter(|f| f.repo.is_none()).collect::<Vec<_>>(),
        );
        let said = |a: Action| report.action(ACROSS, a);
        let answer = runner(work, Model::Review, &prompt, &said).map(|a| prompts::parse_review(&a, None));
        let note = match &answer {
            Ok(Some(s)) => findings_note(s.found.len()),
            _ => "failed".into(),
        };
        report.end(ACROSS, &note);
        match answer {
            Ok(Some(s)) => {
                risk = risk.at_least(s.risk);
                // A finding named by its folder belongs to that repository.
                found.extend(s.found.into_iter().map(|mut f| {
                    f.finding.repo = f
                        .finding
                        .repo
                        .as_ref()
                        .and_then(|n| names.iter().position(|x| x == n))
                        .map(|i| inputs.repos[i].repo.clone())
                        .or(f.finding.repo);
                    f
                }));
            }
            Ok(None) => errors.push("across the repositories: its answer held no findings to read".into()),
            Err(e) => errors.push(format!("across the repositories: {e}")),
        }
    }

    let mut findings = assign_ids(found, earlier);
    carry_disputes(&mut findings, earlier);
    for f in &mut findings {
        let input = f.repo.as_ref().and_then(|name| inputs.repos.iter().find(|r| &r.repo == name));
        f.pre_existing = match input {
            Some(r) => !f.file.is_empty() && !r.touched.iter().any(|t| t.path == f.file),
            None => false,
        };
    }
    let held = Held { per_repo: &held, in_work: &held_in_work };
    verify(&mut findings, &inputs.repos, &copies, &held, work, &brief, runner, report);

    // Disproved after the agent disputed it: the verifier agreed with the agent.
    record.agreed = findings
        .iter()
        .filter(|f| f.check == Check::Rejected && f.disputed_before.is_some())
        .map(|f| f.title.clone())
        .collect();
    record.rejected =
        findings.iter().filter(|f| f.check == Check::Rejected && f.disputed_before.is_none()).count() as u32;
    findings.retain(|f| f.check != Check::Rejected);
    findings.sort_by_key(|f| std::cmp::Reverse(f.tier.rank()));
    if let Some(earlier) = earlier {
        record.fixed = earlier
            .findings
            .iter()
            .filter(|old| !old.dismissed && !findings.iter().any(|f| f.id == old.id))
            .map(|old| old.title.clone())
            .collect();
        let gone = |old: &&ReviewFinding| old.wants_work() && !findings.iter().any(|f| f.id == old.id);
        record.fixed_total = earlier.fixed_total + earlier.findings.iter().filter(gone).count() as u32;
        record.dismissed = review::carry_dismissals(&mut findings, &earlier.dismissed);
    }
    let touched: Vec<(String, Vec<git::Touched>)> =
        inputs.repos.iter().map(|r| (r.repo.clone(), r.touched.clone())).collect();
    let (floor, why) = review::risk_floor(&touched);
    record.risk = risk.at_least(floor);
    record.risk_why = why;
    record.summary = review::summary_text(&parts);
    record.parts = parts;
    record.repos = inputs
        .repos
        .iter()
        .zip(&copies)
        .filter(|(_, c)| c.is_some())
        .map(|(r, _)| ReviewedRepo {
            checkout_id: r.checkout_id.clone(),
            repo: r.repo.clone(),
            from: r.from.clone(),
            to: r.to.clone(),
            files: r.touched.len() as u32,
            added: r.touched.iter().map(|t| t.added).sum(),
            removed: r.touched.iter().map(|t| t.removed).sum(),
        })
        .collect();
    record.findings = findings;
    record.error = (!errors.is_empty()).then(|| errors.join("; "));
    (record, brief)
}

/// The instruction files the copies hold at the branch point: per
/// repository, and as seen from the folder that holds them all.
struct Held<'a> {
    per_repo: &'a [Vec<String>],
    in_work: &'a [String],
}

/// A verifier for each finding, highest tier first, `VERIFIERS` at a time.
#[allow(clippy::too_many_arguments)] // one call site; a struct would only rename them
fn verify(
    findings: &mut [ReviewFinding],
    repos: &[RepoInput],
    copies: &[Option<PathBuf>],
    held: &Held,
    work: &Path,
    brief: &str,
    runner: &Runner,
    report: &dyn Report,
) {
    let mut order: Vec<usize> = (0..findings.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(findings[i].tier.rank()));
    let next = AtomicUsize::new(0);
    report.start(CHECKING);
    report.checks(
        order
            .iter()
            .map(|&i| Checking { tier: findings[i].tier, title: findings[i].title.clone(), check: None })
            .collect(),
    );
    let snapshot: Vec<ReviewFinding> = findings.to_vec();
    let none = String::new();
    let results: Vec<(usize, Check, String)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..VERIFIERS.min(order.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let n = next.fetch_add(1, Ordering::SeqCst);
                        let Some(&i) = order.get(n) else { break };
                        let f = &snapshot[i];
                        let at =
                            f.repo.as_ref().and_then(|name| repos.iter().position(|r| &r.repo == name)).and_then(|k| {
                                Some((copies[k].clone()?, held.per_repo[k].as_slice(), &repos[k].guidance))
                            });
                        let (cwd, held, guidance) = at.unwrap_or_else(|| (work.to_path_buf(), held.in_work, &none));
                        // The verifiers' reads are many and short; only their answers show.
                        let quiet = |_: Action| {};
                        let (check, note) = match runner(
                            &cwd,
                            Model::Verify,
                            &prompts::verify_prompt(f, brief, held, guidance),
                            &quiet,
                        ) {
                            Ok(answer) => prompts::parse_verdict(&answer),
                            Err(_) => (Check::Unverified, String::new()),
                        };
                        report.checked(n, check);
                        out.push((i, check, note));
                    }
                    out
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    for (i, check, note) in results {
        findings[i].check = check;
        findings[i].check_note = note;
    }
    let kept = findings.iter().filter(|f| f.check != Check::Rejected).count();
    let note =
        if findings.is_empty() { "nothing to check".into() } else { format!("{kept} of {} kept", findings.len()) };
    report.end(CHECKING, &note);
}

/// Start a review of `task_id` on its own thread (REVW-12, REVW-13). Call
/// it off the async runtime: it reads git before it returns.
pub(crate) fn start(app: &AppHandle, task_id: &str, trigger: Trigger) -> Result<Start> {
    let state = app.state::<AppState>();
    let task = state.config.task(task_id)?;
    super::pr_task::not_a_review(&task, "reviewed by Layer")?;
    let dir = review::reviews_dir(&state, &task);
    let auto_runs = match (trigger, review::load(&dir)) {
        (Trigger::User, _) => 0,
        (_, Some(r)) if r.auto_runs >= AUTO_LIMIT => return Ok(Start::Held),
        (_, Some(r)) => r.auto_runs + 1,
        (_, None) => 1,
    };
    let started_ms = review::now_ms();
    if !review::begin(task_id, started_ms, trigger == Trigger::Push) {
        return Ok(Start::Running);
    }
    let inputs = match gather(&state, &task) {
        Ok(i) if i.repos.is_empty() => {
            review::end(task_id);
            return Ok(Start::Nothing);
        }
        Ok(i) => i,
        Err(e) => {
            review::end(task_id);
            return Err(e);
        }
    };
    review::mark_running(&dir);
    review::changed(app, task_id);
    super::review_pr::publish_later(app, task_id);
    let (app, id) = (app.clone(), task_id.to_string());
    std::thread::spawn(move || {
        let mut record = finish(&app, &id, &inputs, &dir, &task);
        record.started_ms = started_ms;
        record.finished_ms = review::now_ms();
        record.trigger = trigger;
        record.auto_runs = auto_runs;
        if let Err(e) = review::save(&dir, &task, &record) {
            eprintln!("villain-layer: review of {id} could not be saved: {e}");
        }
        review::unmark_running(&dir);
        let pushed = review::end(&id);
        review::changed(&app, &id);
        super::review_pr::after_review(&app, &id, pushed);
    });
    Ok(Start::Started)
}

/// The run, with Claude Code as the model, in a folder of its own that is
/// removed after.
fn finish(app: &AppHandle, id: &str, inputs: &Inputs, dir: &Path, task: &Task) -> ReviewRecord {
    let Some(program) = crate::shellenv::which("claude") else {
        return ReviewRecord { error: Some("claude is not on your PATH".into()), ..Default::default() };
    };
    let work = std::env::temp_dir().join("villain-layer-review").join(uuid::Uuid::new_v4().to_string());
    if let Err(e) = std::fs::create_dir_all(&work) {
        return ReviewRecord {
            error: Some(format!("could not make a folder for the review: {e}")),
            ..Default::default()
        };
    }
    let runner = |cwd: &Path, model: Model, prompt: &str, said: &dyn Fn(Action)| {
        let how = Oneshot {
            model: if model == Model::Review { "opus" } else { "sonnet" },
            read: true,
            think: true,
            user_settings_only: true,
        };
        let on_tool = |tool: &str, input: &serde_json::Value| said(review::action_of(tool, input, cwd));
        oneshot_watched(&program, cwd, how, prompt, |_| {}, on_tool)
    };
    let (record, brief) = run(inputs, &work, &runner, &review::Live { app, id });
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::create_dir_all(dir).and_then(|_| {
        std::fs::write(dir.join("BRIEF.md"), format!("# What Layer's reviewer was given: {}\n\n{brief}\n", task.name))
    });
    record
}

#[cfg(test)]
mod tests;
