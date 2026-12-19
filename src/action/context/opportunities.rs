//! Conservative summaries of historical skill-selection evidence.
//!
//! Current tool observations do not prove which task packet or skill catalog a
//! session received, so callers must mark that evidence incomplete.

#[derive(Debug)]
pub(super) struct Evidence {
    pub complete: bool,
    pub exposed: bool,
    pub eligible: u64,
    pub selected: u64,
    pub missing_reason: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub(super) struct OpportunitySummary {
    pub status: &'static str,
    pub reason: Option<String>,
    pub eligible: Option<u64>,
    pub selected: Option<u64>,
    pub missed: Option<u64>,
    pub rate: Option<f64>,
}

fn unknown(reason: String) -> OpportunitySummary {
    OpportunitySummary {
        status: "unknown",
        reason: Some(reason),
        eligible: None,
        selected: None,
        missed: None,
        rate: None,
    }
}

pub(super) fn summarize(e: &Evidence) -> OpportunitySummary {
    if let Some(reason) = &e.missing_reason {
        return unknown(reason.clone());
    }
    if !e.complete {
        return unknown("historical evidence is incomplete".to_owned());
    }
    if e.selected > e.eligible {
        return unknown("selected count exceeds eligible count".to_owned());
    }
    if e.eligible > 0 && !e.exposed {
        return unknown("eligible tasks exist but historical exposure is not confirmed".to_owned());
    }
    if !e.exposed {
        return OpportunitySummary {
            status: "no_exposure",
            reason: None,
            eligible: Some(0),
            selected: Some(0),
            missed: Some(0),
            rate: None,
        };
    }
    let missed = e.eligible - e.selected;
    OpportunitySummary {
        status: if e.eligible == 0 {
            "no_demand"
        } else if missed > 0 {
            "missed"
        } else {
            "selected"
        },
        reason: None,
        eligible: Some(e.eligible),
        selected: Some(e.selected),
        missed: Some(missed),
        rate: (e.eligible > 0).then(|| e.selected as f64 / e.eligible as f64),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/opportunities.rs"]
mod tests;
