//! What tokens cost. All amounts are whole billionths of a dollar, and what is left over is rounded up.

use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};

use super::Use;

/// The day when the prices below were read on the pages of the providers.
pub const CHECKED: Date = date(2026, 12, 29);

/// The most tokens of input for which these prices hold. Above it Haiku 5.5 costs five times as much. The
/// gate never sends so much.
pub const MOST_INPUT: u64 = 100_000;

const MILLION: u128 = 1_000_000;

/// For a million tokens, in billionths of a dollar. The ledger stores these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prices {
    /// Neither from the cache nor written to it.
    pub input: u64,
    pub cached: u64,
    pub written: u64,
    pub output: u64,
    /// For the request itself.
    pub request: u64,
}

impl Prices {
    pub(super) fn map(&self, change: impl Fn(u64) -> u64) -> Self {
        Prices {
            input: change(self.input),
            cached: change(self.cached),
            written: change(self.written),
            output: change(self.output),
            request: change(self.request),
        }
    }

    /// What a use costs, whatever its own `cost` says. `None` when these prices do not hold for it, or it
    /// cannot be right.
    pub fn cost(&self, used: &Use) -> Option<u64> {
        let plain = used
            .input
            .checked_sub(used.cached.checked_add(used.written)?)?;
        if used.input > MOST_INPUT {
            return None;
        }
        let parts = [
            (plain, self.input),
            (used.cached, self.cached),
            (used.written, self.written),
            (used.output, self.output),
        ];
        let parts = parts.map(|(tokens, price)| u128::from(tokens) * u128::from(price));
        let sum = parts.into_iter().try_fold(0, u128::checked_add)?;
        u64::try_from(sum.div_ceil(MILLION))
            .ok()?
            .checked_add(self.request)
    }
}

/// The prices of a model that the app suggests, by the name that its own provider gives it.
pub fn of(model: &str) -> Option<Prices> {
    // Both cost the same. `written` is for the shortest time in the cache, which we ask for.
    matches!(model, "gpt-6-luna" | "claude-haiku-5-5").then_some(Prices {
        input: 100_000_000,
        cached: 10_000_000,
        written: 125_000_000,
        output: 500_000_000,
        request: 0,
    })
}

/// Reads an amount in dollars, times ten to a power, such as 6 for the price of a million tokens when the
/// text has that of one. `None` for a negative amount, one that is too large, and anything else.
pub fn billionths(dollars: &str, times_ten_to: i32) -> Option<u64> {
    /// More than any price needs, and few enough for `u128`.
    const MAX_LENGTH: usize = 38;
    let (number, exponent) = match dollars.split_once(['e', 'E']) {
        Some((number, exponent)) => (number, exponent.parse::<i32>().ok()?),
        None => (dollars, 0),
    };
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    let digits = format!("{whole}{part}");
    let is_number = digits.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || digits.len() > MAX_LENGTH || !is_number {
        return None;
    }
    let digits: u128 = digits.parse().ok()?;
    if digits == 0 {
        return Some(0);
    }
    let places = exponent
        .checked_add(9 + times_ten_to)?
        .checked_sub(part.len() as i32)?;
    let ten_to = 10_u128.checked_pow(places.unsigned_abs());
    let amount = match places {
        0.. => digits.checked_mul(ten_to?)?,
        // Divided by more than any number here, something is still left over.
        _ => ten_to.map_or(1, |ten_to| digits.div_ceil(ten_to)),
    };
    amount.try_into().ok()
}

/// An amount as dollars, for a provider.
pub(super) fn dollars(billionths: u64) -> String {
    const DOLLAR: u64 = 1_000_000_000;
    format!("{}.{:09}", billionths / DOLLAR, billionths % DOLLAR)
}
