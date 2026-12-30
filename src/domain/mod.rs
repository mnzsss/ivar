//! The types and invariants, with no I/O anywhere.
//!
//! `domain` may import [`crate::error`] and nothing else from this crate. Not
//! `store`, not `git`, not `infra`. That is what makes the rules here testable
//! without a temp directory, and what stops them from scattering into the verbs
//! that use them.
//!
//! What belongs here: what a valid promotion is, how hall health is derived, which
//! branch a repo resolves to for a given feature, what a well-formed name looks
//! like. What does not: reading it, writing it, or shelling out about it.

pub mod agent;
pub mod automation;
pub mod capability;
pub mod context;
pub mod contract;
pub mod coordination;
pub mod delivery_event;
pub mod discovery;
pub mod existing_automation;
pub mod feature;
pub mod feedback;
pub mod finding;
pub mod fingerprint;
pub mod global;
pub mod graph;
pub mod guard;
pub mod harness_profile;
pub mod health;
pub mod linear;
pub mod markdown;
pub mod mcp;
pub mod memory_anchor;
pub mod memory_page;
pub mod memory_rank;
pub mod memory_review;
pub mod name;
pub mod observation;
pub mod plan;
pub mod plan_commands;
pub mod plan_lint;
pub mod provider;
pub mod repetition;
pub mod sanitize;
pub mod script;
pub mod script_approval;
pub mod session;
pub mod skill;
pub mod skill_sync;
pub mod upgrade;
pub mod workflow;
