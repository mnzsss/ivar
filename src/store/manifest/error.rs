//! Everything that can go wrong reading or writing `ivar.json`, and how each
//! becomes a user-facing [`Failure`].
//!
//! [`Error`] is the manifest module's own error type; its `Failure`
//! conversion is the single place a manifest problem acquires a code, an
//! expected/actual pair, and a fix action.

use crate::domain::name::RepoName;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::store::versioned;

use super::model::provider_ids;

/// Everything that can go wrong reading or writing `ivar.json`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Something failed at the [`Store`] layer: I/O, invalid JSON, an unknown
    /// key, a schema version newer than this binary understands, or the
    /// committed-file write policy. Delegates its `Failure` conversion
    /// entirely to the wrapped error, which already has its own code and fix
    /// action.
    #[error(transparent)]
    Store(#[from] versioned::Error),

    /// The file has no `version` field, or one that is not a JSON number. See
    /// the "Why v1 and not v2" section of the module doc comment: `ivar.json`
    /// has no v0, so unversioned data is not an `ivar.json` at all, not a file
    /// silently adopted as one.
    #[error("{path}: has no `version` field (or a non-numeric one); this is not an ivar.json")]
    MissingVersion { path: camino::Utf8PathBuf },

    /// `providers.default` does not appear in `providers.available`.
    #[error("default provider `{default}` is not in `providers.available`")]
    DefaultProviderNotAvailable {
        default: Provider,
        available: Vec<Provider>,
    },

    /// A hosted provider is listed without the provider that hosts it.
    #[error("provider `{provider}` needs `{host}` in `providers.available`")]
    HostedProviderNeedsHost { provider: Provider, host: Provider },

    /// `providers.available` is empty.
    #[error("`providers.available` must not be empty")]
    NoAvailableProviders,

    /// Two repos share the same `name`.
    #[error("repo name `{name}` is used by more than one repo")]
    DuplicateRepoName { name: RepoName },

    /// A repo's `url` is empty or blank.
    ///
    /// Not a path-safety concern — a remote URL is never joined onto disk — but
    /// it is the difference between a `Failure` that names the offending repo
    /// and a raw `git clone` error the first time someone runs `ivar sync`.
    #[error("repo `{name}` has an empty `url`")]
    EmptyRepoUrl { name: RepoName },

    #[error("repo `{name}` has ref_prefix `{prefix}`, expected `repos/{name}/`")]
    InvalidRefPrefix { name: RepoName, prefix: String },

    /// A repo's `checks` list contains a blank command. A blank entry would
    /// run nothing and be recorded as a silent pass — the difference between
    /// naming the offending entry and believing an integration was verified
    /// when no command actually ran.
    #[error("repo `{name}` has an empty check at index {index}")]
    EmptyRepoCheck { name: RepoName, index: usize },

    /// A repo named `name` is not in `self.repos` — `ivar repo remove` was
    /// asked to remove something the hall does not know about.
    #[error("repo `{name}` is not in ivar.json")]
    RepoNotFound { name: RepoName },

    /// `ivar migrate --rollback` was asked to roll back a file that is not at
    /// the version this build writes.
    #[error("{path}: is at version {found}, so there is no migration to roll back")]
    RollbackNotApplicable {
        path: camino::Utf8PathBuf,
        found: u32,
    },

    /// A rollback would drop settings the previous version cannot hold.
    #[error("{path}: uses {}, which the previous version cannot hold", .lost.join(", "))]
    RollbackWouldLose {
        path: camino::Utf8PathBuf,
        lost: Vec<String>,
    },

    /// Two MCP server definitions in `mcp` share the same `name`.
    #[error("MCP server name `{name}` is used by more than one definition")]
    DuplicateMcpServerName { name: String },

    /// An MCP server definition uses an unsupported transport.
    #[error("MCP server `{name}` uses unsupported transport `{transport}`")]
    InvalidMcpType { name: String, transport: String },

    /// An MCP server definition violates its transport invariants.
    #[error("MCP server `{name}` has an invalid configuration: {reason}")]
    InvalidMcpServerDefinition { name: String, reason: String },

    /// A `graph.paths` entry is not a hall-relative directory inside the hall.
    #[error("graph path `{path}` is invalid: {reason}")]
    InvalidGraphPath { path: String, reason: String },

    /// `agents.problem_notify` is neither an `http(s)://` URL nor `telegram:<chat_id>`.
    #[error("`agents.problem_notify` is invalid: {reason}")]
    InvalidProblemNotify { value: String, reason: String },

    /// `workflow` cannot work: an empty chain, a duplicate candidate, a
    /// `codex-cli` runner out of place, or a provider that is not registered.
    #[error("`workflow.{path}` is invalid: {reason}")]
    InvalidWorkflow { path: String, reason: String },

    /// `memory.accepted_update_numbers` lists a number that no `NNN-` prefix can carry.
    #[error("`memory.accepted_update_numbers` lists {number}, which is above 999")]
    InvalidAcceptedUpdateNumber { number: u32 },

    /// `ivar graph clean --path <dir>` named a directory `graph.paths` does not list.
    #[error("graph path `{path}` is not in `ivar.json`")]
    GraphPathNotFound { path: String },
}

#[expect(
    clippy::too_many_lines,
    reason = "flat one-arm-per-Error-variant match building a distinct Failure \
              (code, expected/actual, fix action) per variant; splitting arms into \
              helpers would only relocate the same line count behind arbitrary \
              function boundaries with no shared logic to name"
)]
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        // The `#[error(...)]` attribute is the single source of the sentence.
        // Re-typing it per arm is how the two drift — they already had.
        let what = error.to_string();

        match error {
            Error::Store(source) => source.into(),
            Error::MissingVersion { .. } => Failure::blocked("manifest.missing_version", what)
            .expected("a `version` field naming the schema version")
            .actual("no `version` field, or a non-numeric one")
            .fix(FixAction::safe(
                "manifest.add_version_field",
                "Add a `\"version\": 1` field to the manifest — every ivar.json has one.",
            )),
            Error::DefaultProviderNotAvailable { default, available } => {
                let ids = provider_ids(&available);
                Failure::blocked("manifest.default_provider_not_available", what)
                .expected(format!("`providers.default` to be one of: {ids}"))
                .actual(format!("`providers.default` is `{default}`, not in [{ids}]"))
                .fix(FixAction::safe(
                    "manifest.fix_default_provider",
                    format!(
                        "Add `{default}` to `providers.available`, or change `providers.default` to one of: {ids}."
                    ),
                ))
            }
            Error::HostedProviderNeedsHost { provider, host } => {
                Failure::blocked("manifest.hosted_provider_needs_host", what)
                .expected(format!("`{host}` listed whenever `{provider}` is"))
                .actual(format!("`{provider}` is listed without `{host}`"))
                .fix(FixAction::safe(
                    "manifest.list_the_host",
                    format!(
                        "Run `ivar provider add {host}`, or `ivar provider remove {provider}` first when you are removing `{host}`."
                    ),
                ))
            }
            Error::NoAvailableProviders => {
                Failure::blocked("manifest.no_available_providers", what)
            }
            .expected("at least one provider id in `providers.available`")
            .actual("an empty `providers.available` list")
            .fix(FixAction::safe(
                "manifest.add_available_provider",
                "Add at least one provider id (`claude-code` or `opencode`) to `providers.available`.",
            )),
            Error::DuplicateRepoName { name } => Failure::blocked("manifest.duplicate_repo_name", what)
            .expected("every entry in `repos` to have a unique `name`")
            .actual(format!("`{name}` appears more than once in `repos`"))
            .fix(FixAction::safe(
                "manifest.rename_duplicate_repo",
                format!("Rename or remove the duplicate `{name}` entry in `repos` so the name appears once."),
            )),
            Error::EmptyRepoUrl { name } => Failure::blocked("manifest.empty_repo_url", what)
            .expected("a git remote URL")
            .actual("an empty string")
            .fix(FixAction::safe(
                "manifest.set_repo_url",
                format!("Set `url` on the `{name}` entry in `repos` to its git remote, or remove the entry."),
            )),
            Error::InvalidRefPrefix { name, prefix } => Failure::blocked("manifest.invalid_ref_prefix", what)
            .expected(format!("`repos/{name}/`"))
            .actual(format!("`{prefix}`"))
            .fix(FixAction::safe(
                "manifest.set_ref_prefix",
                format!("Set `ref_prefix` on `{name}` to `repos/{name}/`, or remove it."),
            )),
            Error::EmptyRepoCheck { name, index } => {
                Failure::blocked("manifest.empty_repo_check", what)
                .expected("an executable command in every `checks` entry")
                .actual(format!("`{name}`'s `checks[{index}]` is blank"))
                .fix(FixAction::safe(
                    "manifest.fix_repo_check",
                    format!(
                        "Remove the blank entry from `{name}`'s `checks` list, or give it an executable command."
                    ),
                ))
            }
            Error::RepoNotFound { name } => Failure::blocked("manifest.repo_not_found", what)
            .expected(format!("`{name}` to be listed in `repos`"))
            .actual(format!("`{name}` does not appear in ivar.json"))
            .fix(FixAction::safe(
                "manifest.add_repo_first",
                format!("Add `{name}` with `ivar repo add`, or check the spelling."),
            )),
            Error::DuplicateMcpServerName { name } => {
                Failure::blocked("manifest.duplicate_mcp_server_name", what)
                .expected("every definition in `mcp` to have a unique `name`")
                .actual(format!("`{name}` appears more than once in `mcp`"))
                .fix(FixAction::safe(
                    "manifest.rename_duplicate_mcp_server",
                    format!("Give one of the duplicate `{name}` definitions a different name."),
                ))
            }
            Error::InvalidMcpType { name, transport } => {
                let fix = match transport.as_str() {
                    "remote" | "sse" | "streamable-http" | "ws" => format!("Change `{name}`'s transport to `http` (ivar performs provider translation)."),
                    "stdio" => format!("Change `{name}`'s transport to `local` (ivar performs provider translation)."),
                    _ => format!("Change `{name}`'s transport to `http` or `local`."),
                };
                Failure::blocked("manifest.invalid_mcp_type", what)
                .expected("MCP transport to be `http` or `local`")
                .actual(format!("`{name}` uses unsupported `{transport}`"))
                .fix(FixAction::safe("manifest.fix_mcp_transport", fix))
            },
            Error::InvalidMcpServerDefinition { name, reason } => Failure::blocked(
                "manifest.invalid_mcp_definition",
                what
            )
            .expected("an MCP server definition satisfying its transport invariants")
            .actual(format!("`{name}`: {reason}"))
            .fix(FixAction::safe(
                "manifest.fix_mcp_definition",
                format!("Fix the configuration for `{name}`."),
            )),
            Error::InvalidGraphPath { path, reason } => Failure::blocked("manifest.invalid_graph_path", what)
            .expected("a directory relative to the hall root, outside `.ivar` (except `.ivar/skills`)")
            .actual(format!("`{path}`: {reason}"))
            .fix(FixAction::safe(
                "manifest.fix_graph_path",
                format!("Give `graph.paths` a hall-relative directory such as `docs` instead of `{path}`."),
            )),
            Error::InvalidProblemNotify { value, reason } => Failure::blocked("manifest.invalid_problem_notify", what)
            .expected("an http:// or https:// URL, or telegram:<chat_id>")
            .actual(format!("`{value}`: {reason}"))
            .fix(FixAction::safe(
                "manifest.fix_problem_notify",
                "Set `agents.problem_notify` to a webhook URL or `telegram:<chat_id>`, or remove it.",
            )),
            Error::InvalidWorkflow { path, reason } => Failure::blocked("manifest.invalid_workflow", what)
            .expected("`workflow` stages that list at least one distinct target of a registered provider")
            .actual(format!("`workflow.{path}`: {reason}"))
            .fix(FixAction::safe(
                "manifest.fix_workflow",
                "Correct `workflow` in ivar.json, or remove the stage to inherit; `ivar workflow resolve` shows the result.",
            )),
            Error::InvalidAcceptedUpdateNumber { number } => Failure::blocked("manifest.invalid_accepted_update_number", what)
            .expected("`NNN-` numbers between 0 and 999")
            .actual(format!("{number}"))
            .fix(FixAction::safe(
                "manifest.fix_accepted_update_number",
                "Remove the number from `memory.accepted_update_numbers`, or use one between 0 and 999.",
            )),
            Error::RollbackNotApplicable { path, found } => Failure::blocked("manifest.rollback_not_applicable", what)
            .expected("an ivar.json at the version this build writes")
            .actual(format!("`{path}` is at version {found}"))
            .fix(FixAction::safe(
                "manifest.migrate_first",
                "Run `ivar migrate` first; a rollback undoes the last migration only.",
            )),
            Error::RollbackWouldLose { path, lost } => Failure::blocked("manifest.rollback_would_lose", what)
            .expected("an ivar.json that uses nothing the previous version lacks")
            .actual(format!("`{path}` uses {}", lost.join(", ")))
            .fix(FixAction::safe(
                "manifest.remove_v6_settings",
                "Remove those settings, or stay on this version: a rollback never drops what changes what a session sees.",
            )),
            Error::GraphPathNotFound { path } => Failure::blocked("manifest.graph_path_not_found", what)
            .expected(format!("`{path}` to be listed in `graph.paths`"))
            .actual(format!("`{path}` does not appear in ivar.json"))
            .fix(FixAction::safe(
                "manifest.add_graph_path_first",
                format!("Add `{path}` with `ivar graph index --path <dir>`, or check the spelling."),
            )),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/error.rs"]
mod tests;
