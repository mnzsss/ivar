//! Black-box tests that drive the compiled `ivar` binary through hall
//! lifecycle verbs outside delivery, graph and the persona scenarios.
//!
//! `tests/cli.rs` is the sole Cargo integration-test entrypoint for these
//! tests. Each scope lives in a module under `tests/cli/` and reaches the
//! shared helpers as `crate::common`.

#[path = "support/integration.rs"]
mod common;

#[path = "delivery/support.rs"]
mod delivery_support;

#[path = "cli/agent.rs"]
mod agent;

#[path = "cli/session_global_skills.rs"]
mod session_global_skills;

#[path = "cli/cli_styling.rs"]
mod cli_styling;
#[path = "cli/context_feature.rs"]
mod context_feature;
#[path = "cli/context_m1.rs"]
mod context_m1;
#[path = "cli/context_optimize.rs"]
mod context_optimize;

#[path = "cli/context_repo_size.rs"]
mod context_repo_size;

#[path = "cli/context_usage.rs"]
mod context_usage;

#[path = "cli/context_task.rs"]
mod context_task;

#[path = "cli/checkpoint_skill_sync.rs"]
mod checkpoint_skill_sync;

#[path = "cli/automation_decisions.rs"]
mod automation_decisions;

#[path = "cli/automation_scan.rs"]
mod automation_scan;

#[path = "cli/chdir_flag.rs"]
mod chdir_flag;

#[path = "cli/compact_flag.rs"]
mod compact_flag;

#[path = "cli/doctor_context.rs"]
mod doctor_context;

#[path = "cli/doctor_exit_codes.rs"]
mod doctor_exit_codes;

#[path = "cli/execute_pause.rs"]
mod execute_pause;

#[path = "cli/feature_cleanup.rs"]
mod feature_cleanup;

#[path = "cli/feature_list_remote.rs"]
mod feature_list_remote;

#[path = "cli/feature_promote_fetch.rs"]
mod feature_promote_fetch;

#[path = "cli/feature_remote.rs"]
mod feature_remote;

#[path = "cli/feature_remote_pull.rs"]
mod feature_remote_pull;

#[path = "cli/feature_remote_pull_safety.rs"]
mod feature_remote_pull_safety;

#[path = "cli/feature_rename_snapshot.rs"]
mod feature_rename_snapshot;

#[path = "cli/hall_sync.rs"]
mod hall_sync;

#[path = "cli/hall_sync_health.rs"]
mod hall_sync_health;

#[path = "cli/hall_sync_snapshots.rs"]
mod hall_sync_snapshots;

#[path = "cli/hall_sync_triggers.rs"]
mod hall_sync_triggers;

#[path = "cli/init.rs"]
mod init;

#[path = "cli/mcp_add.rs"]
mod mcp_add;
#[path = "cli/mcp_auth.rs"]
mod mcp_auth;

#[path = "cli/mcp_edit_remove.rs"]
mod mcp_edit_remove;

#[path = "cli/mcp_explain.rs"]
mod mcp_explain;
#[path = "cli/mcp_health.rs"]
mod mcp_health;
#[path = "cli/mcp_proxy.rs"]
mod mcp_proxy;

#[path = "cli/memory_brief.rs"]
mod memory_brief;

#[path = "cli/memory_capture.rs"]
mod memory_capture;

#[path = "cli/memory_capture_contract.rs"]
mod memory_capture_contract;

#[path = "cli/memory_handoffs_contract.rs"]
mod memory_handoffs_contract;

#[path = "cli/memory_handoff_cli.rs"]
mod memory_handoff_cli;

#[path = "cli/memory_mcp_contract.rs"]
mod memory_mcp_contract;

#[path = "cli/memory_pages_contract.rs"]
mod memory_pages_contract;

#[path = "cli/memory_retrieval_contract.rs"]
mod memory_retrieval_contract;

#[path = "cli/memory_read_only.rs"]
mod memory_read_only;

#[path = "cli/memory_review_contract.rs"]
mod memory_review_contract;

#[path = "cli/nested_subfeatures.rs"]
mod nested_subfeatures;

#[path = "cli/planning_approval.rs"]
mod planning_approval;

#[path = "cli/plan_lint.rs"]
mod plan_lint;

#[path = "cli/provider_default.rs"]
mod provider_default;

#[path = "cli/repo_create.rs"]
mod repo_create;

#[path = "cli/repo_relations.rs"]
mod repo_relations;

#[path = "cli/script_approval.rs"]
mod script_approval;
#[path = "cli/script_list.rs"]
mod script_list;

#[path = "cli/linear_approve.rs"]
mod linear_approve;
#[path = "cli/linear_create.rs"]
mod linear_create;
#[path = "cli/linear_deliver.rs"]
mod linear_deliver;
#[path = "cli/linear_integrate.rs"]
mod linear_integrate;
#[path = "cli/linear_link.rs"]
mod linear_link;
#[path = "cli/linear_refresh.rs"]
mod linear_refresh;
#[path = "cli/linear_run.rs"]
mod linear_run;
#[path = "cli/linear_support.rs"]
mod linear_support;

#[path = "cli/shipped_commands.rs"]
mod shipped_commands;

#[path = "cli/skill_global.rs"]
mod skill_global;
#[path = "cli/skill_global_instructions.rs"]
mod skill_global_instructions;
#[path = "cli/skill_global_sync.rs"]
mod skill_global_sync;
#[path = "cli/skill_toggle.rs"]
mod skill_toggle;

#[path = "cli/sync.rs"]
mod sync;

#[path = "cli/sync_mcp_rename.rs"]
mod sync_mcp_rename;

#[path = "cli/view_dir_lazygit.rs"]
mod view_dir_lazygit;

#[path = "cli/workflow_cooldown.rs"]
mod workflow_cooldown;

#[path = "cli/workflow_override.rs"]
mod workflow_override;

#[path = "cli/workflow_policy.rs"]
mod workflow_policy;

#[path = "cli/workflow_run_guard.rs"]
mod workflow_run_guard;

#[path = "cli/workflow_writers.rs"]
mod workflow_writers;

#[path = "cli/workspace_open.rs"]
mod workspace_open;

#[path = "cli/profile.rs"]
mod profile;
