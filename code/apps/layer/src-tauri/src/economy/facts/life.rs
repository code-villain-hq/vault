//! A learned fact's life, after TokenEconomizer's `lifecycle.py`: a
//! candidate until 3 sessions confirm it, then active until sessions
//! contradict it, and given only while it keeps firing.

use serde::{Deserialize, Serialize};

/// Confirmations that make a candidate active.
const K_PROMOTE: usize = 3;
/// Recency decay per session ago.
const GAMMA: f64 = 0.8;
/// A contradiction weighs this many confirmations: fail toward retiring.
const LAMBDA: f64 = 5.0;
/// Given only if the failure it prevents shows in this share of the
/// sessions that exercise it…
const FIRE_GATE: f64 = 0.40;
/// …over at least this many.
const FIRE_MIN_N: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    #[default]
    Candidate,
    Active,
    Retired,
}

/// Where a fact is in its life, by session number in its repository.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Life {
    #[serde(default)]
    pub state: State,
    /// One contradiction retires it at once.
    #[serde(default)]
    high: bool,
    #[serde(default)]
    pub confirms: Vec<u32>,
    #[serde(default)]
    contradicts: Vec<u32>,
    /// Sessions where the failure occurred, or was prevented.
    #[serde(default)]
    pub fired: u32,
    /// Sessions that did what it is about.
    #[serde(default)]
    pub exercised: u32,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    Confirm,
    Contradict,
}

impl Life {
    pub(super) fn new(high: bool) -> Self {
        Life { high, ..Life::default() }
    }

    fn score(&self, now: u32) -> f64 {
        let weigh = |at: &u32| GAMMA.powi(i32::try_from(now.saturating_sub(*at)).unwrap_or(i32::MAX));
        self.confirms.iter().map(weigh).sum::<f64>() - LAMBDA * self.contradicts.iter().map(weigh).sum::<f64>()
    }

    pub(super) fn firing_rate(&self) -> f64 {
        if self.exercised == 0 {
            0.0
        } else {
            f64::from(self.fired) / f64::from(self.exercised)
        }
    }

    /// Active, and clears the firing gate.
    pub(crate) fn given(&self) -> bool {
        self.state == State::Active && self.exercised >= FIRE_MIN_N && self.firing_rate() >= FIRE_GATE
    }

    pub(super) fn update(&mut self, now: u32, verdict: Option<Verdict>, fired: bool, exercised: bool) {
        if exercised {
            self.exercised += 1;
            self.fired += u32::from(fired);
        }
        match verdict {
            Some(Verdict::Confirm) => self.confirms.push(now),
            Some(Verdict::Contradict) => self.contradicts.push(now),
            None => {}
        }
        let contradicted = verdict == Some(Verdict::Contradict);
        match self.state {
            // A high-stakes candidate contradicted retires at once too: a
            // host that answered once does not become refused by failing
            // again.
            State::Candidate if contradicted && self.high => self.state = State::Retired,
            State::Candidate if self.confirms.len() >= K_PROMOTE => self.state = State::Active,
            State::Active if (contradicted && self.high) || self.score(now) < 0.0 => self.state = State::Retired,
            _ => {}
        }
    }
}
