//! Facts about a repository's environment, learned for free from what its
//! sessions keep running into (ECON-4), after TokenEconomizer's
//! `microskills/envfacts.py` and `lifecycle.py`.
//!
//! An agent rediscovers the same thing by failing at it, session after
//! session: `pytest` is not installed but `uv run pytest` works, `ruff` is
//! not here at all, a host cannot be reached. When that recurs, it becomes
//! a one-line fact the next session starts with. Every string in a fact is
//! taken from the sessions; no model writes it.
//!
//! A fact is a candidate until 3 sessions confirm it, then active until
//! sessions contradict it. An active fact is given only while the failure
//! it prevents keeps occurring, or keeps being prevented, in at least 40%
//! of the sessions that exercise it (the firing gate). Forgetting one is
//! for good: it is never learned again.
//!
//! Ported: form repair, absent tool and boundary. Not yet: arg repair
//! (test labels), env value and empty probe.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::observe::{is_bare, tool_of, Intent, Observation, Outcome, Problem};

mod life;
use life::Verdict;
pub(crate) use life::{Life, State};

/// Form repair: sessions in a row whose bare form ran the tests before
/// one counts as a contradiction. One session whose tests needed none of
/// the missing packages is not a fixed environment.
const CONTRADICT_STREAK: u32 = 2;
/// Facts given per repository, and their characters (ECON-4).
pub(crate) const MAX_FACTS: usize = 20;
pub(crate) const MAX_CHARS: usize = 1_500;

/// Words that would turn a fact into completion or verification advice.
static LINT: LazyLock<Regex> = LazyLock::new(|| {
    // guard: allow panic — a literal pattern, built by `a_fact_that_reads_as_advice_is_never_given`.
    Regex::new(r"(?i)\b(skip|no need|don'?t|do not|stop|done|completed?|finish(?:ed)?|verify|verification|instead of (?:running|testing))\b")
        .expect("a literal pattern")
});

/// What a fact says, by family.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "family", rename_all = "snake_case")]
pub(crate) enum Claim {
    /// In one session, form `a` of an intent fails with an environment
    /// error and a later, fuller form works.
    FormRepair {
        intent: Intent,
        a: String,
        /// Sessions each working form worked in, as typed…
        #[serde(default)]
        b_counts: BTreeMap<String, u32>,
        /// …and sessions it failed in.
        #[serde(default)]
        b_fails: BTreeMap<String, u32>,
        #[serde(default)]
        errors: BTreeMap<Problem, u32>,
        #[serde(default)]
        contra_streak: u32,
    },
    /// A bare tool fails with command not found and no way of running it
    /// works here.
    AbsentTool { tool: String, intent: Intent },
    /// Every fetch from these hosts fails with a network error.
    Boundary {
        #[serde(default)]
        hosts: BTreeMap<String, u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fact {
    #[serde(flatten)]
    pub claim: Claim,
    #[serde(default)]
    pub life: Life,
    /// Unix milliseconds of the first session that showed it.
    #[serde(default)]
    pub since: i64,
}

impl Fact {
    fn new(claim: Claim, high: bool, at: i64) -> Self {
        Fact { claim, life: Life::new(high), since: at }
    }

    /// The working form a form repair names: the best record, sessions it
    /// worked in less sessions it failed in, preferring one that does not
    /// move the shell (`python tests/run.py` over `cd tests && python
    /// run.py`). None when none has a good record: then it says nothing.
    fn working_form(&self) -> Option<&str> {
        let Claim::FormRepair { b_counts, b_fails, .. } = &self.claim else { return None };
        let net: Vec<(&str, i64, u32)> = b_counts
            .iter()
            .filter_map(|(form, &n)| {
                let bad = b_fails.get(form).copied().unwrap_or(0);
                (n > bad).then(|| (form.as_str(), i64::from(n) - i64::from(bad), n))
            })
            .collect();
        let stays: Vec<&(&str, i64, u32)> = net.iter().filter(|(f, ..)| !moves_shell(f)).collect();
        let pool: Vec<&(&str, i64, u32)> = if stays.is_empty() { net.iter().collect() } else { stays };
        pool.into_iter().max_by_key(|(f, net, n)| (*net, *n, std::cmp::Reverse(*f))).map(|(f, ..)| *f)
    }

    /// The fact as the agent is told it; empty when it has nothing to say.
    pub(crate) fn text(&self) -> String {
        match &self.claim {
            Claim::FormRepair { a, errors, .. } => {
                let Some(b) = self.working_form() else { return String::new() };
                let error = errors.iter().max_by_key(|(p, n)| (**n, std::cmp::Reverse(**p))).map(|(p, _)| p.phrase());
                format!("{} fails here with {}; {} works.", usage(a), error.unwrap_or("an environment error"), usage(b))
            }
            Claim::AbsentTool { tool, .. } => {
                format!("`{tool} …` fails here with command not found, and no other way to run it has worked.")
            }
            Claim::Boundary { hosts } => {
                let mut by: Vec<(&String, &u32)> = hosts.iter().collect();
                by.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                let named: Vec<String> = by.into_iter().take(3).map(|(h, _)| h.clone()).collect();
                format!("Connections to {} fail here; nothing can be fetched from them.", join(&named))
            }
        }
    }

    fn order(&self) -> u8 {
        match self.claim {
            Claim::FormRepair { .. } => 0,
            Claim::AbsentTool { .. } => 1,
            Claim::Boundary { .. } => 2,
        }
    }
}

fn moves_shell(form: &str) -> bool {
    form.starts_with("cd ") && form.contains(" && ")
}

/// A form as a fact shows it. One that starts with `cd DIR &&` is shown as
/// a subshell: Claude Code's shell keeps its directory, so a bare `cd`
/// would leave every later command in DIR.
fn usage(form: &str) -> String {
    if moves_shell(form) {
        format!("`({form} …)`")
    } else {
        format!("`{form} …`")
    }
}

fn join(items: &[String]) -> String {
    match items {
        [] => "the hosts it tried".into(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub(crate) fn lint_ok(text: &str) -> bool {
    !LINT.is_match(text)
}

/// Words that run something rather than say how: `uv run` is no tool.
const RUN_WORDS: &[&str] = &[
    "run",
    "exec",
    "npx",
    "bunx",
    "uv",
    "uvx",
    "pipx",
    "poetry",
    "pipenv",
    "conda",
    "micromamba",
    "pixi",
    "-m",
    "python",
    "python3",
];

/// Can `form` stand in for the failing `a`? Another form, not one that
/// moves the shell, and outside test runs and builds not a bare one: only a
/// fuller spelling repairs a bare interpreter or package tool. A test run or
/// a build is repaired only by the same command started another way, every
/// word of it kept (`bunx biome` for `biome`). TokenEconomizer takes any
/// other test runner; in a repository of several languages that read
/// `cargo test` as the repair of `npx vitest`.
fn repairs(form: &str, a: &str, intent: Intent) -> bool {
    if form == a || moves_shell(form) {
        return false;
    }
    match intent {
        Intent::RunBuild | Intent::RunTests => {
            let ours: BTreeSet<&str> = form.split_whitespace().collect();
            a.split_whitespace().filter(|w| !RUN_WORDS.contains(w)).all(|w| ours.contains(w))
        }
        _ => !is_bare(form),
    }
}

/// A fact as Notes shows it (ECON-5).
#[derive(Clone, Debug, Serialize)]
pub struct LearnedFact {
    pub id: String,
    pub text: String,
    /// Given to new sessions now.
    pub given: bool,
    /// Sessions that showed it so far, of the 3 that make it a fact.
    pub confirmed: u32,
    /// Sessions where the failure occurred or was prevented, of those that
    /// did what it is about.
    pub fired: u32,
    pub exercised: u32,
    /// Unix milliseconds of the first session that showed it.
    pub since: i64,
}

/// One repository's facts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Facts {
    /// Sessions folded so far.
    #[serde(default)]
    pub sessions: u32,
    #[serde(default)]
    pub facts: BTreeMap<String, Fact>,
    /// Forgotten by someone (ECON-5), with what each said: never learned again.
    #[serde(default)]
    pub forgotten: BTreeMap<String, String>,
}

impl Facts {
    /// The facts to give the next session: active, past the firing gate
    /// and the lint, within the cap. By id, with their text.
    pub(crate) fn given(&self) -> Vec<(String, String)> {
        let mut ready: Vec<(&String, &Fact)> = self.facts.iter().filter(|(_, f)| f.life.given()).collect();
        ready.sort_by(|a, b| {
            (a.1.order(), b.1.life.firing_rate())
                .partial_cmp(&(b.1.order(), a.1.life.firing_rate()))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut chosen = Vec::new();
        let mut used = 0;
        for (id, fact) in ready {
            let text = fact.text();
            if text.is_empty() || !lint_ok(&text) || chosen.len() >= MAX_FACTS || used + text.len() > MAX_CHARS {
                continue;
            }
            used += text.len();
            chosen.push((id.clone(), text));
        }
        chosen
    }

    /// The facts worth showing: every one not retired that has something
    /// to say, given ones first.
    pub(crate) fn shown(&self) -> Vec<LearnedFact> {
        let given: BTreeSet<String> = self.given().into_iter().map(|(id, _)| id).collect();
        let mut shown: Vec<LearnedFact> = self
            .facts
            .iter()
            .filter(|(_, f)| f.life.state != State::Retired)
            .map(|(id, f)| LearnedFact {
                id: id.clone(),
                text: f.text(),
                given: given.contains(id),
                confirmed: u32::try_from(f.life.confirms.len()).unwrap_or(u32::MAX),
                fired: f.life.fired,
                exercised: f.life.exercised,
                since: f.since,
            })
            .filter(|f| !f.text.is_empty())
            .collect();
        shown.sort_by_key(|f| (!f.given, std::cmp::Reverse(f.confirmed), f.since));
        shown
    }

    /// Forget a fact for good. False when there is no such fact.
    pub(crate) fn forget(&mut self, id: &str) -> bool {
        let Some(fact) = self.facts.remove(id) else { return false };
        self.forgotten.insert(id.to_string(), fact.text());
        true
    }

    fn learn(&mut self, id: String, make: impl FnOnce() -> Fact) -> Option<&mut Fact> {
        if self.forgotten.contains_key(&id) {
            return None;
        }
        Some(self.facts.entry(id).or_insert_with(make))
    }

    /// Fold one session in: what it observed, and the facts it was given.
    pub(crate) fn after_session(&mut self, obs: &[Observation], given: &BTreeSet<String>, at: i64) {
        let now = self.sessions;
        self.sessions += 1;
        self.form_repair(obs, given, now, at);
        self.absent_tool(obs, given, now, at);
        self.boundary(obs, now, at);
    }

    fn form_repair(&mut self, obs: &[Observation], given: &BTreeSet<String>, now: u32, at: i64) {
        let of = |intent: Intent| obs.iter().filter(move |o| o.intent == intent);
        for intent in [Intent::RunInterpreter, Intent::RunTests, Intent::RunBuild, Intent::PackageTool] {
            // An explicit path or activation that fails is a missing
            // dependency, not a resolution problem: only a bare form of an
            // interpreter or package tool is repaired by a fuller one.
            // A form that moves the shell first is learned nowhere: Claude
            // Code's shell keeps its directory, so where `cd ../..` lands
            // differs from session to session.
            let fails = of(intent).filter(|o| {
                o.failed()
                    && !moves_shell(&o.form)
                    && (matches!(intent, Intent::RunTests | Intent::RunBuild) || is_bare(&o.form))
            });
            for a in fails {
                if !of(intent).any(|o| o.worked_as_typed() && o.call > a.call && repairs(&o.form, &a.form, intent)) {
                    continue;
                }
                let claim = Claim::FormRepair {
                    intent,
                    a: a.form.clone(),
                    b_counts: BTreeMap::new(),
                    b_fails: BTreeMap::new(),
                    errors: BTreeMap::new(),
                    contra_streak: 0,
                };
                let Some(fact) = self
                    .learn(format!("form_repair:{}:{}", intent_name(intent), a.form), || Fact::new(claim, false, at))
                else {
                    continue;
                };
                if let (Claim::FormRepair { errors, .. }, Outcome::Failed(p)) = (&mut fact.claim, a.outcome) {
                    *errors.entry(p).or_default() += 1;
                }
            }
            // A session is one piece of evidence per form: one messy
            // session cannot outvote several clean ones, and a form that
            // stops working stops being named. In the order they ran, so a
            // tie names the same form every time.
            let mut worked: Vec<&str> = Vec::new();
            for o in of(intent).filter(|o| o.worked_as_typed()) {
                if !worked.contains(&o.form.as_str()) {
                    worked.push(&o.form);
                }
            }
            let failed: BTreeSet<&str> = of(intent)
                .filter(|o| o.failed() && !o.env)
                .map(|o| o.form.as_str())
                .filter(|f| !worked.contains(f))
                .collect();
            for fact in self.facts.values_mut() {
                let Claim::FormRepair { intent: i, a, b_counts, b_fails, .. } = &mut fact.claim else { continue };
                if *i != intent {
                    continue;
                }
                for form in &worked {
                    if repairs(form, a, intent) {
                        *b_counts.entry((*form).to_string()).or_default() += 1;
                    }
                }
                for form in &failed {
                    if b_counts.contains_key(*form) {
                        *b_fails.entry((*form).to_string()).or_default() += 1;
                    }
                }
            }
        }
        for (id, fact) in &mut self.facts {
            let Claim::FormRepair { intent, a, b_counts, contra_streak, .. } = &mut fact.claim else { continue };
            let intent = *intent;
            let exercised = of(intent).next().is_some();
            let a_failed = of(intent).any(|o| o.form == *a && o.failed());
            let b_ran = of(intent).any(|o| {
                o.worked() && (b_counts.contains_key(&o.form) || (!is_bare(&o.form) && repairs(&o.form, a, intent)))
            });
            // The bare form ran the test runner or the build: a bare
            // interpreter that ran a one-liner says nothing.
            let runner = if intent == Intent::RunBuild { Intent::RunBuild } else { Intent::RunTests };
            let a_runner_ok = of(runner).any(|o| o.form == *a && o.worked());
            let fired = a_failed || (given.contains(id) && b_ran);
            let mut verdict = if a_failed || (b_ran && !a_runner_ok) {
                Some(Verdict::Confirm)
            } else if a_runner_ok {
                Some(Verdict::Contradict)
            } else {
                None
            };
            if exercised {
                *contra_streak = if verdict == Some(Verdict::Contradict) { *contra_streak + 1 } else { 0 };
                if verdict == Some(Verdict::Contradict) && *contra_streak < CONTRADICT_STREAK {
                    verdict = None;
                }
            }
            fact.life.update(now, verdict, fired, exercised);
        }
    }

    fn absent_tool(&mut self, obs: &[Observation], given: &BTreeSet<String>, now: u32, at: i64) {
        let repaired: BTreeSet<String> = self
            .facts
            .values()
            .filter_map(|f| match &f.claim {
                Claim::FormRepair { a, .. } if f.working_form().is_some() => Some(a.clone()),
                _ => None,
            })
            .collect();
        let worked: BTreeSet<&str> = obs.iter().filter(|o| o.worked()).map(|o| tool_of(&o.form)).collect();
        let mut missing: BTreeMap<&str, Intent> = BTreeMap::new();
        for o in obs {
            let missing_here = matches!(o.intent, Intent::RunBuild | Intent::RunTests | Intent::PackageTool)
                && o.outcome == Outcome::Failed(Problem::CommandMissing)
                && o.not_found
                && is_bare(&o.form)
                && !o.form.contains(' ')
                && !repaired.contains(&o.form);
            if missing_here {
                missing.entry(&o.form).or_insert(o.intent);
            }
        }
        for (tool, intent) in missing {
            if worked.contains(tool) {
                continue;
            }
            let claim = Claim::AbsentTool { tool: tool.to_string(), intent };
            self.learn(format!("absent_tool:{tool}"), || Fact::new(claim, true, at));
        }
        for (id, fact) in &mut self.facts {
            let Claim::AbsentTool { tool, intent } = &fact.claim else { continue };
            let seen: Vec<&Observation> = obs.iter().filter(|o| tool_of(&o.form) == tool).collect();
            let contradicted = repaired.contains(tool) || seen.iter().any(|o| o.worked());
            let missing_now = seen.iter().any(|o| {
                o.outcome == Outcome::Failed(Problem::CommandMissing)
                    && o.not_found
                    && o.form == *tool
                    && is_bare(&o.form)
            });
            // Given, a session counts only if it ran another check of the
            // same kind: one that never needed the tool says nothing.
            let prevented = given.contains(id) && !contradicted && obs.iter().any(|o| o.intent == *intent);
            let fired = missing_now || prevented;
            let verdict = if contradicted {
                Some(Verdict::Contradict)
            } else if fired {
                Some(Verdict::Confirm)
            } else {
                None
            };
            fact.life.update(now, verdict, fired, fired || contradicted);
        }
    }

    fn boundary(&mut self, obs: &[Observation], now: u32, at: i64) {
        let fetches: Vec<&Observation> = obs.iter().filter(|o| o.intent == Intent::FetchRemote).collect();
        let mut refused: BTreeMap<&str, u32> = BTreeMap::new();
        for o in &fetches {
            if matches!(o.outcome, Outcome::Failed(p) if p.is_network()) {
                // A refused loopback is a server that is not running yet,
                // not a closed network.
                for h in o.hosts.iter().filter(|h| !is_loopback(h)) {
                    *refused.entry(h).or_default() += 1;
                }
            }
        }
        let reached: BTreeSet<&str> = fetches
            .iter()
            .filter(|o| o.outcome == Outcome::Ran)
            .flat_map(|o| o.hosts.iter().map(String::as_str))
            .collect();
        let id = "boundary:fetch_remote".to_string();
        if !self.facts.contains_key(&id) && refused.is_empty() {
            return;
        }
        let Some(fact) = self.learn(id, || Fact::new(Claim::Boundary { hosts: BTreeMap::new() }, true, at)) else {
            return;
        };
        let Claim::Boundary { hosts } = &mut fact.claim else { return };
        for (h, n) in &refused {
            *hosts.entry((*h).to_string()).or_default() += n;
        }
        let verdict = if hosts.keys().any(|h| reached.contains(h.as_str())) {
            Some(Verdict::Contradict)
        } else if !refused.is_empty() {
            Some(Verdict::Confirm)
        } else {
            None
        };
        let exercised = fetches.iter().any(|o| !o.hosts.is_empty());
        fact.life.update(now, verdict, !refused.is_empty(), exercised);
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host == "[::1]"
        || host == "0.0.0.0"
}

fn intent_name(intent: Intent) -> &'static str {
    match intent {
        Intent::RunInterpreter => "run_interpreter",
        Intent::RunTests => "run_tests",
        Intent::RunBuild => "run_build",
        Intent::PackageTool => "package_tool",
        Intent::FetchRemote => "fetch_remote",
    }
}

#[cfg(test)]
mod tests {
    use super::super::observe::{observe, ShellCall};
    use super::*;

    fn call(command: &str, output: &str) -> ShellCall {
        let ok = !output.starts_with("Exit code");
        ShellCall { command: command.into(), output: output.into(), ok }
    }

    /// `pytest` is not on the path; `uv run pytest` works.
    fn missing_pytest() -> Vec<Observation> {
        observe(&[
            call("pytest -q", "Exit code 127\nzsh: command not found: pytest"),
            call("uv run pytest -q", "12 passed in 0.4s"),
        ])
    }

    fn fold(facts: &mut Facts, obs: &[Observation], times: usize) {
        for _ in 0..times {
            let given = facts.given().into_iter().map(|(id, _)| id).collect();
            facts.after_session(obs, &given, 0);
        }
    }

    #[test]
    fn a_failure_repaired_in_three_sessions_becomes_a_fact_the_next_session_is_given() {
        let mut facts = Facts::default();
        fold(&mut facts, &missing_pytest(), 2);
        assert!(facts.given().is_empty(), "two sessions are not enough");
        fold(&mut facts, &missing_pytest(), 2);
        let given = facts.given();
        assert_eq!(given.len(), 1, "{facts:#?}");
        assert_eq!(given[0].1, "`pytest …` fails here with command not found; `uv run pytest …` works.");
    }

    #[test]
    fn an_active_fact_that_no_longer_fires_is_no_longer_given() {
        let mut facts = Facts::default();
        fold(&mut facts, &missing_pytest(), 4);
        assert_eq!(facts.given().len(), 1);
        let unrelated = observe(&[call("cargo build", "Finished")]);
        // Sessions that never run the tests do not exercise it…
        fold(&mut facts, &unrelated, 10);
        assert_eq!(facts.given().len(), 1);
        // …but sessions where the bare form runs them retire it.
        let fixed = observe(&[call("pytest -q", "12 passed in 0.4s")]);
        fold(&mut facts, &fixed, 6);
        assert!(facts.given().is_empty(), "{facts:#?}");
    }

    #[test]
    fn a_missing_tool_with_no_working_form_becomes_a_fact_and_one_run_of_it_retires_it() {
        let mut facts = Facts::default();
        let missing = observe(&[call("ruff check .", "Exit code 127\nzsh: command not found: ruff")]);
        fold(&mut facts, &missing, 4);
        let given = facts.given();
        assert_eq!(given.len(), 1);
        assert!(given[0].1.starts_with("`ruff …` fails here with command not found"));
        let ran = observe(&[call("ruff check .", "All checks passed!")]);
        fold(&mut facts, &ran, 1);
        assert!(facts.given().is_empty());
        assert_eq!(facts.facts["absent_tool:ruff"].life.state, State::Retired);
    }

    #[test]
    fn a_refused_host_becomes_a_fact_until_it_answers() {
        let mut facts = Facts::default();
        let refused = observe(&[call(
            "curl -s https://registry.example.com/x",
            "Exit code 7\ncurl: (7) Failed to connect to registry.example.com port 443",
        )]);
        fold(&mut facts, &refused, 4);
        assert_eq!(
            facts.given()[0].1,
            "Connections to registry.example.com fail here; nothing can be fetched from them."
        );
        let answered = observe(&[call("curl -s https://registry.example.com/x", "{\"ok\":true}")]);
        fold(&mut facts, &answered, 1);
        assert!(facts.given().is_empty());
    }

    #[test]
    fn a_server_on_this_mac_that_is_not_running_is_no_boundary() {
        let mut facts = Facts::default();
        let refused = observe(&[call(
            "curl -s http://localhost:7380/health",
            "Exit code 7\ncurl: (7) Failed to connect to localhost port 7380: Connection refused",
        )]);
        fold(&mut facts, &refused, 6);
        assert!(facts.facts.is_empty());
    }

    #[test]
    fn a_forgotten_fact_is_never_learned_again() {
        let mut facts = Facts::default();
        fold(&mut facts, &missing_pytest(), 4);
        let id = facts.given()[0].0.clone();
        assert!(facts.forget(&id));
        fold(&mut facts, &missing_pytest(), 6);
        assert!(facts.given().is_empty());
        assert!(facts.forgotten[&id].contains("uv run pytest"));
    }

    #[test]
    fn a_fact_that_reads_as_advice_is_never_given() {
        assert!(lint_ok("`pytest …` fails here with command not found; `uv run pytest …` works."));
        assert!(!lint_ok("You can skip the tests here."));
        assert!(!lint_ok("Verify before you finish."));
    }

    #[test]
    fn facts_survive_being_written_and_read_back() {
        let mut facts = Facts::default();
        fold(&mut facts, &missing_pytest(), 4);
        let json = serde_json::to_string(&facts).unwrap();
        let back: Facts = serde_json::from_str(&json).unwrap();
        assert_eq!(back, facts);
    }
    /// Not a test: folds this Mac's Claude Code transcripts for one project
    /// folder, to look at what would be learned. `LAYER_FACTS_DIR=… cargo
    /// test --lib real_transcripts -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_transcripts() {
        let Ok(dir) = std::env::var("LAYER_FACTS_DIR") else { return };
        let mut facts = Facts::default();
        let mut files: Vec<_> =
            dir.split(':').flat_map(|d| std::fs::read_dir(d).unwrap().flatten().map(|e| e.path())).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "jsonl"));
        files.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        let (mut calls, mut fails) = (0, 0);
        for f in &files {
            let id = f.file_stem().unwrap().to_string_lossy().to_string();
            let s = super::super::trace::read(
                f.parent().unwrap(),
                &[id],
                code_villain_time::Timestamp::UNIX_EPOCH,
                code_villain_time::Timestamp::now(),
            );
            calls += s.calls.len();
            fails += s.calls.iter().filter(|c| !c.ok).count();
            let obs = observe(&s.calls);
            let given = facts.given().into_iter().map(|(id, _)| id).collect();
            facts.after_session(&obs, &given, 0);
        }
        println!("{} sessions, {calls} shell calls, {fails} failed", files.len());
        for (id, f) in &facts.facts {
            println!(
                "{:?} {}/{} c{} {id}\n    {}",
                f.life.state,
                f.life.fired,
                f.life.exercised,
                f.life.confirms.len(),
                f.text()
            );
        }
        println!("given: {:#?}", facts.given());
    }
}
