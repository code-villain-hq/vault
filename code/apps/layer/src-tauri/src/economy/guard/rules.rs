//! When a turn counts as stuck, after TokenEconomizer's `loopguard/rules.py`
//! and `envelope.py`, at its default level: a free gate on every call, a
//! paid judge only when the gate opens, and a strict rule for the backstop.

use serde::{Deserialize, Serialize};

use super::spiral::{Snapshot, Spiral};

/// The thresholds TokenEconomizer starts from (`DEFAULT_THRESHOLDS`),
/// calibrated on its runs: spirals showed ~6 edits to one file in their
/// first 40 calls against ~1.5, ~2.5 files against ~1, ~9 errors against ~3.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thresholds {
    /// The strict rule judges nothing before this many calls.
    pub min_calls: u32,
    pub churn: u32,
    pub files: u32,
    pub error_outputs: u32,
    pub stagnation: f64,
    /// The gate opens no earlier.
    pub gate_min_calls: u32,
    /// The gate opens on this many errors even with no repeat.
    pub gate_error_outputs: u32,
    pub judge_confidence: f64,
    /// Past this many calls and stuck by the strict rule, no judge is
    /// asked: a judge can read thrashing far past the usual as exploring.
    pub backstop: Option<f64>,
}

const DEFAULT: Thresholds = Thresholds {
    min_calls: 20,
    churn: 4,
    files: 3,
    error_outputs: 6,
    stagnation: 0.20,
    gate_min_calls: 18,
    gate_error_outputs: 8,
    judge_confidence: 0.7,
    backstop: None,
};

/// Turns that ended green before the usual length means anything.
const MIN_SAMPLES: usize = 5;
/// The usual length is this percentile of green turns, times the margin:
/// one very long green turn would set a maximum far out.
const PERCENTILE: f64 = 90.0;
const MARGIN: f64 = 1.25;
const BACKSTOP_MULT: f64 = 2.5;
/// Green turns kept per repository.
const KEPT: usize = 500;

/// How a repository's turns go when they end green (`EnvelopeTracker`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Usual {
    #[serde(default)]
    pub calls: Vec<u32>,
    #[serde(default)]
    pub snapshots: Vec<Snapshot>,
}

fn percentile(xs: &[f64], p: f64) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut xs = xs.to_vec();
    xs.sort_by(f64::total_cmp);
    let i = p / 100.0 * (xs.len() - 1) as f64;
    let lo = i.floor() as usize;
    let hi = (lo + 1).min(xs.len() - 1);
    Some(xs[lo] + (i - lo as f64) * (xs[hi] - xs[lo]))
}

impl Usual {
    pub(crate) fn ended_green(&mut self, calls: u32, snapshot: Snapshot) {
        if calls == 0 {
            return;
        }
        self.calls.push(calls);
        self.snapshots.push(snapshot);
        let over = self.calls.len().saturating_sub(KEPT);
        self.calls.drain(..over);
        let over = self.snapshots.len().saturating_sub(KEPT);
        self.snapshots.drain(..over);
    }

    pub(crate) fn merge(&mut self, other: &Usual) {
        self.calls.extend(&other.calls);
        self.snapshots.extend(&other.snapshots);
    }

    /// How many calls a turn here runs when it ends well, or None while too
    /// few have: nothing acts on a repository not yet known.
    pub(crate) fn envelope(&self) -> Option<f64> {
        if self.calls.len() < MIN_SAMPLES {
            return None;
        }
        let calls: Vec<f64> = self.calls.iter().map(|c| f64::from(*c)).collect();
        percentile(&calls, PERCENTILE).map(|p| p * MARGIN)
    }

    /// The thresholds, learned on top of the defaults: the call counts
    /// scale down to this repository's turns, and the signals never get
    /// more trigger-happy than the defaults.
    pub(crate) fn thresholds(&self) -> Thresholds {
        let mut t = DEFAULT;
        let Some(envelope) = self.envelope() else { return t };
        t.backstop = Some(envelope * BACKSTOP_MULT);
        let calls: Vec<f64> = self.calls.iter().map(|c| f64::from(*c)).collect();
        let p90 = percentile(&calls, 90.0).unwrap_or(0.0);
        let clamp = |v: f64, lo: u32, hi: u32| (v.round() as u32).clamp(lo, hi);
        t.gate_min_calls = clamp(0.6 * p90, 6, DEFAULT.gate_min_calls);
        t.min_calls = clamp(0.6 * p90, 8, DEFAULT.min_calls);
        if !self.snapshots.is_empty() {
            let of = |f: fn(&Snapshot) -> f64| {
                percentile(&self.snapshots.iter().map(f).collect::<Vec<_>>(), 90.0).unwrap_or(0.0)
            };
            t.churn = t.churn.max((of(|s| f64::from(s.churn)) + 1.0).ceil() as u32);
            t.files = t.files.max((of(|s| f64::from(s.files)) + 1.0).ceil() as u32);
            t.error_outputs = t.error_outputs.max((of(|s| f64::from(s.error_outputs)) + 1.0).ceil() as u32);
            t.gate_error_outputs = t.gate_error_outputs.max(t.error_outputs);
            t.stagnation = t.stagnation.max(of(|s| s.stagnation));
        }
        t
    }
}

/// Free, on every call: is the turn worth a paid look? A repeated failure
/// or many errors, once the loop has had time to form.
pub(crate) fn gate(s: &Spiral, t: &Thresholds) -> bool {
    s.calls >= t.gate_min_calls && (s.repeated_fails >= 1 || s.error_outputs >= t.gate_error_outputs)
}

/// The strict rule: churn or scatter, and sustained errors, and the same
/// failures coming back. The last is what tells a loop from a hard grind.
pub(crate) fn is_stuck(s: &Spiral, t: &Thresholds) -> bool {
    s.calls >= t.min_calls
        && (s.churn() >= t.churn || s.files() >= t.files)
        && s.error_outputs >= t.error_outputs
        && s.stagnation() >= t.stagnation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_usual_before_five_green_turns_and_then_the_p90_with_a_margin() {
        let mut usual = Usual::default();
        for calls in [10, 10, 10, 10] {
            usual.ended_green(calls, Snapshot::default());
        }
        assert_eq!(usual.envelope(), None);
        assert_eq!(usual.thresholds(), DEFAULT);
        usual.ended_green(20, Snapshot::default());
        // p90 of 10,10,10,10,20 is 16; times 1.25.
        assert_eq!(usual.envelope(), Some(20.0));
        let t = usual.thresholds();
        assert_eq!((t.gate_min_calls, t.min_calls, t.backstop), (10, 10, Some(50.0)));
    }

    #[test]
    fn learned_signals_are_never_lower_than_the_defaults() {
        let mut usual = Usual::default();
        for _ in 0..5 {
            usual.ended_green(30, Snapshot { churn: 9, files: 1, error_outputs: 0, stagnation: 0.0 });
        }
        let t = usual.thresholds();
        assert_eq!((t.churn, t.files, t.error_outputs), (10, 3, 6));
    }

    #[test]
    fn the_gate_opens_on_a_repeat_after_enough_calls() {
        let t = DEFAULT;
        let s = Spiral { calls: 18, repeated_fails: 1, ..Spiral::default() };
        assert!(gate(&s, &t));
        assert!(!gate(&Spiral { calls: 17, ..s.clone() }, &t));
        assert!(!gate(&Spiral { repeated_fails: 0, ..s }, &t));
    }
}
