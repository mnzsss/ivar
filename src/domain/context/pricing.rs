//! The prices ivar uses when a harness reports no cost. A table versioned with
//! the binary: `ivar doctor` warns once it is older than [`STALE_AFTER_DAYS`].

use super::usage::Request;
use crate::domain::session::epoch_secs_from_rfc3339;

/// The date the table was read from the vendor's price list.
pub const PRICING_VERSION: &str = "2026-12-07";
pub const STALE_AFTER_DAYS: i64 = 90;

/// USD per million tokens.
struct Price {
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
}

const fn price(input: f64, write_5m: f64, write_1h: f64, read: f64, output: f64) -> Price {
    Price {
        input,
        write_5m,
        write_1h,
        read,
        output,
    }
}

/// Haiku 5.5 costs more for a prompt above this many tokens.
const HAIKU_TIER: u64 = 100_000;

/// The price of `model`, matched exactly or as a dated release of it.
fn lookup(model: &str, input: u64) -> Option<Price> {
    let name = match model.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => model,
    };
    Some(match name {
        "claude-fable-5-2" | "claude-mythos-5-2" => price(8.0, 10.0, 16.0, 0.20, 40.0),
        "claude-fable-5-1" | "claude-mythos-5-1" => price(10.0, 12.5, 20.0, 0.25, 50.0),
        "claude-fable-5" | "claude-mythos-5" => price(10.0, 12.5, 20.0, 1.0, 50.0),
        "claude-opus-5-5" => price(4.0, 5.0, 8.0, 0.20, 20.0),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6"
        | "claude-opus-4-5" => price(5.0, 6.25, 10.0, 0.50, 25.0),
        "claude-opus-4-1" => price(15.0, 18.75, 30.0, 1.50, 75.0),
        "claude-sonnet-5-5" => price(2.0, 2.5, 4.0, 0.10, 10.0),
        "claude-sonnet-5" => price(2.0, 2.5, 4.0, 0.20, 10.0),
        "claude-sonnet-4-6" | "claude-sonnet-4-5" => price(3.0, 3.75, 6.0, 0.30, 15.0),
        "claude-haiku-5-5" if input > HAIKU_TIER => price(0.50, 0.625, 1.0, 0.05, 2.50),
        "claude-haiku-5-5" => price(0.10, 0.125, 0.20, 0.01, 0.50),
        "claude-haiku-4-5" => price(1.0, 1.25, 2.0, 0.10, 5.0),
        _ => return None,
    })
}

/// The cost of one request, or `None` when its model has no price here.
#[must_use]
pub fn cost(request: &Request) -> Option<f64> {
    let price = lookup(request.model.as_deref()?, request.input)?;
    let read = request.cache_read.unwrap_or_default();
    let write = request.cache_write.unwrap_or_default();
    let write_1h = request.cache_write_1h.unwrap_or_default().min(write);
    let fresh = request.input.saturating_sub(read + write);
    let total = fresh as f64 * price.input
        + read as f64 * price.read
        + (write - write_1h) as f64 * price.write_5m
        + write_1h as f64 * price.write_1h
        + request.output as f64 * price.output;
    Some(total / 1_000_000.0)
}

/// Whether the table is older than [`STALE_AFTER_DAYS`] at `now`.
#[must_use]
pub fn is_stale(now_epoch_secs: i64) -> bool {
    epoch_secs_from_rfc3339(&format!("{PRICING_VERSION}T00:00:00Z"))
        .is_some_and(|written| now_epoch_secs - written > STALE_AFTER_DAYS * 86_400)
}
