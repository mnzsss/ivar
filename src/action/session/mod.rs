//! `ivar session` — open a session: a view dir over a feature's promoted
//! repos, an agent running in it, and the TUI that ties them together.
//!
//! This slice's additions: `connect` (re-bind to a live session),
//! `conversion` (bind a discovery session to a feature, one-way), `launch` (the
//! single provider-launch builder both the TUI path and the sandbox launcher go
//! through, plus the binary guard), the shared `lookup` (finding sessions on
//! disk by id-prefix and/or feature), the lifecycle pair `stop` (end a detached
//! session) and `prune` (remove dead sessions), and the `relay` verb (a thin
//! alias over `start --relay`).

pub(crate) mod agents;
pub(crate) mod base_view;
pub mod connect;
pub mod conversion;
pub mod env;
pub mod env_cmd;
pub mod guard;
pub mod guard_cmd;
pub(crate) mod hook;
pub(crate) mod instructions;
pub(crate) mod launch;
pub mod list;
pub(crate) mod lookup;
pub mod prune;
pub mod relay;
pub(crate) mod repo_skills;
pub(crate) mod request_capture;
pub mod sandbox;
pub mod start;
pub mod stop;
#[allow(dead_code)] // Used by the subsequent T3 session integration.
pub(crate) mod t3_thread;
pub(crate) mod view;
