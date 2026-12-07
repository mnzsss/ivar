//! `ivar context`: what context a session receives, and what it costs.

pub mod diff;
pub mod forget;
pub mod inspect;
mod scan;
pub(crate) mod snapshot;

#[cfg(test)]
#[path = "../../../tests/unit/action/context/mod.rs"]
mod tests;
