#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::feature::GateState;

mod apply;
mod attribution;
mod contracts;
mod credentials;
mod draft;
mod events;
pub(super) mod fixture;
mod land;
mod linear_skip;
mod memory_gate;
mod memory_review;
mod memory_review_confirm;
mod memory_review_records;
mod merged_pr;
mod metadata;
mod ordering;
mod plan_skip;
mod pr_metadata;
mod prefixed;
mod preview;
mod preview_human;
mod pull_request;
mod push;
mod run_gate;
