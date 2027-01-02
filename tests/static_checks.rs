//! Checks that read the repository instead of running the binary: the
//! architecture rules, the generated command reference and documentation
//! links, the skill-sync golden vectors, and the shipped prose.
//!
//! `tests/static_checks.rs` is the sole Cargo integration-test entrypoint for
//! these checks. Each one lives in a module under `tests/static_checks/`.

#[path = "static_checks/architecture.rs"]
mod architecture;

#[path = "static_checks/automate_skill_text.rs"]
mod automate_skill_text;

#[path = "static_checks/boundaries.rs"]
mod boundaries;

#[path = "static_checks/checkpoint_skill_text.rs"]
mod checkpoint_skill_text;

#[path = "static_checks/cited_invocations.rs"]
mod cited_invocations;

#[path = "static_checks/cleanup_command_text.rs"]
mod cleanup_command_text;

#[path = "static_checks/command_text.rs"]
mod command_text;

#[path = "static_checks/configure_models_skill_text.rs"]
mod configure_models_skill_text;

#[path = "static_checks/context_skill_text.rs"]
mod context_skill_text;

#[path = "static_checks/contracts_guide.rs"]
mod contracts_guide;

#[path = "static_checks/cross_machine_docs.rs"]
mod cross_machine_docs;

#[path = "static_checks/deliver_skill_text.rs"]
mod deliver_skill_text;

#[path = "static_checks/doc_citations.rs"]
mod doc_citations;

#[path = "static_checks/capture_proxy_docs.rs"]
mod capture_proxy_docs;

#[path = "static_checks/doctor_skill_text.rs"]
mod doctor_skill_text;

#[path = "static_checks/docs_reference.rs"]
mod docs_reference;

#[path = "static_checks/global_skills_docs.rs"]
mod global_skills_docs;

#[path = "static_checks/execute_skill_text.rs"]
mod execute_skill_text;

#[path = "static_checks/execute_guard_preflight_text.rs"]
mod execute_guard_preflight_text;
#[path = "static_checks/execute_writer_recovery_text.rs"]
mod execute_writer_recovery_text;

#[path = "static_checks/linear_docs.rs"]
mod linear_docs;

#[path = "static_checks/linear_skill_text.rs"]
mod linear_skill_text;

#[path = "static_checks/mcp_proxied.rs"]
mod mcp_proxied;

#[path = "static_checks/memory_learning_skill_text.rs"]
mod memory_learning_skill_text;

#[path = "static_checks/memory_mcp_docs.rs"]
mod memory_mcp_docs;

#[path = "static_checks/plan_template_text.rs"]
mod plan_template_text;

#[path = "static_checks/promote_module_size.rs"]
mod promote_module_size;

#[path = "static_checks/shipped.rs"]
mod shipped;

#[path = "static_checks/skill.rs"]
mod skill;

#[path = "static_checks/subfeatures_skill_text.rs"]
mod subfeatures_skill_text;

#[path = "static_checks/t3_boundary.rs"]
mod t3_boundary;

#[path = "static_checks/workflows.rs"]
mod workflows;
