//! Which harnesses exist, and where each one keeps its config.
//!
//! The set is **closed and known at compile time** — Claude Code, OpenCode, OMP and Codex,
//! plus T3, a hosted provider that runs Claude Code inside T3 Code and owns no config
//! surface (`Provider::SELECTABLE` lists all five, `Provider::ALL` only the four that do).
//! That is a deliberate modelling choice, not a limitation waiting to be fixed:
//! adding a harness means writing an adapter, a config materialiser and a log
//! parser, so it is a code change either way. A closed enum means the compiler
//! finds every place that has to learn about the new one.
//!
//! This module holds only what a harness *is* and *where its files live*. How to
//! spawn it, how to normalise its output, and what it can and cannot do belong to
//! `harness`, which sits a layer out and may do I/O. `domain` stays pure.
//!
//! # Contract
//!
//! ```text
//! Provider::ClaudeCode  →  id "claude-code"  config dir ".claude"    instructions "CLAUDE.md"
//! Provider::OpenCode    →  id "opencode"     config dir ".opencode"  instructions "AGENTS.md"
//! ```
//!
//! - `id()` — the stable wire string, as it appears in `ivar.json` and in
//!   `--provider`. Kebab-case, never reworded.
//! - `config_dir()` — the dotdir at the hall root the harness discovers by
//!   walk-up.
//! - `instruction_file()` — the Markdown file the harness reads for standing
//!   instructions.
//! - `commands_dir()` — the provider-native directory for project workflow
//!   commands. `ivar` owns exactly the files named `ivar-*.md` and removes
//!   anything else in that reserved namespace on sync; every other file in
//!   the directory belongs to the user and is never touched.
//! - `skills_dir()` — where hall-scoped skills materialise for this harness.
//! - `mcp_config_path()` — the file the servers hang off. This differs per
//!   harness and is mapped here rather than at each call site. The *key* inside
//!   that file is native rendering, so it lives in `providers::mcp_root_key`.
//! - `ALL` — every variant, for iteration.
//! - `Display`, `FromStr` (so `clap` can parse `--provider`), `Serialize` /
//!   `Deserialize` as `id()`.
//!
//! # The mapping is not the identity function
//!
//! `claude-code` → `.claude`, **not** `.claude-code`. This is the whole reason the
//! module exists: deriving the dotdir from the id by string interpolation is
//! wrong for one of the two harnesses today, and would fail silently — `ivar`
//! would write config into a directory the harness never reads, and the user would
//! see an agent that simply does not know about their skills.
//!
//! # Where each fact came from
//!
//! `id()` comes from the manifest schema
//! (`packages/bifrost/src/manifest/schema.ts`):
//! `z.enum(['claude-code', 'opencode'])` — those two strings are the whole set.
//!
//! `config_dir()`, `instruction_file()`, `commands_dir()`, `skills_dir()` and
//! the Claude Code half of `mcp_config_path()` come from
//! `packages/bifrost/CONTEXT.md` prose, not from guesswork:
//!
//! - *Hall*: "per-provider config (`.claude/commands/` + `CLAUDE.md` for Claude
//!   Code, `.opencode/commands/` + `AGENTS.md` for OpenCode)".
//! - *Hall Skill Home*: "Skills materialise at the hall root
//!   (`<hall>/.claude/skills/`, `<hall>/.opencode/skills/`)".
//! - *MCP*: "Materialised at the hall root by `bifrost hall sync` (`.mcp.json`
//!   for Claude Code, the OpenCode equivalent) ... discovered by walk-up".
//!
//! `mcp_root_key` — now `providers::<provider>::mcp::ROOT_KEY`, not a domain
//! accessor — is sourced too, just not from `bifrost`:
//! `docs/wayfinder/bifrost-open-source/BACKLOG.md`, item B19, surveys
//! `vibe-kanban` (Apache-2.0, nine working harness adapters including both
//! Claude Code and OpenCode) and records its MCP config keys verbatim —
//! `mcp_servers` for Codex, `amp.mcpServers` for Amp, `mcp` + `$schema` for
//! OpenCode, `mcpServers` as the default. `"mcpServers"` for Claude Code and
//! `"mcp"` for OpenCode both come from that survey of a shipping
//! multi-harness tool, which is a stronger source than the convention this
//! module leaned on before finding it.
//!
//! The one fact B19 does *not* settle is the OpenCode *filename* half of
//! `mcp_config_path()` — it documents OpenCode's MCP *key*, not the path of
//! the file that key lives in, and `CONTEXT.md`'s own wording ("the OpenCode
//! equivalent" of `.mcp.json`) is deliberately vague on the same point. That
//! filename (`opencode.json`) is still *inferred*, from OpenCode's own
//! convention of one config file at the project root — revisit it if
//! `bifrost` or a landed harness adapter ever names it explicitly.
//!
//! B19 also notes OpenCode's config carries a `$schema` key alongside `mcp`.
//! No accessor for it here — nothing in `ivar` needs it yet, and `domain`
//! should not grow surface speculatively — but it is worth knowing for
//! whoever writes the MCP materialiser in `harness::config`, so they do not
//! have to rediscover it.
//!
//! # This type replaces `name::ProviderName`
//!
//! `domain::name::ProviderName` was written as a validated single-segment string,
//! on the assumption that a provider is an arbitrary name that becomes a path.
//! It is not — the set is closed. A validated string that can hold `"claude-cod"`
//! is strictly worse than an enum that cannot.
//!
//! So: **delete `ProviderName` from `domain::name`** (and its tests), and change
//! `store::layout::harness_dir` to take `&Provider` and return
//! `root.join(provider.config_dir())`. That accessor currently does the identity
//! interpolation and is wrong for Claude Code today.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use schemars::Schema;
use schemars::json_schema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Failure, FixAction};

/// The comma-separated list of valid ids, for error messages. Kept next to
/// `SELECTABLE` so the two are easy to keep in sync by eye.
const VALID_IDS: &str = "claude-code, opencode, omp, codex, t3";

/// A harness `ivar` can open a session in.
///
/// The set is closed — see the module doc comment for why. Every accessor here
/// is a `match` over the three variants; there is no derivation from `id()`, which
/// is the bug this type exists to make impossible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Provider {
    /// Anthropic's Claude Code.
    ClaudeCode,
    /// OpenCode.
    OpenCode,
    /// Oh My Pi (OMP).
    Omp,
    /// OpenAI's Codex CLI.
    Codex,
    /// T3 Code hosting Claude Code: it opens a session in T3 and owns no config surface.
    T3,
}

impl Provider {
    /// The providers that own a config surface. Every sync, doctor and alias loop
    /// iterates this, so a hosted provider must never appear here.
    pub const ALL: [Provider; 4] = [
        Provider::ClaudeCode,
        Provider::OpenCode,
        Provider::Omp,
        Provider::Codex,
    ];

    /// Every provider id a user can name. Kept exhaustive by
    /// `tests::all_is_exhaustive`, which fails to compile if a variant is added
    /// here without being added there too.
    pub const SELECTABLE: [Provider; 5] = [
        Provider::ClaudeCode,
        Provider::OpenCode,
        Provider::Omp,
        Provider::Codex,
        Provider::T3,
    ];

    /// The provider whose config surface this one reads and writes.
    #[must_use]
    pub const fn config_owner(&self) -> Provider {
        match self {
            Self::ClaudeCode | Self::T3 => Self::ClaudeCode,
            Self::OpenCode => Self::OpenCode,
            Self::Omp => Self::Omp,
            Self::Codex => Self::Codex,
        }
    }

    /// The stable wire string: as it appears in `ivar.json` and in
    /// `--provider`. Kebab-case, never reworded.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::OpenCode => "opencode",
            Self::Omp => "omp",
            Self::Codex => "codex",
            Self::T3 => "t3",
        }
    }

    /// The dotdir at the hall root this harness discovers by walk-up.
    #[must_use]
    pub const fn config_dir(&self) -> &'static str {
        match self {
            Self::ClaudeCode | Self::T3 => ".claude",
            Self::OpenCode => ".opencode",
            Self::Omp => ".omp",
            Self::Codex => ".codex",
        }
    }

    /// The Markdown file this harness reads for standing instructions.
    #[must_use]
    pub const fn instruction_file(&self) -> &'static str {
        match self {
            Self::ClaudeCode | Self::T3 => "CLAUDE.md",
            Self::OpenCode | Self::Omp | Self::Codex => "AGENTS.md",
        }
    }
    /// The provider-native directory holding project workflow commands.
    ///
    /// `ivar` owns files named `ivar-*.md` in it — the shipped workflow
    /// commands — and removes anything else in that reserved namespace on
    /// sync. Other command files belong to the user and are never changed or
    /// removed by `ivar`.
    #[must_use]
    pub const fn commands_dir(&self) -> &'static str {
        match self {
            Self::ClaudeCode | Self::T3 => ".claude/commands",
            Self::OpenCode => ".opencode/commands",
            Self::Omp => ".omp/commands",
            Self::Codex => Self::CODEX_PROMPTS_DIR,
        }
    }

    /// Where hall-scoped skills materialise for this harness.
    #[must_use]
    pub const fn skills_dir(&self) -> &'static str {
        match self {
            Self::ClaudeCode | Self::T3 => ".claude/skills",
            Self::OpenCode => ".opencode/skills",
            Self::Omp => ".omp/skills",
            Self::Codex => Self::CODEX_SKILLS_DIR,
        }
    }

    /// The provider-native directory holding plugins. Only OpenCode uses this
    /// today; Claude Code has no plugin system, so this returns `None`.
    #[must_use]
    pub const fn plugins_dir(&self) -> Option<&'static str> {
        match self {
            Self::ClaudeCode | Self::T3 => None,
            Self::OpenCode => Some(Self::OPENCODE_PLUGINS_DIR),
            Self::Omp | Self::Codex => None,
        }
    }

    /// Claude Code's project settings, where ivar wires its hooks.
    pub const CLAUDE_SETTINGS: &'static str = ".claude/settings.json";
    /// Claude Code's personal settings, which can carry hooks too.
    pub const CLAUDE_LOCAL_SETTINGS: &'static str = ".claude/settings.local.json";
    /// Where OpenCode loads plugin code from.
    pub const OPENCODE_PLUGINS_DIR: &'static str = ".opencode/plugins";
    /// The singular spelling of [`Self::OPENCODE_PLUGINS_DIR`]: OpenCode scans
    /// `{plugin,plugins}/*.{ts,js}` in every `.opencode/` dir it finds.
    pub const OPENCODE_PLUGIN_DIR: &'static str = ".opencode/plugin";
    /// Where OMP loads hook code from.
    pub const OMP_HOOKS_DIR: &'static str = ".omp/hooks";
    /// Where OMP loads extension code from.
    pub const OMP_EXTENSIONS_DIR: &'static str = ".omp/extensions";
    /// Codex's project config: MCP servers and, inline, hooks (measured against
    /// codex-cli 0.172.0).
    pub const CODEX_CONFIG: &'static str = ".codex/config.toml";
    /// Codex's project hooks file (measured against codex-cli 0.172.0).
    pub const CODEX_HOOKS: &'static str = ".codex/hooks.json";
    /// Where Codex scans for repo skills (measured against codex-cli 0.172.0).
    /// Not `.codex/skills`: that is Codex's own system-skill cache.
    pub const CODEX_SKILLS_DIR: &'static str = ".agents/skills";
    /// Where earlier builds wrote the `ivar-*` commands for Codex. codex-cli
    /// reads custom prompts from `$CODEX_HOME/prompts` only and has no
    /// project-level slash commands, so Codex gets no commands
    /// ([`Self::has_commands`]); `ivar sync` clears what was left here.
    pub const CODEX_PROMPTS_DIR: &'static str = ".codex/prompts";

    /// Whether ivar materialises its `ivar-*` workflow commands for this
    /// harness. Codex has nowhere in the project to load them from, and
    /// `$CODEX_HOME/prompts` is shared by every hall on the machine, so its
    /// workflows reach it as skills only.
    #[must_use]
    pub const fn has_commands(&self) -> bool {
        !matches!(self, Self::Codex)
    }

    /// Config files this harness loads from a session's own dirs, not only
    /// from the hall root: Codex from *every* config dir between its cwd and
    /// the project root, the closest winning (measured against codex-cli
    /// 0.173.0); Claude Code from `<cwd>/.claude/`, which is the view dir;
    /// OpenCode from every dir between its cwd and the git root, which loads
    /// `opencode.json(c)`, each `.opencode/` dir with its `opencode.json(c)`
    /// and `{plugin,plugins}/*.{ts,js}` (executed code), and runs `npm
    /// install` in it (opencode 1.19.6).
    /// Each can carry hooks, MCP servers, permissions, a sandbox mode or code,
    /// so a copy anywhere a session can write (its view dir, its feature dir)
    /// would be loaded outside the guard: the guard denies these at any depth,
    /// except inside a promoted worktree, which is never between a session's
    /// cwd and the hall root. The view's `.claude/settings.json` is ivar's
    /// link to the hall file, which stays protected through it.
    ///
    /// Each entry is a path pattern: components separated by `/`, a component
    /// ending in `*` matches any name with that prefix, and a trailing `/**`
    /// matches everything beneath the dir. A pattern matches the end of a path.
    #[must_use]
    pub const fn layered_config_files(&self) -> &'static [&'static str] {
        match self {
            Self::Codex => &[Self::CODEX_HOOKS, Self::CODEX_CONFIG],
            Self::ClaudeCode | Self::T3 => &[Self::CLAUDE_SETTINGS, Self::CLAUDE_LOCAL_SETTINGS],
            Self::OpenCode => &[
                "opencode.json",
                "opencode.jsonc",
                ".opencode/opencode.json",
                ".opencode/opencode.jsonc",
                ".opencode/package.json",
                ".opencode/plugin/**",
                ".opencode/plugins/**",
                ".opencode/node_modules/**",
            ],
            Self::Omp => &[],
        }
    }

    /// Config files this harness loads only from its cwd, the session's view
    /// dir, that the session could plant there: OMP loads hooks, extensions,
    /// tools, settings and MCP servers from `<cwd>/.omp`, and MCP servers also
    /// from `<cwd>/.mcp.json`, `<cwd>/.claude/`, `<cwd>/.codex/config.toml`
    /// and `<cwd>/opencode.json(c)` (`@oh-my-pi/pi-coding-agent` 19.4.1). The
    /// view's `.omp/hooks/pre` and `.omp/extensions` are ivar's links to the
    /// hall's, protected there. Patterns are relative to the view dir, in the
    /// syntax of [`Self::layered_config_files`], and match from its start.
    #[must_use]
    pub const fn view_config_files(&self) -> &'static [&'static str] {
        match self {
            Self::Omp => &[
                ".omp/tools/**",
                ".omp/mcp.json",
                ".omp/.mcp.json",
                ".omp/settings*",
                ".mcp.json",
                ".claude/mcp.json",
                ".claude/.mcp.json",
                Self::CODEX_CONFIG,
                "opencode.json",
                "opencode.jsonc",
            ],
            Self::ClaudeCode | Self::T3 | Self::OpenCode | Self::Codex => &[],
        }
    }

    /// Hall-relative files and dirs this harness loads hook config or hook
    /// code from, including the dependencies that code imports. `ivar guard`
    /// is wired in here, so a write here can disarm it.
    #[must_use]
    pub const fn hook_config_paths(&self) -> &'static [&'static str] {
        match self {
            Self::ClaudeCode | Self::T3 => &[Self::CLAUDE_SETTINGS, Self::CLAUDE_LOCAL_SETTINGS],
            Self::OpenCode => &[
                Self::OPENCODE_PLUGINS_DIR,
                Self::OPENCODE_PLUGIN_DIR,
                ".opencode/node_modules",
            ],
            Self::Omp => &[Self::OMP_HOOKS_DIR, Self::OMP_EXTENSIONS_DIR],
            // Codex loads hooks from both files: `hooks.json`, and `[[hooks.*]]`
            // inline in `config.toml` (measured against codex-cli 0.172.0 with
            // `hooks/list`: sourcePath was each file in turn).
            Self::Codex => &[Self::CODEX_HOOKS, Self::CODEX_CONFIG],
        }
    }

    /// The file this harness's MCP server definitions live in, at the hall
    /// root.
    ///
    /// The OpenCode half of this mapping is inferred, not sourced from
    /// `bifrost` — see the module doc comment's "Where each fact came from"
    /// section.
    ///
    /// OMP's project loader reads `<cwd>/.omp/mcp.json`, and that source wins
    /// over `opencode.json`'s `mcp` entries and the root `mcp.json` /
    /// `.mcp.json` (measured against omp/18.4.12). A root file loses to the
    /// OpenCode entry of the same name, which carries no `auth.credentialId`.
    #[must_use]
    pub const fn mcp_config_path(&self) -> &'static str {
        match self {
            Self::ClaudeCode | Self::T3 => ".mcp.json",
            Self::OpenCode => "opencode.json",
            Self::Omp => ".omp/mcp.json",
            Self::Codex => Self::CODEX_CONFIG,
        }
    }
}
/// Whether `names`, a path's components, match `pattern` (the syntax of
/// [`Provider::layered_config_files`]), compared without case: on a
/// case-insensitive volume `.Codex/Config.toml` is the same file. Unanchored,
/// the pattern may match anywhere in the path as long as it ends the path, or,
/// for a `/**` pattern, has at least one component after it; anchored, it must
/// start at `names[0]` too.
#[must_use]
pub fn layer_pattern_matches(pattern: &str, names: &[&str], anchored: bool) -> bool {
    let (dirs, beneath) = match pattern.strip_suffix("/**") {
        Some(dirs) => (dirs, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = dirs.split('/').collect();
    let part_matches = |part: &str, name: &str| match part.strip_suffix('*') {
        Some(prefix) => name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix)),
        None => part.eq_ignore_ascii_case(name),
    };
    let fits = |start: usize| {
        let end = start + parts.len();
        let Some(window) = names.get(start..end) else {
            return false;
        };
        (if beneath {
            end < names.len()
        } else {
            end == names.len()
        }) && parts
            .iter()
            .zip(window)
            .all(|(part, name)| part_matches(part, name))
    };
    if anchored {
        fits(0)
    } else if beneath {
        (0..names.len()).any(fits)
    } else {
        names.len() >= parts.len() && fits(names.len() - parts.len())
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl JsonSchema for Provider {
    fn schema_name() -> Cow<'static, str> {
        "Provider".into()
    }

    fn schema_id() -> Cow<'static, str> {
        concat!(module_path!(), "::Provider").into()
    }

    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> Schema {
        // Derived from `SELECTABLE`, never written out. A hand-kept second copy of
        // the wire strings is the drift this type exists to prevent, and the
        // copy that stood here had already lost `omp`: the binary accepted a
        // provider the published schema rejected.
        let ids: Vec<&'static str> = Self::SELECTABLE
            .iter()
            .map(|provider| provider.id())
            .collect();
        json_schema!({
            "type": "string",
            "enum": ids,
            "description": "Which harnesses ivar can open a session in."
        })
    }
}

impl FromStr for Provider {
    type Err = InvalidProvider;

    /// Parses the wire string produced by [`Self::id`]. Used by `clap` for
    /// `--provider`, and shares its error (and therefore its message and fix
    /// action) with [`Deserialize`].
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::SELECTABLE
            .into_iter()
            .find(|provider| provider.id() == value)
            .ok_or_else(|| InvalidProvider::UnknownId {
                given: value.to_owned(),
            })
    }
}

impl Serialize for Provider {
    /// As [`Self::id`] — the wire string, never the variant name.
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Provider {
    /// Routes through [`FromStr`], so a hand-edited `ivar.json` with an unknown
    /// id fails with the same clear, options-naming error `--provider` would
    /// give.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

/// Why a provider id was refused. There is exactly one way: it does not name
/// one of the closed set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidProvider {
    /// The id did not match [`Provider::id`] for any variant.
    #[error("unknown provider id `{given}`; valid ids are: {VALID_IDS}")]
    UnknownId {
        /// The id that was rejected.
        given: String,
    },
}

impl InvalidProvider {
    /// Stable, machine-matchable identifier for [`Failure::code`].
    const fn code(&self) -> &'static str {
        match self {
            Self::UnknownId { .. } => "provider.unknown_id",
        }
    }

    /// The specific way out — naming the valid options, per this house's error
    /// model.
    fn fix_action(&self) -> FixAction {
        match self {
            Self::UnknownId { .. } => FixAction::safe(
                "provider.use_valid_id",
                format!("Use one of the valid provider ids: {VALID_IDS}."),
            ),
        }
    }
}

impl From<InvalidProvider> for Failure {
    fn from(error: InvalidProvider) -> Self {
        Failure::blocked(error.code(), error.to_string()).fix(error.fix_action())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/domain/provider.rs"]
mod tests;
