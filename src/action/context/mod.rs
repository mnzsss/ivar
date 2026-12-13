//! `ivar context`: what context a session receives, and what it costs.

pub mod capabilities;
mod catalog;
pub mod diff;
pub mod forget;
pub(crate) mod gateway;
pub mod inspect;
pub mod optimize;
pub mod profile;
pub mod report;
mod scan;
pub(crate) mod snapshot;
pub(crate) mod usage;

#[cfg(test)]
#[path = "../../../tests/unit/action/context/mod.rs"]
mod tests;
