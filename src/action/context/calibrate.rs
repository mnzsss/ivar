//! `ivar context calibrate --captures`: request captures as samples for
//! `docs/guides/token-calibration.md`, steps 4 to 6.
//!
//! Only numbers and model family labels leave this module, and nothing is
//! written: updating the factor table stays a maintainer step.

use std::collections::BTreeMap;
use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::error::{Outcome, Report, WriteHuman};

use super::request_capture::{self, Calibration};

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.calibrate/1";

/// How far the guide widens the candidate range when it checks the target.
const WIDEN: f64 = 0.2;

#[derive(Debug, Clone, Serialize)]
pub struct CalibrateReport {
    pub schema: &'static str,
    pub families: Vec<Family>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Family {
    pub family: String,
    pub samples: u64,
    /// Captures of this family left out: no decoded body, no usable reported
    /// usage, an incomplete capture or a zero count.
    pub excluded: u64,
    /// The candidate `min`: 5th percentile, rounded down to two decimals.
    pub p5: Option<f64>,
    /// The candidate `max`: 95th percentile, rounded up to two decimals.
    pub p95: Option<f64>,
    /// Share of samples inside the current factor range.
    pub current_range_coverage: Option<f64>,
    /// Share inside the candidate range widened by 20% on each side.
    pub candidate_range_coverage: Option<f64>,
}

pub fn run(ctx: &Ctx) -> Outcome<CalibrateReport> {
    let layout = discover_hall(ctx)?;
    let mut samples: BTreeMap<&'static str, Vec<Calibration>> = BTreeMap::new();
    let mut excluded: BTreeMap<&'static str, u64> = BTreeMap::new();
    for id in request_capture::retained_sessions(&layout) {
        for (_, sample) in request_capture::samples(&layout, &id) {
            match request_capture::calibration(&sample) {
                Ok(done) => samples.entry(done.family).or_default().push(done),
                Err(family) => *excluded.entry(family).or_default() += 1,
            }
        }
    }
    let labels: std::collections::BTreeSet<_> =
        samples.keys().chain(excluded.keys()).copied().collect();
    let families = labels
        .into_iter()
        .map(|label| {
            summarise(
                label,
                samples.get(label).map_or(&[], Vec::as_slice),
                excluded.get(label).copied().unwrap_or_default(),
            )
        })
        .collect();
    Ok(Report::new(CalibrateReport {
        schema: SCHEMA,
        families,
    }))
}

pub(super) fn summarise(label: &str, samples: &[Calibration], excluded: u64) -> Family {
    let count = samples.len() as u64;
    if samples.is_empty() {
        return Family {
            family: label.to_owned(),
            samples: 0,
            excluded,
            p5: None,
            p95: None,
            current_range_coverage: None,
            candidate_range_coverage: None,
        };
    }
    let mut ratios: Vec<f64> = samples
        .iter()
        .map(|s| s.reported as f64 / s.o200k as f64)
        .collect();
    ratios.sort_by(f64::total_cmp);
    let min = round_down(percentile(&ratios, 5));
    let max = round_up(percentile(&ratios, 95));
    let share = |inside: usize| round4(inside as f64 / samples.len() as f64);
    let current = samples
        .iter()
        .filter(|s| (s.current.min..=s.current.max).contains(&s.reported))
        .count();
    let candidate = samples
        .iter()
        .filter(|s| {
            let o200k = s.o200k as f64;
            let reported = s.reported as f64;
            min * (1.0 - WIDEN) * o200k <= reported && reported <= max * (1.0 + WIDEN) * o200k
        })
        .count();
    Family {
        family: label.to_owned(),
        samples: count,
        excluded,
        p5: Some(min),
        p95: Some(max),
        current_range_coverage: Some(share(current)),
        candidate_range_coverage: Some(share(candidate)),
    }
}

/// The nearest-rank percentile of an ascending, non-empty list.
fn percentile(sorted: &[f64], p: usize) -> f64 {
    let rank = (p * sorted.len()).div_ceil(100).clamp(1, sorted.len());
    sorted.get(rank - 1).copied().unwrap_or_default()
}

fn round_down(x: f64) -> f64 {
    (x * 100.0 + 1e-9).floor() / 100.0
}

fn round_up(x: f64) -> f64 {
    (x * 100.0 - 1e-9).ceil() / 100.0
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

impl WriteHuman for CalibrateReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.families.iter().all(|f| f.samples == 0) {
            writeln!(w, "no samples")?;
        }
        for f in &self.families {
            let (Some(p5), Some(p95), Some(current), Some(candidate)) = (
                f.p5,
                f.p95,
                f.current_range_coverage,
                f.candidate_range_coverage,
            ) else {
                writeln!(w, "{}: 0 samples, {} excluded", f.family, f.excluded)?;
                continue;
            };
            writeln!(
                w,
                "{}: {} samples, {} excluded, p5 {p5:.2}, p95 {p95:.2}, current range {:.1}%, candidate range (widened 20%) {:.1}%",
                f.family,
                f.samples,
                f.excluded,
                current * 100.0,
                candidate * 100.0
            )?;
        }
        Ok(())
    }
}
