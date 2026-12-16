//! Adding usage up without inventing it: a value is a sum only of what was
//! observed, and a field nobody observed stays `unknown`, never zero.

use std::collections::BTreeSet;

use serde::Serialize;

use super::super::Count;
use crate::domain::context::pricing::PRICING_VERSION;
use crate::store::memory::telemetry::Totals;

/// How much of the units behind a field reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Complete,
    Partial,
    None,
}

impl Level {
    fn of(known: usize, units: usize) -> Self {
        if known == units {
            Self::Complete
        } else if known == 0 {
            Self::None
        } else {
            Self::Partial
        }
    }
}

/// The coverage of each field of a [`Usage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldCoverage {
    pub input: Level,
    pub output: Level,
    pub cache_read: Level,
    pub cache_written: Level,
    pub requests: Level,
    pub cost: Level,
}

/// The usage of one session or of a whole feature.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usage {
    pub requests: Count,
    pub input: Count,
    pub output: Count,
    pub cache_read: Count,
    pub cache_written: Count,
    pub cost_usd: Option<f64>,
    /// `reported`, `pricing`, `mixed` or `unknown`.
    pub cost_source: String,
    pub pricing_version: String,
    pub coverage: FieldCoverage,
}

#[derive(Debug, Clone, Copy, Default)]
struct Field {
    sum: u64,
    known: usize,
}

impl Field {
    fn add(&mut self, value: Option<u64>) {
        if let Some(value) = value {
            self.sum = self.sum.saturating_add(value);
            self.known += 1;
        }
    }

    fn merge(&mut self, other: Self) {
        self.sum = self.sum.saturating_add(other.sum);
        self.known += other.known;
    }

    fn count(self, units: usize) -> Count {
        Count((self.known == units).then_some(self.sum))
    }
}

/// What a session or the feature adds up from, one unit per native session.
/// Merging accumulators adds their parts, so a total equals the sum of its
/// sessions by construction.
#[derive(Debug, Clone, Default)]
pub(super) struct Acc {
    units: usize,
    requests: Field,
    input: Field,
    output: Field,
    cache_read: Field,
    cache_written: Field,
    cost: Field,
    cost_sum: f64,
    sources: BTreeSet<String>,
    pricing: BTreeSet<String>,
}

impl Acc {
    /// A native session nobody could count: it makes every field unknown.
    pub(super) fn uncounted(&mut self) {
        self.units += 1;
    }

    /// A native session read from stored totals; more than one row for the
    /// same id add up as one unit.
    pub(super) fn counted(&mut self, rows: &[Totals]) {
        self.units += 1;
        let all = |pick: fn(&Totals) -> Option<u64>| rows.iter().map(pick).sum::<Option<u64>>();
        self.requests.add(all(|t| Some(t.requests)));
        self.input.add(all(|t| Some(t.input)));
        self.output.add(all(|t| Some(t.output)));
        // Nothing requested means nothing cached: that is known, not missing.
        self.cache_read.add(all(|t| {
            t.cache_read.or_else(|| (t.requests == 0).then_some(0))
        }));
        self.cache_written.add(all(|t| {
            t.cache_write.or_else(|| (t.requests == 0).then_some(0))
        }));
        let cost: Option<f64> = rows
            .iter()
            .map(|t| t.cost_usd.or_else(|| (t.requests == 0).then_some(0.0)))
            .sum::<Option<f64>>();
        if let Some(cost) = cost {
            self.cost.known += 1;
            self.cost_sum += cost;
            for t in rows.iter().filter(|t| t.cost_usd.is_some()) {
                self.sources.insert(t.cost_source.clone());
            }
        }
        self.pricing
            .extend(rows.iter().map(|t| t.pricing_version.clone()));
    }

    pub(super) fn merge(&mut self, other: &Self) {
        self.units += other.units;
        self.requests.merge(other.requests);
        self.input.merge(other.input);
        self.output.merge(other.output);
        self.cache_read.merge(other.cache_read);
        self.cache_written.merge(other.cache_written);
        self.cost.merge(other.cost);
        self.cost_sum += other.cost_sum;
        self.sources.extend(other.sources.iter().cloned());
        self.pricing.extend(other.pricing.iter().cloned());
    }

    /// Native sessions with no value, and all of them.
    pub(super) fn units(&self) -> (usize, usize) {
        (self.requests.known, self.units)
    }

    pub(super) fn usage(&self) -> Usage {
        let n = self.units;
        let cost_known = self.cost.known == n;
        let cost_source = if !cost_known {
            "unknown".to_owned()
        } else if self.sources.len() > 1 {
            "mixed".to_owned()
        } else {
            // Only zero-request sessions: nothing was priced, nothing cost.
            self.sources
                .iter()
                .next()
                .cloned()
                .unwrap_or_else(|| "reported".to_owned())
        };
        let pricing_version = match self.pricing.len() {
            0 => PRICING_VERSION.to_owned(),
            1 => self.pricing.iter().next().cloned().unwrap_or_default(),
            _ => "mixed".to_owned(),
        };
        Usage {
            requests: self.requests.count(n),
            input: self.input.count(n),
            output: self.output.count(n),
            cache_read: self.cache_read.count(n),
            cache_written: self.cache_written.count(n),
            cost_usd: cost_known.then_some(self.cost_sum),
            cost_source,
            pricing_version,
            coverage: FieldCoverage {
                input: Level::of(self.input.known, n),
                output: Level::of(self.output.known, n),
                cache_read: Level::of(self.cache_read.known, n),
                cache_written: Level::of(self.cache_written.known, n),
                requests: Level::of(self.requests.known, n),
                cost: Level::of(self.cost.known, n),
            },
        }
    }
}
