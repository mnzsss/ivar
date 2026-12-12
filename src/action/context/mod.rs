//! `ivar context`: what context a session receives, and what it costs.

pub mod capabilities;
mod catalog;
pub mod diff;
pub mod forget;
pub(crate) mod gateway;
pub mod inspect;
pub mod profile;
pub mod report;
mod scan;
pub(crate) mod snapshot;
pub mod suggest;
pub(crate) mod task_sources;
pub(crate) mod usage;

#[cfg(test)]
#[path = "../../../tests/unit/action/context/mod.rs"]
mod tests;
