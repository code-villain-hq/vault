//! The guard for one turn, after TokenEconomizer's `loopguard/turn.py`:
//! fold each call, then nothing, ask the judge, redirect once, or tell the
//! person. The judge runs on its own; its verdict is taken at the next call.

use std::time::{Duration, Instant};

use super::rules::{gate, is_stuck, Usual};
use super::spiral::{shell_edits, status_hidden, Call, Kind, Spiral};
use crate::economy::observe::{observe, Intent, ShellCall};

/// Calls between judge questions, which grows while it finds the turn
/// productive.
const JUDGE_GAP: u32 = 5;
const JUDGE_MAX_GAP: u32 = 20;
/// A question never answered stops holding up the next after this.
const JUDGE_STALE: Duration = Duration::from_secs(300);
/// Redirects per turn before the person is told.
const REDIRECTS: u32 = 1;

/// What the judge said.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Verdict {
    /// None: it could not tell.
    pub stuck: Option<bool>,
    pub confidence: f64,
    /// Its redirect, when it found the turn stuck.
    pub redirect: Option<String>,
}

/// What a call makes the guard do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// Ask the judge, about this digest.
    Judge(String),
    /// Tell the agent, at this call.
    Redirect(String),
    /// Still stuck after a redirect: tell the person why.
    Stuck(String),
}

#[derive(Debug)]
pub(crate) struct Turn {
    segment: u32,
    /// This segment, which starts again after a redirect.
    now: Spiral,
    calls: u32,
    redirects: u32,
    stuck: bool,
    judge_last: Option<u32>,
    judge_gap: u32,
    asked: Option<Instant>,
    verdict: Option<Verdict>,
    last_edit: u32,
    last_check: u32,
    last_check_failed: bool,
    checks: u32,
}

impl Default for Turn {
    fn default() -> Self {
        Turn {
            segment: 0,
            now: Spiral::default(),
            calls: 0,
            redirects: 0,
            stuck: false,
            judge_last: None,
            judge_gap: JUDGE_GAP,
            asked: None,
            verdict: None,
            last_edit: 0,
            last_check: 0,
            last_check_failed: false,
            checks: 0,
        }
    }
}

/// Whether a shell call ran tests or a build, and if so whether it failed.
/// Behind a pipe its own status is lost, so the output's words decide.
fn check_of(call: &Call) -> Option<bool> {
    let command = call.command.as_deref()?;
    let shell = ShellCall { command: command.to_string(), output: String::new(), ok: true };
    let checks =
        observe(std::slice::from_ref(&shell)).iter().any(|o| matches!(o.intent, Intent::RunTests | Intent::RunBuild));
    if !checks {
        return None;
    }
    if status_hidden(command) || call.failed.is_none() {
        let mut probe = Spiral::default();
        probe.fold(&Call { failed: None, ..call.clone() }, false, &[]);
        return Some(probe.error_outputs > 0);
    }
    call.failed
}

impl Turn {
    pub(crate) fn segment(&self) -> u32 {
        self.segment
    }

    pub(crate) fn calls(&self) -> u32 {
        self.calls
    }

    pub(crate) fn snapshot(&self) -> super::spiral::Snapshot {
        self.now.snapshot()
    }

    /// Did it end green? Unless a check after the last edit failed. A turn
    /// that ran none counts as green: TokenEconomizer's own gap.
    pub(crate) fn green(&self) -> bool {
        self.calls > 0 && !self.stuck && !(self.last_check_failed && self.last_check > self.last_edit)
    }

    fn checked(&self) -> &'static str {
        match (self.checks, self.last_check_failed, self.last_edit > self.last_check) {
            (0, _, _) => "No test or build has run in this turn.",
            (_, true, true) => "The last check failed. There have been edits since.",
            (_, true, false) => "The last check failed.",
            (_, false, true) => "The last check passed. There have been edits since.",
            (_, false, false) => "The last check passed.",
        }
    }

    /// The judge's verdict on this segment, taken at the next call.
    pub(crate) fn answered(&mut self, segment: u32, verdict: Verdict) {
        if segment == self.segment {
            self.asked = None;
            self.verdict = Some(verdict);
        }
    }

    pub(crate) fn fold(&mut self, call: &Call, usual: &Usual) -> Option<Act> {
        let edits = match Kind::of(&call.tool) {
            Kind::Shell => shell_edits(call.command.as_deref().unwrap_or("")),
            _ => Vec::new(),
        };
        let check = check_of(call);
        self.now.fold(call, check.is_some(), &edits);
        self.calls += 1;
        if Kind::of(&call.tool) == Kind::Edit || !edits.is_empty() {
            // `sed -i … && cargo test`: the edit came first, so the run checks it.
            self.last_edit = self.calls - u32::from(check.is_some());
        }
        if let Some(failed) = check {
            self.checks += 1;
            self.last_check = self.calls;
            self.last_check_failed = failed;
        }
        if self.stuck {
            return None;
        }
        let envelope = usual.envelope()?;
        let t = usual.thresholds();
        if t.backstop.is_some_and(|b| f64::from(self.calls) >= b) && is_stuck(&self.now, &t) {
            return Some(self.act(None));
        }
        if !gate(&self.now, &t) {
            return None;
        }
        if let Some(v) = self.verdict.take() {
            self.judge_gap =
                if v.stuck == Some(false) { (self.judge_gap + JUDGE_GAP).min(JUDGE_MAX_GAP) } else { JUDGE_GAP };
            return (v.stuck == Some(true) && v.confidence >= t.judge_confidence).then(|| self.act(v.redirect));
        }
        if self.asked.is_some_and(|at| at.elapsed() < JUDGE_STALE) {
            return None;
        }
        if self.judge_last.is_some_and(|last| self.now.calls - last < self.judge_gap) {
            return None;
        }
        self.judge_last = Some(self.now.calls);
        self.asked = Some(Instant::now());
        Some(Act::Judge(self.now.digest(Some(envelope), self.checked())))
    }

    /// The redirect, while one is unspent; then the person. After a
    /// redirect the segment starts again: the agent's fair window.
    fn act(&mut self, written: Option<String>) -> Act {
        if self.redirects >= REDIRECTS {
            self.stuck = true;
            return Act::Stuck(format!("going in circles after a redirect, {} tool calls", self.calls));
        }
        let text = written.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| self.now.redirect());
        self.redirects += 1;
        self.segment += 1;
        self.now = Spiral::default();
        self.judge_last = None;
        self.judge_gap = JUDGE_GAP;
        self.asked = None;
        self.verdict = None;
        Act::Redirect(text)
    }
}

#[cfg(test)]
mod tests {
    use super::super::spiral::Snapshot;
    use super::*;

    fn known() -> Usual {
        let mut usual = Usual::default();
        for _ in 0..5 {
            usual.ended_green(8, Snapshot::default());
        }
        usual
    }

    fn failing_test() -> Call {
        Call {
            tool: "Bash".into(),
            command: Some("pytest tests/test_a.py".into()),
            output: "FAILED tests/test_a.py::test_x - AssertionError: 1 != 2".into(),
            failed: Some(true),
            ..Call::default()
        }
    }

    fn edit() -> Call {
        Call { tool: "Edit".into(), files: vec!["mod.py".into()], ..Call::default() }
    }

    /// Edit and fail the same way until the guard does something.
    fn spin(turn: &mut Turn, usual: &Usual) -> Act {
        for _ in 0..200 {
            turn.fold(&edit(), usual);
            if let Some(act) = turn.fold(&failing_test(), usual) {
                return act;
            }
        }
        panic!("the guard never acted");
    }

    #[test]
    fn nothing_acts_in_a_repository_with_no_green_turns_yet() {
        let mut turn = Turn::default();
        let usual = Usual::default();
        for _ in 0..100 {
            assert_eq!(turn.fold(&failing_test(), &usual), None);
        }
    }

    #[test]
    fn a_loop_is_judged_then_redirected_once_then_the_person_is_told() {
        let usual = known();
        let mut turn = Turn::default();
        let Act::Judge(digest) = spin(&mut turn, &usual) else { panic!("expected the judge first") };
        assert!(digest.contains("$ pytest tests/test_a.py") && digest.contains("The last check failed."));
        turn.answered(0, Verdict { stuck: Some(true), confidence: 0.9, redirect: Some("Try the fixture.".into()) });
        // Taken at the next call, whatever it is.
        assert_eq!(turn.fold(&edit(), &usual), Some(Act::Redirect("Try the fixture.".into())));
        // A fresh window, then the same loop: the judge again, and stuck.
        assert!(matches!(spin(&mut turn, &usual), Act::Judge(_)));
        turn.answered(1, Verdict { stuck: Some(true), confidence: 0.9, redirect: None });
        let Some(Act::Stuck(why)) = turn.fold(&edit(), &usual) else { panic!("expected the person") };
        assert!(why.starts_with("going in circles after a redirect"));
        assert_eq!(turn.fold(&failing_test(), &usual), None);
    }

    #[test]
    fn a_productive_verdict_spares_the_turn_and_asks_less_often() {
        let usual = known();
        let mut turn = Turn::default();
        assert!(matches!(spin(&mut turn, &usual), Act::Judge(_)));
        turn.answered(0, Verdict { stuck: Some(false), confidence: 0.9, redirect: None });
        assert_eq!(turn.fold(&failing_test(), &usual), None);
        assert_eq!(turn.judge_gap, 10);
    }

    #[test]
    fn a_verdict_about_an_earlier_segment_is_dropped() {
        let mut turn = Turn { segment: 1, ..Turn::default() };
        turn.answered(0, Verdict { stuck: Some(true), confidence: 1.0, redirect: None });
        assert_eq!(turn.verdict, None);
    }

    #[test]
    fn a_turn_is_green_unless_a_check_after_its_last_edit_failed() {
        let usual = Usual::default();
        let mut turn = Turn::default();
        turn.fold(&edit(), &usual);
        turn.fold(&failing_test(), &usual);
        assert!(!turn.green());
        turn.fold(&edit(), &usual);
        assert!(turn.green());
        let passing = Call { output: "3 passed".into(), failed: Some(false), ..failing_test() };
        turn.fold(&passing, &usual);
        assert!(turn.green());
    }
}
