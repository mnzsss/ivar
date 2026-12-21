//! The manifest model: the pure data types behind `ivar.json` and the value
//! invariants that make a hand-edited file refuse loudly instead of silently
//! doing nothing.
//!
//! Reading and writing the file is [`persistence`](super::persistence)'s job;
//! turning a violation into a user-facing `Failure` is
//! [`error`](super::error)'s. This module owns what the other two build on:
//! the `Manifest`, `Providers`, `Repo`, and `Graph` values, their accessors
//! and builders, and `Manifest::validate` — the one place the value invariants live.
//!
//! See `mod.rs` for the full schema, contract, and the "why explicit
//! validate" decision that keeps invariant checks out of `Deserialize`.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::domain::feature::IntegrationPolicy;
use crate::domain::mcp::McpServerDef;
#[cfg(test)]
use crate::domain::name::BranchName;
use crate::domain::name::{HallName, RepoName};
use crate::domain::workflow::WorkflowPolicy;

use super::error::Error;

mod providers;
mod repo;
mod schema_ref;
mod settings;

pub use providers::Providers;
pub(super) use providers::provider_ids;
pub use repo::{Repo, local_ref_prefix};
use schema_ref::SchemaRef;
pub(super) use schema_ref::manifest_schema_url;
pub(crate) use settings::normalise_graph_path;
use settings::{AgentSettings, ContextSettings, MemorySettings, SkillSettings};
pub use settings::{GatewayConfig, GatewayKind, Graph};
use settings::{enabled, is_enabled};

/// `ivar.json`'s schema version. v1 was the first public version; v2 adds the
/// hall integration defaults and each repo's ordered verification checks; v3
/// adds `McpServerDef.oauth`, an optional pre-provisioned OAuth client
/// registration; v4 adds `McpOauth.token_url` and `McpOauth.resource` so
/// refresh metadata survives across sessions; v5 drops `skills`, whose targets
/// are derived from `providers.available`; v6 adds `context.profiles`,
/// `context.default_profile` and each MCP server's `tools` filter; v7 adds
/// `skills.expose_at_root`; v8 adds `workflow`, the per-stage model policy.
pub(crate) const CURRENT_VERSION: u32 = 8;

/// The hall's identity, committed and team-shared. See the module doc comment
/// for the full JSON shape, the contract, and how the invariants are
/// enforced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    version: u32,
    /// The hall's name: a single, non-empty, non-whitespace, non-traversal
    /// path segment.
    #[schemars(example = &"valhalla")]
    name: HallName,
    providers: Providers,
    /// The repos this hall knows about.
    repos: Vec<Repo>,
    /// The hall's integration defaults: the via/strategy a feature inherits
    /// when neither the CLI nor the feature itself overrides a field.
    integration: IntegrationPolicy,
    #[serde(rename = "$schema", default)]
    schema: SchemaRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp: Option<Vec<McpServerDef>>,
    /// Hall-root directories the graph indexes on request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    graph: Option<Graph>,
    /// Session memory settings; absent means capture is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory: Option<MemorySettings>,
    /// Agent context settings; absent means usage telemetry is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<ContextSettings>,
    /// Hall-wide scheduled-agent settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agents: Option<AgentSettings>,
    /// Skill settings; absent means no hall skill is linked at the hall root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skills: Option<SkillSettings>,
    /// Which provider and model each stage of a feature runs on, in order, with the cooldown a failed candidate rests. Absent means every stage keeps its current behavior; `.ivar/local.json` and a run can override a stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workflow: Option<WorkflowPolicy>,
    /// Whether operations that write to the hall commit what they wrote. On unless set to `false`, which also stops them pushing. `ivar hall sync` ignores it.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    auto_commit: bool,
    /// Whether those automatic commits are pushed to the hall's upstream. On unless set to `false`. `ivar hall sync` ignores it.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    auto_push: bool,
    /// Whether the hall's sync may run the `hall-sync-resolver` agent on a rebase conflict the fixed rules do not cover. On unless set to `false`; the fixed rules still apply.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    auto_resolve: bool,
}

impl Manifest {
    /// Build a validated `Manifest`. Refuses exactly what [`Self::validate`]
    /// refuses — see the module doc comment for why this is the one type-level
    /// guarantee this module makes: any `Manifest` built through this
    /// constructor already satisfies every invariant.
    ///
    /// The constructor carries the embedded integration defaults
    /// ([`IntegrationPolicy::default`], `local`/`squash`) and the canonical
    /// manifest schema reference.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the built manifest fails validation.
    pub fn new(name: HallName, providers: Providers, repos: Vec<Repo>) -> Result<Self, Error> {
        let manifest = Self {
            version: CURRENT_VERSION,
            name,
            providers,
            repos,
            integration: IntegrationPolicy::default(),
            schema: SchemaRef,
            mcp: None,
            graph: None,
            memory: None,
            context: None,
            agents: None,
            skills: None,
            workflow: None,
            auto_commit: true,
            auto_push: true,
            auto_resolve: true,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// The schema version. Always [`CURRENT_VERSION`] for a value obtained
    /// through [`Self::new`] or [`Self::read`].
    #[must_use]
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Whether `skills.expose_at_root` is on: every enabled hall skill is
    /// linked into the hall root's provider skill dirs. Off when absent.
    #[must_use]
    pub fn expose_skills_at_root(&self) -> bool {
        self.skills.as_ref().is_some_and(|s| s.expose_at_root)
    }

    /// The hall's workflow model policy; `None` when `ivar.json` declares none.
    #[must_use]
    pub fn workflow(&self) -> Option<&WorkflowPolicy> {
        self.workflow.as_ref()
    }

    /// The hall's integration defaults — the via/strategy a feature inherits
    /// when neither the CLI nor the feature's own override sets a field.
    #[must_use]
    pub fn integration(&self) -> IntegrationPolicy {
        self.integration
    }

    /// The hall's name.
    #[must_use]
    pub fn name(&self) -> &HallName {
        &self.name
    }

    /// The hall's provider configuration.
    #[must_use]
    pub fn providers(&self) -> &Providers {
        &self.providers
    }

    /// The repos this hall knows about.
    #[must_use]
    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    /// Whether the operations `ivar` runs on its own commit what they wrote to
    /// the hall; on unless `ivar.json` sets `auto_commit` to `false`.
    #[must_use]
    pub fn auto_commit(&self) -> bool {
        self.auto_commit
    }

    /// Whether those automatic commits are pushed; on unless `ivar.json` sets
    /// `auto_push` to `false`. Only meaningful while [`Self::auto_commit`] is on.
    #[must_use]
    pub fn auto_push(&self) -> bool {
        self.auto_push
    }

    /// Whether a rebase conflict the fixed rules do not cover may be settled by
    /// the `hall-sync-resolver` agent; on unless `ivar.json` sets
    /// `auto_resolve` to `false`.
    #[must_use]
    pub fn auto_resolve(&self) -> bool {
        self.auto_resolve
    }

    /// The hall-scoped MCP server definitions `ivar sync` materialises into
    /// each provider's config file at the hall root.
    ///
    /// Empty when the manifest carries none — the v1 common case. The materialiser
    /// still writes a valid (empty) config, so the file exists and the walk-up
    /// discovery contract holds.
    #[must_use]
    pub fn mcp_servers(&self) -> &[McpServerDef] {
        self.mcp.as_deref().unwrap_or_default()
    }

    /// Return a new `Manifest` carrying `servers` as its hall-scoped MCP
    /// definitions.
    ///
    /// Refuses (with [`Error::DuplicateMcpServerName`]) when two definitions
    /// share a `name` — duplicate names would silently collapse into one key
    /// in the generated config. An empty list is stored as *absent*, so a hall
    /// with no MCP servers round-trips byte-identical to one that never had
    /// the key.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if two `servers` share a `name`, or the
    /// rebuilt manifest fails validation.
    pub fn with_mcp_servers(&self, servers: Vec<McpServerDef>) -> Result<Self, Error> {
        let mut manifest = self.rebuild(self.providers.clone(), self.repos.clone())?;
        manifest.mcp = if servers.is_empty() {
            None
        } else {
            Some(servers)
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Hall-root directories the graph indexes on request; empty when none.
    #[must_use]
    pub fn graph_paths(&self) -> &[String] {
        self.graph.as_ref().map_or(&[], |g| g.paths.as_slice())
    }

    /// Return a new `Manifest` with `dir` in `graph.paths`, normalised and sorted.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidGraphPath`] when `dir` is empty, the hall root,
    /// absolute, leaves the hall, or enters `.ivar` outside `.ivar/skills`; or any
    /// rebuild error.
    pub fn with_graph_path_added(&self, dir: &str) -> Result<Self, Error> {
        let dir = normalise_graph_path(dir)?;
        let mut paths: Vec<String> = self.graph_paths().to_vec();
        if !paths.contains(&dir) {
            paths.push(dir);
        }
        paths.sort();
        self.with_graph_paths(paths)
    }

    /// Return a new `Manifest` without `dir` in `graph.paths`; the key goes when the list empties.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidGraphPath`] for a malformed `dir`,
    /// [`Error::GraphPathNotFound`] when it is not configured, or any rebuild error.
    pub fn with_graph_path_removed(&self, dir: &str) -> Result<Self, Error> {
        let dir = normalise_graph_path(dir)?;
        let mut paths: Vec<String> = self.graph_paths().to_vec();
        let before = paths.len();
        paths.retain(|p| *p != dir);
        if paths.len() == before {
            return Err(Error::GraphPathNotFound { path: dir });
        }
        self.with_graph_paths(paths)
    }

    fn with_graph_paths(&self, paths: Vec<String>) -> Result<Self, Error> {
        let mut manifest = self.rebuild(self.providers.clone(), self.repos.clone())?;
        manifest.graph = if paths.is_empty() {
            None
        } else {
            Some(Graph { paths })
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Return a new `Manifest` with `repo` appended to `repos`.
    ///
    /// Returns [`Error::DuplicateRepoName`] if a repo with `repo.name()`
    /// already appears. The original is untouched — `ivar.json` is rewritten
    /// from the returned value, never mutated in place.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DuplicateRepoName`] if a repo named
    /// `repo.name()` already exists.
    pub fn with_repo_added(&self, repo: Repo) -> Result<Self, Error> {
        if self.repos.iter().any(|existing| existing.name == repo.name) {
            return Err(Error::DuplicateRepoName {
                name: repo.name().clone(),
            });
        }
        let mut repos = self.repos.clone();
        repos.push(repo);
        self.rebuild(self.providers.clone(), repos)
    }

    /// Return a new `Manifest` without the repo named `name`.
    ///
    /// Returns [`Error::RepoNotFound`] if no repo in `self.repos` carries
    /// that name. Removing never touches the filesystem — the repo's bare
    /// clone and worktrees stay until `ivar cleanup` (slice 8) is told to
    /// remove them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::RepoNotFound`] if no repo named `name` exists.
    pub fn with_repo_removed(&self, name: &RepoName) -> Result<Self, Error> {
        let repos: Vec<Repo> = self
            .repos
            .iter()
            .filter(|repo| repo.name != *name)
            .cloned()
            .collect();
        if repos.len() == self.repos.len() {
            return Err(Error::RepoNotFound { name: name.clone() });
        }
        self.rebuild(self.providers.clone(), repos)
    }

    /// Return a new `Manifest` carrying `providers` in place of the current
    /// provider configuration. Infallible beyond the usual manifest
    /// invariants — see [`Self::rebuild`].
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the rebuilt manifest fails validation.
    pub fn with_providers(&self, providers: Providers) -> Result<Self, Error> {
        self.rebuild(providers, self.repos.clone())
    }

    /// Return a new `Manifest` carrying `policy` as its hall integration
    /// defaults. Infallible: an [`IntegrationPolicy`] is a closed value, so
    /// nothing to validate beyond what the original already satisfied.
    ///
    /// `cfg(test)`: a fixture builder. The CLI writes a manifest's integration
    /// policy through `store::manifest`, never by rebuilding the value.
    #[cfg(test)]
    #[must_use]
    pub fn with_integration(&self, policy: IntegrationPolicy) -> Self {
        let mut manifest = self.clone();
        manifest.integration = policy;
        manifest
    }

    /// The common rebuild every `with_*` ends at: the same name, integration,
    /// MCP definitions, graph paths, memory and agent settings, and auto-commit switches as `self`, with `providers` and `repos`
    /// replaced — so no mutation can silently drop a field it is not about.
    /// Validates, because the new combination may violate an invariant.
    fn rebuild(&self, providers: Providers, repos: Vec<Repo>) -> Result<Self, Error> {
        let manifest = Self {
            version: CURRENT_VERSION,
            name: self.name.clone(),
            providers,
            repos,
            integration: self.integration,
            schema: self.schema,
            mcp: self.mcp.clone(),
            graph: self.graph.clone(),
            memory: self.memory.clone(),
            context: self.context.clone(),
            agents: self.agents.clone(),
            skills: self.skills.clone(),
            workflow: self.workflow.clone(),
            auto_commit: self.auto_commit,
            auto_push: self.auto_push,
            auto_resolve: self.auto_resolve,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// `workflow` is well formed and names only registered providers.
    fn validate_workflow(&self) -> Result<(), Error> {
        let Some(workflow) = &self.workflow else {
            return Ok(());
        };
        workflow
            .validate()
            .and_then(|()| workflow.check_registered(&self.providers.available))
            .map_err(|e| Error::InvalidWorkflow {
                path: e.path,
                reason: e.reason,
            })
    }

    /// The value invariants named in the module doc comment. See
    /// the "Invariant enforcement" section above for why this is an explicit
    /// step rather than folded into `Deserialize`.
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.providers.available.is_empty() {
            return Err(Error::NoAvailableProviders);
        }
        if !self.providers.available.contains(&self.providers.default) {
            return Err(Error::DefaultProviderNotAvailable {
                default: self.providers.default,
                available: self.providers.available.clone(),
            });
        }
        for provider in &self.providers.available {
            let host = provider.config_owner();
            if host != *provider && !self.providers.available.contains(&host) {
                return Err(Error::HostedProviderNeedsHost {
                    provider: *provider,
                    host,
                });
            }
        }

        let mut seen: HashSet<&RepoName> = HashSet::new();
        for repo in &self.repos {
            if !seen.insert(&repo.name) {
                return Err(Error::DuplicateRepoName {
                    name: repo.name.clone(),
                });
            }
            if repo.url.trim().is_empty() {
                return Err(Error::EmptyRepoUrl {
                    name: repo.name.clone(),
                });
            }
            if let Some(prefix) = &repo.ref_prefix
                && *prefix != local_ref_prefix(&repo.name)
            {
                return Err(Error::InvalidRefPrefix {
                    name: repo.name.clone(),
                    prefix: prefix.clone(),
                });
            }
            for (index, check) in repo.checks.iter().enumerate() {
                if check.trim().is_empty() {
                    return Err(Error::EmptyRepoCheck {
                        name: repo.name.clone(),
                        index,
                    });
                }
            }
        }

        if let Some(servers) = &self.mcp {
            let mut seen: HashSet<&str> = HashSet::new();
            for server in servers {
                if !seen.insert(server.name.as_str()) {
                    return Err(Error::DuplicateMcpServerName {
                        name: server.name.clone(),
                    });
                }
                server
                    .transport()
                    .map_err(|transport| Error::InvalidMcpType {
                        name: server.name.clone(),
                        transport,
                    })?;
                server
                    .validate()
                    .map_err(|reason| Error::InvalidMcpServerDefinition {
                        name: server.name.clone(),
                        reason: format!("{reason}"),
                    })?;
            }
        }

        if let Some(agents) = &self.agents {
            agents.validate()?;
        }

        if let Some(memory) = &self.memory {
            memory.validate()?;
        }

        self.validate_workflow()?;

        if let Some(graph) = &self.graph {
            let mut seen: HashSet<&str> = HashSet::new();
            for path in &graph.paths {
                if normalise_graph_path(path)? != *path {
                    return Err(Error::InvalidGraphPath {
                        path: path.clone(),
                        reason: "must be written in normalised form".to_owned(),
                    });
                }
                if !seen.insert(path.as_str()) {
                    return Err(Error::InvalidGraphPath {
                        path: path.clone(),
                        reason: "listed more than once".to_owned(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/model.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/store/manifest/model_mcp.rs"]
mod mcp_tests;
