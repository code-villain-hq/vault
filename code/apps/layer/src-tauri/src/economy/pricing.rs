//! What a model's tokens cost at list price (ECON-1), in dollars per million.
//!
//! Tokens alone mislead: in an agent's loop the conversation is sent again
//! every turn, so nine tokens in ten are cache reads, billed at a twentieth
//! of fresh input or less, while output costs five times input. Counted
//! raw, a change that only spares cache reads looked like the biggest win
//! and one that added output looked free.
//!
//! Anthropic's published prices, read 2026-12-19. A cache write costs 1.25
//! times input for the 5-minute cache and twice input for the 1-hour one.
//! OpenAI's, for Codex, from developers.openai.com/api/docs/pricing, read
//! the same day: its 30-minute cache write is 1.25 times input too, and a
//! request of more than 272,000 input tokens costs twice as much input and
//! one and a half times as much output. Copilot CLI's need no table: its
//! log prices every request itself. A model not in the table is not
//! priced: a guess would be a wrong number that looks right.

/// Dollars per million tokens of one model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    /// Dearer past `LONG_CONTEXT` input tokens in one request.
    pub long: bool,
}

/// OpenAI's long-context threshold, cached input included.
const LONG_CONTEXT: u64 = 272_000;

impl Price {
    const fn new(input: f64, output: f64, cache_read: f64) -> Self {
        Self { input, output, cache_read, long: false }
    }

    const fn long(self) -> Self {
        Self { long: true, ..self }
    }

    pub fn cache_write_5m(&self) -> f64 {
        self.input * 1.25
    }

    pub fn cache_write_1h(&self) -> f64 {
        self.input * 2.0
    }
}

/// By the start of the model's id. A version after a name is another
/// model, so each has its own row; a date after it is the same model.
const PRICES: &[(&str, Price)] = &[
    ("claude-fable-5-2", Price::new(8.0, 40.0, 0.20)),
    ("claude-mythos-5-2", Price::new(8.0, 40.0, 0.20)),
    ("claude-fable-5-1", Price::new(10.0, 50.0, 0.25)),
    ("claude-mythos-5-1", Price::new(10.0, 50.0, 0.25)),
    ("claude-fable-5", Price::new(10.0, 50.0, 1.0)),
    ("claude-mythos-5", Price::new(10.0, 50.0, 1.0)),
    ("claude-opus-5-6", Price::new(4.0, 20.0, 0.20)),
    ("claude-opus-5-5", Price::new(4.0, 20.0, 0.20)),
    ("claude-opus-5", Price::new(5.0, 25.0, 0.50)),
    ("claude-opus-4-8", Price::new(5.0, 25.0, 0.50)),
    ("claude-opus-4-7", Price::new(5.0, 25.0, 0.50)),
    ("claude-opus-4-6", Price::new(5.0, 25.0, 0.50)),
    ("claude-opus-4-5", Price::new(5.0, 25.0, 0.50)),
    ("claude-opus-4-1", Price::new(15.0, 75.0, 1.50)),
    ("claude-opus-4", Price::new(15.0, 75.0, 1.50)),
    ("claude-sonnet-5-6", Price::new(2.0, 10.0, 0.10)),
    ("claude-sonnet-5-5", Price::new(2.0, 10.0, 0.10)),
    ("claude-sonnet-5", Price::new(2.0, 10.0, 0.20)),
    ("claude-sonnet-4-6", Price::new(3.0, 15.0, 0.30)),
    ("claude-sonnet-4-5", Price::new(3.0, 15.0, 0.30)),
    ("claude-sonnet-4", Price::new(3.0, 15.0, 0.30)),
    ("claude-haiku-5-5", Price::new(0.10, 0.50, 0.01)),
    ("claude-haiku-4-5", Price::new(1.0, 5.0, 0.10)),
    ("gpt-6-3-astra", Price::new(8.0, 40.0, 0.40).long()),
    ("gpt-6-2-sol", Price::new(2.0, 10.0, 0.10).long()),
    ("gpt-6-1-sol", Price::new(2.0, 10.0, 0.10).long()),
    ("gpt-6-luna", Price::new(0.10, 0.50, 0.01).long()),
    ("gpt-5-6-luna", Price::new(0.20, 1.20, 0.02).long()),
    ("gpt-5-3-codex", Price::new(1.75, 14.0, 0.175)),
];

/// The price of a model as a transcript names it. Dots read as dashes
/// (`claude-sonnet-5.5`), and a route before the name (`anthropic/…`,
/// Bedrock's `us.anthropic.…`) is passed over, as is a date or `[1m]`
/// after it.
pub(crate) fn price_of(model: &str) -> Option<Price> {
    let model = model.to_ascii_lowercase().replace('.', "-");
    let name = &model[model.find("claude-").or_else(|| model.find("gpt-"))?..];
    PRICES
        .iter()
        .filter(|(id, _)| name.strip_prefix(id).is_some_and(|rest| !names_a_version(rest)))
        .max_by_key(|(id, _)| id.len())
        .map(|(_, price)| *price)
}

/// Whether what follows a name in the table makes it another model:
/// `-9` after `claude-opus-5` does, a date (`-20251001`) or `[1m]` does not.
fn names_a_version(rest: &str) -> bool {
    let Some(digits) = rest.strip_prefix('-') else { return false };
    let n = digits.chars().take_while(char::is_ascii_digit).count();
    (1..=2).contains(&n)
}

/// What one reply's tokens cost. `fast`: fast mode, billed at twice the
/// price on every model that has it.
pub(crate) fn cost(price: Price, used: &Billed, fast: bool) -> f64 {
    let write_5m = used.cache_write.saturating_sub(used.cache_write_1h);
    let dollars = used.input as f64 * price.input
        + used.output as f64 * price.output
        + used.cache_read as f64 * price.cache_read
        + write_5m as f64 * price.cache_write_5m()
        + used.cache_write_1h as f64 * price.cache_write_1h();
    let dollars = dollars / 1_000_000.0;
    let sent = used.input + used.cache_read + used.cache_write;
    let dollars = if price.long && sent > LONG_CONTEXT {
        // Twice the whole, less the half of output that is not doubled.
        2.0 * dollars - used.output as f64 * price.output * 0.5 / 1_000_000.0
    } else {
        dollars
    };
    if fast {
        dollars * 2.0
    } else {
        dollars
    }
}

/// One reply's tokens as they are billed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Billed {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    /// Every token written to cache, the 1-hour ones included.
    pub cache_write: u64,
    pub cache_write_1h: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_its_name_whatever_comes_before_or_after_it() {
        let opus = price_of("claude-opus-5-5").map(|p| p.input);
        assert_eq!(opus, Some(4.0));
        assert_eq!(price_of("claude-opus-5-5[1m]").map(|p| p.input), Some(4.0));
        assert_eq!(price_of("us.anthropic.claude-opus-5-5").map(|p| p.input), Some(4.0));
        assert_eq!(price_of("anthropic/claude-sonnet-5.5").map(|p| p.cache_read), Some(0.10));
        assert_eq!(price_of("claude-haiku-4-5-20251001").map(|p| p.input), Some(1.0));
    }

    #[test]
    fn a_newer_model_is_not_priced_as_an_older_one_whose_name_it_starts_with() {
        assert_eq!(price_of("claude-opus-5-6").map(|p| p.cache_read), Some(0.20));
        assert_eq!(price_of("claude-sonnet-5-6[1m]").map(|p| p.cache_read), Some(0.10));
        assert_eq!(price_of("claude-opus-5").map(|p| p.input), Some(5.0));
        assert_eq!(price_of("claude-opus-4-5").map(|p| p.input), Some(5.0));
        assert_eq!(price_of("claude-opus-4-1").map(|p| p.input), Some(15.0));
        assert_eq!(price_of("claude-opus-4-20250514").map(|p| p.input), Some(15.0));
        assert_eq!(price_of("claude-sonnet-4-6").map(|p| p.input), Some(3.0));
        assert_eq!(price_of("claude-sonnet-5-5").map(|p| p.cache_read), Some(0.10));
        assert_eq!(price_of("claude-sonnet-5").map(|p| p.cache_read), Some(0.20));
        assert_eq!(price_of("claude-opus-5-9"), None, "a model the table does not know is not guessed at");
        assert_eq!(price_of("gpt-6.2-sol").map(|p| p.cache_read), Some(0.10));
        assert_eq!(price_of("gpt-6-luna").map(|p| p.input), Some(0.10));
        assert_eq!(price_of("codex-auto-review"), None);
    }

    #[test]
    fn a_model_the_table_does_not_know_has_no_price() {
        assert_eq!(price_of("<synthetic>"), None);
        assert_eq!(price_of("gpt-6-sol"), None);
    }

    #[test]
    fn each_kind_of_token_is_priced_at_its_own_rate() {
        let price = Price::new(4.0, 20.0, 0.20);
        let used = Billed {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 2_000_000,
            cache_write_1h: 1_000_000,
        };
        // 4 + 20 + 0.20 + 5 (5-minute writes) + 8 (1-hour writes)
        assert!((cost(price, &used, false) - 37.2).abs() < 1e-9);
        assert!((cost(price, &used, true) - 74.4).abs() < 1e-9);
    }

    #[test]
    fn a_long_openai_request_costs_twice_its_input_and_half_again_its_output() {
        let sol = price_of("gpt-6.2-sol").unwrap();
        let short = Billed { input: 100_000, output: 1_000_000, cache_read: 172_000, ..Billed::default() };
        assert!((cost(sol, &short, false) - (0.2 + 10.0 + 0.0172)).abs() < 1e-9);
        let long = Billed { cache_read: 172_001, ..short };
        assert!((cost(sol, &long, false) - (0.4 + 15.0 + 0.0344002)).abs() < 1e-9);
    }
}
