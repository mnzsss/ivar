#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::error::Failure;

// -- accessors, per variant: literals, not computed ---------------------

#[test]
fn claude_code_accessors() {
    let provider = Provider::ClaudeCode;
    assert_eq!(provider.id(), "claude-code");
    assert_eq!(provider.config_dir(), ".claude");
    assert_eq!(provider.instruction_file(), "CLAUDE.md");
    assert_eq!(provider.commands_dir(), ".claude/commands");
    assert_eq!(provider.skills_dir(), ".claude/skills");
    assert_eq!(provider.mcp_config_path(), ".mcp.json");
}

#[test]
fn opencode_accessors() {
    let provider = Provider::OpenCode;
    assert_eq!(provider.id(), "opencode");
    assert_eq!(provider.config_dir(), ".opencode");
    assert_eq!(provider.instruction_file(), "AGENTS.md");
    assert_eq!(provider.commands_dir(), ".opencode/commands");
    assert_eq!(provider.skills_dir(), ".opencode/skills");
    assert_eq!(provider.mcp_config_path(), "opencode.json");
}
#[test]
fn omp_accessors() {
    let provider = Provider::Omp;
    assert_eq!(provider.id(), "omp");
    assert_eq!(provider.config_dir(), ".omp");
    assert_eq!(provider.instruction_file(), "AGENTS.md");
    assert_eq!(provider.commands_dir(), ".omp/commands");
    assert_eq!(provider.skills_dir(), ".omp/skills");
    assert_eq!(provider.mcp_config_path(), ".omp/mcp.json");
}

/// Facts measured against codex-cli 0.172.0 (see `providers::codex`).
#[test]
fn codex_accessors() {
    let provider = Provider::Codex;
    assert_eq!(provider.id(), "codex");
    assert_eq!(provider.config_dir(), ".codex");
    assert_eq!(provider.instruction_file(), "AGENTS.md");
    assert_eq!(provider.commands_dir(), ".codex/prompts");
    assert!(!provider.has_commands());
    // Codex scans `.agents/skills` for repo skills, not `.codex/skills`.
    assert_eq!(provider.skills_dir(), ".agents/skills");
    assert_eq!(provider.mcp_config_path(), ".codex/config.toml");
    assert_eq!(provider.plugins_dir(), None);
    assert_eq!(provider.config_owner(), Provider::Codex);
}

/// Codex loads hooks from `hooks.json` and from `[[hooks.*]]` in
/// `config.toml`; both must be guard-protected.
#[test]
fn codex_hook_config_paths_list_every_file_codex_loads_hooks_from() {
    assert_eq!(
        Provider::Codex.hook_config_paths(),
        [".codex/hooks.json", ".codex/config.toml"]
    );
}

#[test]
fn opencode_hook_config_paths_cover_both_plugin_dir_spellings() {
    let paths = Provider::OpenCode.hook_config_paths();
    assert!(paths.contains(&".opencode/plugins"));
    assert!(paths.contains(&".opencode/plugin"));
    assert!(paths.contains(&".opencode/node_modules"));
}

#[test]
fn display_is_the_id() {
    assert_eq!(Provider::ClaudeCode.to_string(), "claude-code");
    assert_eq!(Provider::OpenCode.to_string(), "opencode");
    assert_eq!(Provider::Omp.to_string(), "omp");
    assert_eq!(Provider::Codex.to_string(), "codex");
}

// -- serde: Serialize is a bare string, never the variant name -----------

#[test]
fn serialize_is_the_wire_string_not_the_variant_name() {
    assert_eq!(
        serde_json::to_string(&Provider::ClaudeCode).unwrap(),
        r#""claude-code""#
    );
    assert_eq!(
        serde_json::to_string(&Provider::OpenCode).unwrap(),
        r#""opencode""#
    );
    assert_eq!(serde_json::to_string(&Provider::Omp).unwrap(), r#""omp""#);
    assert_eq!(
        serde_json::to_string(&Provider::Codex).unwrap(),
        r#""codex""#
    );
}

#[test]
fn deserializing_a_well_formed_id_round_trips() {
    let provider: Provider = serde_json::from_str(r#""claude-code""#).unwrap();
    assert_eq!(provider, Provider::ClaudeCode);

    let provider: Provider = serde_json::from_str(r#""opencode""#).unwrap();
    assert_eq!(provider, Provider::OpenCode);
    let provider: Provider = serde_json::from_str(r#""omp""#).unwrap();
    assert_eq!(provider, Provider::Omp);
}

/// A hand-edited `ivar.json` naming a harness that does not exist must fail
/// clearly, naming the valid options — not panic, and not silently pick a
/// default.
#[test]
fn deserializing_an_unknown_id_fails_naming_the_valid_options() {
    let result: Result<Provider, _> = serde_json::from_str(r#""claude""#);
    let error = result.expect_err("unknown id must be rejected");
    let message = error.to_string();
    assert!(message.contains("claude-code"));
    assert!(message.contains("opencode"));
    assert!(message.contains("omp"));
}

// -- FromStr agrees with Deserialize --------------------------------------

#[test]
fn from_str_accepts_every_id() {
    assert_eq!(
        "claude-code".parse::<Provider>().unwrap(),
        Provider::ClaudeCode
    );
    assert_eq!("opencode".parse::<Provider>().unwrap(), Provider::OpenCode);
    assert_eq!("omp".parse::<Provider>().unwrap(), Provider::Omp);
    assert_eq!("codex".parse::<Provider>().unwrap(), Provider::Codex);
}

#[test]
fn from_str_and_deserialize_agree_on_an_unknown_id() {
    let from_str_error = "claude".parse::<Provider>().unwrap_err();
    let deserialize_error = serde_json::from_str::<Provider>(r#""claude""#).unwrap_err();
    assert_eq!(from_str_error.to_string(), deserialize_error.to_string());
}

#[test]
fn from_str_error_names_the_rejected_value() {
    let error = "not-a-provider".parse::<Provider>().unwrap_err();
    assert_eq!(
        error,
        InvalidProvider::UnknownId {
            given: "not-a-provider".to_owned()
        }
    );
}

// -- InvalidProvider -> Failure -------------------------------------------

#[test]
fn invalid_provider_converts_to_a_blocked_failure_with_a_fix_naming_the_options() {
    let failure: Failure = InvalidProvider::UnknownId {
        given: "claude".to_owned(),
    }
    .into();
    assert_eq!(failure.code, "provider.unknown_id");
    assert_eq!(failure.fix_actions.len(), 1);
    assert!(failure.fix_actions[0].safe);
    assert!(failure.fix_actions[0].what.contains("claude-code"));
    assert!(failure.fix_actions[0].what.contains("opencode"));
    assert!(failure.fix_actions[0].what.contains("omp"));
}

// -- T3 -------------------------------------------------------------------

#[test]
fn t3_hosts_claude_code_so_it_answers_with_claudes_paths() {
    let provider = Provider::T3;
    assert_eq!(provider.id(), "t3");
    assert_eq!(provider.config_owner(), Provider::ClaudeCode);
    assert_eq!(provider.config_dir(), ".claude");
    assert_eq!(provider.instruction_file(), "CLAUDE.md");
    assert_eq!(provider.commands_dir(), ".claude/commands");
    assert_eq!(provider.skills_dir(), ".claude/skills");
    assert_eq!(provider.mcp_config_path(), ".mcp.json");
    assert_eq!(provider.plugins_dir(), None);
    assert_eq!(
        provider.hook_config_paths(),
        Provider::ClaudeCode.hook_config_paths()
    );
}

#[test]
fn all_holds_exactly_the_providers_that_own_their_config() {
    for provider in Provider::SELECTABLE {
        assert_eq!(
            Provider::ALL.contains(&provider),
            provider.config_owner() == provider,
            "{provider}"
        );
    }
    assert_eq!(Provider::ALL.len(), 4);
    assert_eq!(Provider::SELECTABLE.len(), 5);
}

#[test]
fn from_str_and_serde_accept_t3_and_the_unknown_id_error_names_it() {
    assert_eq!("t3".parse::<Provider>().unwrap(), Provider::T3);
    assert_eq!(serde_json::to_string(&Provider::T3).unwrap(), r#""t3""#);
    let message = "claude".parse::<Provider>().unwrap_err().to_string();
    assert!(message.contains("claude-code, opencode, omp, codex, t3"));
}

// -- SELECTABLE is exhaustive ---------------------------------------------

/// The cheap way to make forgetting a new variant in `SELECTABLE` a compile
/// error: this `match` has no wildcard arm, so adding a variant to
/// `Provider` without adding it here fails to compile, forcing the two to
/// stay in lockstep.
#[test]
fn all_is_exhaustive() {
    fn covers_every_variant(provider: Provider) {
        match provider {
            Provider::ClaudeCode
            | Provider::OpenCode
            | Provider::Omp
            | Provider::Codex
            | Provider::T3 => {}
        }
    }

    for provider in Provider::SELECTABLE {
        covers_every_variant(provider);
    }
}

#[test]
fn each_provider_reads_the_user_s_instructions_from_one_file() {
    let files = Provider::SELECTABLE.map(|provider| (provider, provider.user_instructions_file()));
    assert_eq!(
        files,
        [
            (Provider::ClaudeCode, ".claude/CLAUDE.md"),
            (Provider::OpenCode, ".config/opencode/AGENTS.md"),
            (Provider::Omp, ".omp/agent/AGENTS.md"),
            (Provider::Codex, ".codex/AGENTS.md"),
            (Provider::T3, ".claude/CLAUDE.md"),
        ]
    );
}

// -- T3 thread id -----------------------------------------------------------

#[test]
fn a_t3_thread_id_accepts_a_uuid_and_other_ids_of_its_alphabet() {
    let uuid = "6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33";
    assert_eq!(T3ThreadId::new(uuid).unwrap().to_string(), uuid);
    assert!(T3ThreadId::new("thread:Ab_1.2").is_ok());
    assert!(T3ThreadId::new("a".repeat(128)).is_ok());
}

#[test]
fn a_t3_thread_id_refuses_what_is_outside_its_rule() {
    let too_long = "a".repeat(129);
    for value in ["", "a b", "a/b", "é", too_long.as_str()] {
        assert!(T3ThreadId::new(value).is_err(), "{value:?}");
    }
}

#[test]
fn a_t3_thread_id_is_checked_when_deserialized() {
    assert!(serde_json::from_str::<T3ThreadId>(r#""abc""#).is_ok());
    assert!(serde_json::from_str::<T3ThreadId>(r#""a/b""#).is_err());
}
