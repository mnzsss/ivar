//! Whether Codex will run ivar's guard: checked before every Codex launch,
//! because Codex itself starts without it and says nothing.
//!
//! Two trusts gate it, both kept in `$CODEX_HOME/config.toml` (measured
//! against codex-cli 0.173.0 with the app-server `hooks/list` call):
//!
//! - **The project.** Codex loads a project's `.codex/` only when the git
//!   root it runs under, the hall root, has `trust_level = "trusted"` under
//!   `[projects."<root>"]`. Trusting a parent or the session's own dir does
//!   not count. Codex keys the entry by the path as it was given, so the hall
//!   root is looked up both as written and canonical.
//! - **Each hook.** A project hook runs only once
//!   `[hooks.state."<root>/.codex/hooks.json:pre_tool_use:<group>:<handler>"]`
//!   holds a `trusted_hash` equal to the hook's current hash, and is not
//!   `enabled = false`. The hash covers the hook's declaration, not the file:
//!   `sha256` of the compact JSON, keys sorted, of
//!   `{"event_name", "matcher", "hooks": [handler]}` with the handler's
//!   timeout normalised (600 seconds when unset) and `async` filled in
//!   (`false` when unset). `--dangerously-bypass-hook-trust`
//!   ([`super::launch::TRUST_HOOKS_ENV`]) skips this one, not the project.

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use toml_edit::{DocumentMut, Item};

use crate::error::{Failure, FixAction};
use crate::infra::fs;

use super::hook::GUARD_COMMAND;

/// What a guard hook with no `timeout` runs under (codex-cli 0.173.0).
const DEFAULT_TIMEOUT_SEC: u64 = 600;

/// Handler fields Codex keeps in the hashed declaration when they are set.
const OPTIONAL_HANDLER_FIELDS: [&str; 4] = [
    "commandWindows",
    "statusMessage",
    "onFailure",
    "additionalContextLimit",
];

/// `$CODEX_HOME`, or `~/.codex`.
#[must_use]
pub fn codex_home() -> Option<Utf8PathBuf> {
    std::env::var("CODEX_HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .map(Utf8PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|home| Utf8PathBuf::from(home).join(".codex"))
        })
}

/// Refuse a Codex launch in the hall at `hall_root`, from `cwd` (the view
/// dir, or the dir it will be made in), that would run without ivar's guard.
///
/// # Errors
///
/// Returns [`Failure`] when a `.codex/config.toml` or `hooks.json` sits in a
/// dir between `cwd` and the hall root, the hall is not a trusted Codex
/// project, the guard hook is missing from `.codex/hooks.json`, or (without
/// the bypass) Codex has not trusted the guard hook as it is now.
pub fn preflight(hall_root: &Utf8Path, cwd: &Utf8Path) -> Result<(), Failure> {
    if let Some(stray) = stray_layers(hall_root, cwd).first() {
        return Err(Failure::blocked(
            "harness.codex_stray_config_layer",
            format!(
                "`{stray}` sits between the session and the hall root, so Codex would load it, outside the guard, over the hall's own config"
            ),
        )
        .expected("Codex config only at the hall root, written by `ivar sync`")
        .actual(format!("`{stray}`"))
        .fix(FixAction::safe(
            "harness.remove_codex_config_layer",
            format!("Review and remove `{stray}`, then start the session again."),
        )));
    }
    let config_path = codex_home()
        .unwrap_or_else(|| Utf8PathBuf::from(".codex"))
        .join("config.toml");
    let config = read(&config_path)?;
    let hooks_path = hall_root.join(crate::domain::provider::Provider::CODEX_HOOKS);
    let hooks = read(&hooks_path)?;
    let roots = hall_roots(hall_root);
    check(&Inputs {
        roots: &roots,
        config_path: &config_path,
        config: config.as_deref(),
        hooks: hooks.as_deref(),
        bypass: super::launch::trust_opted_in(),
    })
}

/// Whether a Codex reading `config_path` runs the hall's guard hook: the hall
/// a trusted project and the guard hook trusted as it is now, with no bypass.
/// [`preflight`] covers the launches ivar makes; this covers a Codex home ivar
/// never launches, such as the home a T3 Code child runs under.
///
/// # Errors
///
/// Returns [`Failure`] when either trust is missing or a file cannot be read.
pub fn guard_trust_at(hall_root: &Utf8Path, config_path: &Utf8Path) -> Result<(), Failure> {
    let config = read(config_path)?;
    let hooks = read(&hall_root.join(crate::domain::provider::Provider::CODEX_HOOKS))?;
    let roots = hall_roots(hall_root);
    check(&Inputs {
        roots: &roots,
        config_path,
        config: config.as_deref(),
        hooks: hooks.as_deref(),
        bypass: false,
    })
}

/// Refuse unless Codex trusts the hall at `hall_root` as a project, which is
/// what makes it load the hall's `.codex/config.toml` (MCP servers included).
/// Reads `$CODEX_HOME/config.toml` as [`preflight`] does, and asks nothing of
/// the guard hook. `then` says what the fix leads back to.
///
/// # Errors
///
/// Returns [`Failure`] when the hall is not a trusted Codex project or the
/// Codex config is not valid TOML.
pub fn require_project_trusted(hall_root: &Utf8Path, then: Then) -> Result<(), Failure> {
    let config_path = codex_home()
        .unwrap_or_else(|| Utf8PathBuf::from(".codex"))
        .join("config.toml");
    let config = read(&config_path)?;
    let roots = hall_roots(hall_root);
    let inputs = Inputs {
        roots: &roots,
        config_path: &config_path,
        config: config.as_deref(),
        hooks: None,
        bypass: false,
    };
    project_trust(&inputs, then).map(|_| ())
}

/// What the user does after a trust fix, finishing the fix's sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// "start the session again".
    StartSession,
    /// "run `ivar mcp auth` again".
    McpAuth,
}

impl Then {
    fn as_str(self) -> &'static str {
        match self {
            Self::StartSession => "start the session again",
            Self::McpAuth => "run `ivar mcp auth` again",
        }
    }
}

/// The hall root as written, then canonical when that differs.
fn hall_roots(hall_root: &Utf8Path) -> Vec<Utf8PathBuf> {
    let mut roots = vec![hall_root.to_path_buf()];
    if let Ok(canonical) = hall_root.canonicalize_utf8()
        && canonical != hall_root
    {
        roots.push(canonical);
    }
    roots
}

/// Every Codex config file in a dir from `cwd` up to, not including, the hall
/// root: Codex loads each of them, the closest winning.
pub(crate) fn stray_layers(hall_root: &Utf8Path, cwd: &Utf8Path) -> Vec<Utf8PathBuf> {
    crate::providers::layers::stray_layers(crate::domain::provider::Provider::Codex, hall_root, cwd)
}

fn read(path: &Utf8Path) -> Result<Option<String>, Failure> {
    fs::read_text(path).map_err(Failure::from)
}

/// Everything [`check`] decides on, read from disk by [`preflight`].
pub(crate) struct Inputs<'a> {
    /// The hall root, as written and canonical.
    pub roots: &'a [Utf8PathBuf],
    /// `$CODEX_HOME/config.toml`, for messages.
    pub config_path: &'a Utf8Path,
    /// Its text, `None` when absent.
    pub config: Option<&'a str>,
    /// The hall's `.codex/hooks.json`, `None` when absent.
    pub hooks: Option<&'a str>,
    /// Whether the launch passes `--dangerously-bypass-hook-trust`.
    pub bypass: bool,
}

pub(crate) fn check(inputs: &Inputs<'_>) -> Result<(), Failure> {
    let (config, hall) = project_trust(inputs, Then::StartSession)?;
    if inputs.bypass {
        return Ok(());
    }

    require_guard_trust(inputs, &config, &hall)
}

fn hall_name(inputs: &Inputs<'_>) -> String {
    inputs
        .roots
        .first()
        .map_or_else(String::new, ToString::to_string)
}

/// The parsed Codex config and hall name, once the hall is a trusted project.
pub(crate) fn project_trust(
    inputs: &Inputs<'_>,
    then: Then,
) -> Result<(DocumentMut, String), Failure> {
    let hall = hall_name(inputs);
    let config = parse_config(inputs, then)?;
    require_project_trust(inputs, &config, &hall, then)?;
    Ok((config, hall))
}

fn parse_config(inputs: &Inputs<'_>, then: Then) -> Result<DocumentMut, Failure> {
    match inputs.config {
        Some(text) => text.parse::<DocumentMut>().map_err(|error| {
            Failure::blocked(
                "harness.codex_home_config_invalid",
                format!("`{}` is not valid TOML: {error}", inputs.config_path),
            )
            .fix(FixAction::safe(
                "harness.fix_codex_home_config",
                format!("Fix `{}`, then {}.", inputs.config_path, then.as_str()),
            ))
        }),
        None => Ok(DocumentMut::new()),
    }
}

/// Refuse unless `config` marks one of the hall's roots `trusted`.
pub(crate) fn require_project_trust(
    inputs: &Inputs<'_>,
    config: &DocumentMut,
    hall: &str,
    then: Then,
) -> Result<(), Failure> {
    let project_trusted = inputs.roots.iter().any(|root| {
        config
            .get("projects")
            .and_then(|projects| projects.get(root.as_str()))
            .and_then(|project| project.get("trust_level"))
            .and_then(Item::as_str)
            == Some("trusted")
    });
    if project_trusted {
        return Ok(());
    }
    Err(Failure::blocked(
        "harness.codex_project_untrusted",
        format!(
            "Codex does not trust the hall `{hall}`, so it would load none of its `.codex/` config: no guard, no MCP servers"
        ),
    )
    .expected(format!("`[projects.\"{hall}\"]` with `trust_level = \"trusted\"` in `{}`", inputs.config_path))
    .actual("no trusted entry for the hall root")
    .fix(FixAction::safe(
        "harness.trust_codex_project",
        format!("Run `codex` in `{hall}` once and trust the folder when it asks, then {}.", then.as_str()),
    )))
}

/// Refuse unless every guard hook in `hooks.json` carries a current,
/// enabled trust in `config`.
fn require_guard_trust(
    inputs: &Inputs<'_>,
    config: &DocumentMut,
    hall: &str,
) -> Result<(), Failure> {
    let guards = guard_hooks(inputs.hooks);
    if guards.is_empty() {
        return Err(Failure::blocked(
            "harness.codex_guard_missing",
            format!("`{hall}/.codex/hooks.json` has no `{GUARD_COMMAND}` hook on `PreToolUse`"),
        )
        .fix(FixAction::safe(
            "harness.sync_codex_hooks",
            "Run `ivar sync` to write ivar's Codex hooks, then start the session again.",
        )));
    }
    for guard in &guards {
        let state = inputs.roots.iter().find_map(|root| {
            let key = format!(
                "{root}/{}:pre_tool_use:{}:{}",
                crate::domain::provider::Provider::CODEX_HOOKS,
                guard.group,
                guard.handler
            );
            config
                .get("hooks")
                .and_then(|hooks| hooks.get("state"))
                .and_then(|states| states.get(&key))
        });
        let trusted_hash = state
            .and_then(|state| state.get("trusted_hash"))
            .and_then(Item::as_str);
        let disabled = state
            .and_then(|state| state.get("enabled"))
            .and_then(Item::as_bool)
            == Some(false);
        let actual = match trusted_hash {
            _ if disabled => "the guard hook is disabled in Codex",
            Some(hash) if hash == guard.hash => continue,
            Some(_) => "the guard hook changed since it was trusted",
            None => "the guard hook has never been trusted",
        };
        return Err(Failure::blocked(
            "harness.codex_guard_untrusted",
            format!(
                "Codex would not run ivar's guard hook in `{hall}`: {actual}, so the session would start unguarded"
            ),
        )
        .expected(format!("a `trusted_hash` of `{}` for the guard hook in `{}`", guard.hash, inputs.config_path))
        .actual(actual)
        .fix(FixAction::safe(
            "harness.trust_codex_guard",
            format!(
                "Run `codex` in `{hall}` and trust ivar's hooks when it asks you to review them, then start the session again. To skip Codex's hook review for every hook instead, set `{}=1`.",
                super::launch::TRUST_HOOKS_ENV
            ),
        )));
    }
    Ok(())
}

/// One `ivar guard` handler in `hooks.json`, with where it sits and the hash
/// Codex gives it.
#[derive(Debug, PartialEq, Eq)]
pub struct GuardHook {
    /// Its group's index in `PreToolUse`.
    pub group: usize,
    /// Its index among the group's handlers.
    pub handler: usize,
    /// The `trusted_hash` Codex records when the user trusts it.
    pub hash: String,
}

/// Every `PreToolUse` handler running [`GUARD_COMMAND`] in `hooks_json`.
#[must_use]
pub fn guard_hooks(hooks_json: Option<&str>) -> Vec<GuardHook> {
    let Some(document) = hooks_json.and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
        return Vec::new();
    };
    let Some(groups) = document
        .pointer("/hooks/PreToolUse")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (group_index, group) in groups.iter().enumerate() {
        let matcher = group.get("matcher").and_then(Value::as_str);
        let handlers = group.get("hooks").and_then(Value::as_array);
        for (handler_index, handler) in handlers.into_iter().flatten().enumerate() {
            if handler.get("command").and_then(Value::as_str) != Some(GUARD_COMMAND) {
                continue;
            }
            found.push(GuardHook {
                group: group_index,
                handler: handler_index,
                hash: hook_hash("pre_tool_use", matcher, handler),
            });
        }
    }
    found
}

/// The hash Codex records as a command hook's `trusted_hash`.
pub(crate) fn hook_hash(event: &str, matcher: Option<&str>, handler: &Value) -> String {
    let mut normalized = Map::new();
    normalized.insert("type".to_owned(), Value::from("command"));
    if let Some(command) = handler.get("command") {
        normalized.insert("command".to_owned(), command.clone());
    }
    let timeout = handler
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TIMEOUT_SEC)
        .max(1);
    normalized.insert("timeout".to_owned(), Value::from(timeout));
    let is_async = handler
        .get("async")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    normalized.insert("async".to_owned(), Value::from(is_async));
    for field in OPTIONAL_HANDLER_FIELDS {
        if let Some(value) = handler.get(field).filter(|value| !value.is_null()) {
            normalized.insert(field.to_owned(), value.clone());
        }
    }

    let mut identity = Map::new();
    identity.insert("event_name".to_owned(), Value::from(event));
    if let Some(matcher) = matcher {
        identity.insert("matcher".to_owned(), Value::from(matcher));
    }
    identity.insert(
        "hooks".to_owned(),
        Value::Array(vec![Value::Object(normalized)]),
    );
    let serialized = serde_json::to_string(&sorted(Value::Object(identity))).unwrap_or_default();
    format!(
        "sha256:{}",
        crate::infra::hash::to_hex(Sha256::digest(serialized.as_bytes()))
    )
}

/// `value` with every object's keys in sorted order, whatever map
/// `serde_json` was built with.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, child)| (key, sorted(child)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/trust.rs"]
mod tests;
