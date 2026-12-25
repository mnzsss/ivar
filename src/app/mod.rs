//! The binary's composition root — dispatch and rendering — the only layer
//! allowed to reach every other one.

mod agent_dispatch;
mod automation_dispatch;
mod brief;
mod capture;
mod feature_dispatch;
mod feature_remote_dispatch;
mod graph_dispatch;
mod init_dispatch;
mod mcp_dispatch;
mod memory_dispatch;
mod notice;
mod planning_dispatch;
mod provider_dispatch;
mod repo_dispatch;
mod respond;
pub mod run;
mod session_dispatch;
mod skill_dispatch;
mod workflow_dispatch;
