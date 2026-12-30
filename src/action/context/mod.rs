//! `ivar context`: what context a session receives, and what it costs.

pub mod bind;
pub mod calibrate;
pub mod capabilities;
pub mod capture;
mod catalog;
pub mod check;
mod consumption;
pub mod diff;
mod first_request;
pub mod forget;
pub(crate) mod gateway;
pub mod inspect;
mod opportunities;
pub mod optimize;
pub mod outcomes;
pub mod profile;
pub mod report;
pub(crate) mod request_capture;
mod scan;
mod selection;
pub mod skill_categories;
pub(crate) mod snapshot;
pub mod suggest;
mod task_records;
pub(crate) mod task_sources;
pub(crate) mod tool_usage;
pub(crate) mod usage;
pub mod usage_view;

pub(crate) use catalog::hall_bearer;

#[cfg(test)]
#[path = "../../../tests/unit/action/context/mod.rs"]
mod tests;
