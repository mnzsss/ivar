//! One function per leaf command — the unit of behaviour.
//!
//! See docs/architecture/seams.md, "1. `action` is the unit, and it has one output
//! shape": every verb is shaped
//!
//! ```text
//! fn verb(ctx: &Ctx, input: Input) -> Outcome<Outcome_>
//! ```
//!
//! `Outcome_` is `Serialize`. `--json` prints it; the human surface formats
//! the *same value*. There is exactly one code path that computes what to
//! show, so the two surfaces cannot drift. `action` returns data — it never
//! prints; rendering is `bin/ivar.rs`'s job.
//!
//! `action` may import anything below it (`domain`, `store`, `git`,
//! `harness`, `tui`, `infra`) but never `cli` — see `tests/static_checks/architecture.rs`,
//! which enforces this lexically over every file in this directory.

pub mod agent;
pub mod automation;
pub mod batch;
pub mod confirm;
pub mod context;
pub mod discovery;
pub mod execute;
pub mod feature;
pub mod feedback;
pub mod global;
pub mod graph;
pub mod hall;
pub mod harness_profile;
pub mod linear;
pub mod mcp;
pub mod memory;
pub mod plan;
pub mod provider;
pub mod repo;
pub mod review;
pub mod script;
pub mod session;
pub mod skill;
pub mod sync;
pub mod upgrade;
pub mod workflow;
pub mod workflow_route;
pub mod workflow_writers;

use std::collections::BTreeMap;
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::global::is_github_repo;
use crate::domain::provider::{Provider, T3ThreadId};
use crate::domain::skill::is_commit;
use crate::error::{Failure, FixAction};
use crate::infra::git_url::hide_credentials;
use crate::infra::proc;
use crate::infra::progress::{self, Progress};

use self::confirm::Confirm;
use self::memory::delivery::{self, DeliverySink, Emitter};

/// The interpreter a setup script or session hook runs under.
///
/// Named explicitly rather than executing the script directly, so a script does
/// not need its executable bit set — a `.sh` file arriving through a `git
/// clone` on a filesystem that drops modes would otherwise fail with "permission
/// denied", which names the wrong problem. The script's own shebang is
/// advisory; this is what actually runs it.
pub(crate) const SETUP_INTERPRETER: &str = "bash";

use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Downloads a GitHub repository tarball at a ref: `(repo, ref) -> bytes`.
pub type TarballFetcher = fn(&str, &str) -> Result<Vec<u8>, Failure>;

/// Finds the commit a ref names in a GitHub repository: `(repo, ref) -> sha`.
pub type CommitResolver = fn(&str, &str) -> Result<String, Failure>;

/// Ambient context every action reads from.
///
/// Built once: from the real process in `bin/ivar.rs`
/// (`std::env::current_dir()`), and from a tempdir in every test. No action
/// calls `std::env::current_dir()` itself — routing "where am I running
/// from" through `Ctx` is what lets a test point it at a tempdir without
/// touching the test process's real working directory.
///
/// The progress sink rides here for the same reason: an action must not
/// decide whether anyone is watching, and threading a reporter through ~60
/// dispatch arms would put that decision in every one of them. It defaults to
/// [`progress::Silent`], so a verb that never asks for one — and every test —
/// behaves exactly as it did before there was a sink at all.
#[derive(Debug, Clone)]
pub struct Ctx {
    /// The directory `ivar` is running from.
    pub cwd: Utf8PathBuf,
    /// Where a long-running verb says what it is doing right now. Private:
    /// it is reached through [`Ctx::progress`], which hands out a `&dyn` so
    /// no action can hold on to the `Arc` past the call.
    progress: Arc<dyn Progress>,
    /// The confirmation seam for verbs that must ask before they act.
    /// Private: it is reached through [`Ctx::confirm`]. Defaults to
    /// [`confirm::reporter`]`(false)` — never consenting — which is also
    /// every test's case.
    confirm: Arc<dyn Confirm>,
    /// The network seam for skill downloads. Private: reached through
    /// [`Ctx::fetch_tarball`], so a unit test can keep every download offline.
    tarball_fetcher: TarballFetcher,
    /// The other network seam of skill downloads, behind
    /// [`Ctx::resolve_commit`].
    commit_resolver: CommitResolver,
    /// The user's home directory. `None` unless the binary sets it, so nothing
    /// a test builds can reach the real one.
    home: Option<Utf8PathBuf>,
    /// The settings folders agents were told to use instead of the ones in
    /// the home directory. Empty unless the binary sets it, like `home`.
    config_roots: BTreeMap<Provider, Utf8PathBuf>,
    /// The feature of the session this run belongs to, which a
    /// single-feature verb falls back to when its argument is omitted.
    session_feature: Option<String>,
    /// The T3 Code thread this run was started from.
    t3_thread: Option<T3ThreadId>,
    delivery_events: Arc<dyn DeliverySink>,
    /// Why the person chose to go on when Linear cannot be read, from
    /// `--skip-linear-check`. It rides here because every verb that compares a
    /// feature with Linear takes it, and only [`linear`] reads it.
    linear_skip: Option<String>,
}

impl Ctx {
    /// Build a `Ctx` rooted at `cwd`, reporting no progress and never
    /// consenting to a prompt.
    #[must_use]
    pub fn new(cwd: impl Into<Utf8PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            progress: Arc::new(progress::Silent),
            confirm: confirm::reporter(false),
            tarball_fetcher: crate::infra::github::fetch_tarball,
            commit_resolver: crate::infra::github::resolve_commit,
            home: None,
            config_roots: BTreeMap::new(),
            session_feature: None,
            t3_thread: None,
            delivery_events: Arc::new(delivery::Silent),
            linear_skip: None,
        }
    }

    /// The same context, inside `feature`'s session.
    #[must_use]
    pub fn with_session_feature(mut self, feature: Option<String>) -> Self {
        self.session_feature = feature;
        self
    }

    /// The same context, called from the T3 Code thread `thread`.
    #[must_use]
    pub fn with_t3_thread(mut self, thread: Option<T3ThreadId>) -> Self {
        self.t3_thread = thread;
        self
    }

    pub(crate) fn t3_thread(&self) -> Option<&T3ThreadId> {
        self.t3_thread.as_ref()
    }

    /// The same context, going on when Linear cannot be read, for `reason`.
    #[must_use]
    pub fn with_linear_skip(mut self, reason: Option<String>) -> Self {
        self.linear_skip = reason;
        self
    }

    /// The reason given with `--skip-linear-check`, refused when it is blank.
    pub(crate) fn skip_linear_check(&self) -> Result<Option<&str>, Failure> {
        match self.linear_skip.as_deref().map(str::trim) {
            Some("") => Err(Failure::blocked(
                "linear.skip_reason_required",
                "`--skip-linear-check` needs a reason",
            )
            .fix(FixAction::safe(
                "linear.give_skip_reason",
                "Say why the person goes on without comparing: `--skip-linear-check \"<reason>\"`.",
            ))),
            reason => Ok(reason),
        }
    }

    pub(crate) fn session_feature(&self) -> Option<&str> {
        self.session_feature.as_deref()
    }

    /// The same context, reporting progress to `progress`.
    ///
    /// `bin/ivar.rs` is the only caller in the binary — it is the layer that
    /// knows whether `--json` was passed and whether stderr is a terminal, see
    /// [`progress::reporter`]. A test uses it to pass a recording sink.
    #[must_use]
    pub fn with_progress(mut self, progress: Arc<dyn Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// The same context, confirming through `confirm`.
    ///
    /// `bin/ivar.rs` decides once whether this run may prompt (`--json`,
    /// `$CI`, and non-tty runs may not); a test installs a fixed answer.
    #[must_use]
    pub fn with_confirm(mut self, confirm: Arc<dyn Confirm>) -> Self {
        self.confirm = confirm;
        self
    }

    /// The same context, recording delivery milestones through `sink`.
    #[must_use]
    pub fn with_delivery_events(mut self, sink: Arc<dyn DeliverySink>) -> Self {
        self.delivery_events = sink;
        self
    }

    pub(crate) fn emitter<'a>(&'a self, layout: &'a Layout) -> Emitter<'a> {
        Emitter::new(self.delivery_events.as_ref(), layout)
    }

    /// The same context, downloading tarballs through `fetch`.
    #[must_use]
    pub fn with_tarball_fetcher(mut self, fetch: TarballFetcher) -> Self {
        self.tarball_fetcher = fetch;
        self
    }

    pub(crate) fn fetch_tarball(&self, repo: &str, r#ref: &str) -> Result<Vec<u8>, Failure> {
        ensure_github_names(repo, r#ref)?;
        (self.tarball_fetcher)(repo, r#ref)
    }

    /// The same context, finding commits through `resolve`.
    #[must_use]
    pub fn with_commit_resolver(mut self, resolve: CommitResolver) -> Self {
        self.commit_resolver = resolve;
        self
    }

    /// The commit `ref` names in `repo` right now; an empty `ref` is the
    /// default branch. Always a whole commit id, so it can name a directory.
    pub fn resolve_commit(&self, repo: &str, r#ref: &str) -> Result<String, Failure> {
        ensure_github_names(repo, r#ref)?;
        let named = if r#ref.is_empty() { "HEAD" } else { r#ref };
        let commit = (self.commit_resolver)(repo, named)?;
        if is_commit(&commit) {
            return Ok(commit);
        }
        Err(Failure::failed(
            "github.commit_invalid",
            format!("GitHub did not answer with a commit for `{named}` in `{repo}`"),
        )
        .expected("40 hexadecimal digits"))
    }

    /// The same context, for the user whose home directory is `home`.
    #[must_use]
    pub fn with_home(mut self, home: Option<Utf8PathBuf>) -> Self {
        self.home = home;
        self
    }

    /// The same context, using the user's actual home directory and the
    /// settings folders the environment names.
    #[must_use]
    pub fn with_user_home(self) -> Self {
        let roots = [
            ("CLAUDE_CONFIG_DIR", Provider::ClaudeCode),
            ("CLAUDE_CONFIG_DIR", Provider::T3),
            ("CODEX_HOME", Provider::Codex),
        ]
        .into_iter()
        .filter_map(|(variable, provider)| {
            let root = Utf8PathBuf::from(std::env::var(variable).ok()?);
            root.is_absolute().then_some((provider, root))
        })
        .collect();
        self.with_home(crate::providers::user_home().ok())
            .with_config_roots(roots)
    }

    /// The same context, for agents that keep their settings in `roots`.
    #[must_use]
    pub fn with_config_roots(mut self, roots: BTreeMap<Provider, Utf8PathBuf>) -> Self {
        self.config_roots = roots;
        self
    }

    pub(crate) fn config_roots(&self) -> &BTreeMap<Provider, Utf8PathBuf> {
        &self.config_roots
    }

    #[must_use]
    pub fn home(&self) -> Option<&Utf8Path> {
        self.home.as_deref()
    }

    /// Where to report what is happening right now.
    ///
    /// Nothing written here reaches the outcome — see [`progress`] for why a
    /// transient line does not violate "an action returns data, it never
    /// prints".
    pub(crate) fn progress(&self) -> &dyn Progress {
        self.progress.as_ref()
    }

    /// Ask the confirmation seam. `bin/ivar.rs` decided whether the seam may
    /// actually prompt; an action only ever asks.
    pub(crate) fn confirm(&self, question: &str, caveat: Option<&str>) -> Result<bool, Failure> {
        self.confirm.confirm(question, caveat)
    }

    /// Resolve `path` against this context: an absolute path passes through
    /// unchanged; a relative one joins onto [`Self::cwd`].
    #[must_use]
    pub fn resolve(&self, path: &Utf8Path) -> Utf8PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        }
    }
}

/// Refuse what would lead to another address of GitHub. A `SKILL.md` somebody
/// else wrote can name both the repository and the ref.
fn ensure_github_names(repo: &str, r#ref: &str) -> Result<(), Failure> {
    if !is_github_repo(repo) {
        return Err(Failure::blocked(
            "github.invalid_repo",
            format!(
                "`{}` is not the name of a GitHub repository",
                hide_credentials(repo)
            ),
        )
        .expected("`owner/name`, with letters, digits, `-`, `_` and `.`"));
    }
    // Git allows `..` in no name.
    if r#ref.contains("..") {
        return Err(Failure::blocked(
            "github.invalid_ref",
            format!("`{ref}` is not a branch, a tag or a commit"),
        ));
    }
    Ok(())
}

/// Discover the hall containing [`Ctx::cwd`], or a [`Failure`] saying there
/// is none. Every verb except `init` starts here.
pub(crate) fn discover_hall(ctx: &Ctx) -> Result<Layout, Failure> {
    Layout::discover(&ctx.cwd)?.ok_or_else(|| {
        Failure::blocked(
            "hall.not_found",
            format!("no hall at `{}` or above it", ctx.cwd),
        )
        .expected("an ivar.json in this directory or an ancestor")
        .actual("no ivar.json found walking up to the filesystem root")
        .fix(FixAction::safe("hall.init", "Create a hall here first.").command("ivar init"))
    })
}

/// The `IVAR_*` environment core every worktree-scoped command shares: the
/// five variables docs/architecture/environment-contract.md's "Environment contract" table checks in
/// both the setup-script and session-hook columns.
///
/// `sync`, `feature promote`, and the session hook each add their own
/// remaining variables (`IVAR_WORKTREE_KIND`, and where it applies
/// `IVAR_FEATURE`, `IVAR_SESSION_ID`, `IVAR_SESSION_PATH`) on top of what this
/// returns — those differ by site for reasons each site's own comment
/// explains, so they are not folded in here.
pub(crate) fn worktree_env(
    cmd: proc::Command,
    layout: &Layout,
    repo: &str,
    branch: &str,
    worktree: &Utf8Path,
) -> proc::Command {
    cmd.env("IVAR_HALL", layout.root().as_str())
        .env("IVAR_REPO", repo)
        .env("IVAR_BRANCH", branch)
        .env("IVAR_WORKTREE", worktree.as_str())
        .env("IVAR_SECRETS_DIR", layout.secrets_dir().as_str())
}

/// Read the manifest [`discover_hall`] just proved exists.
///
/// The `None` arm is a genuine race — `ivar.json` deleted between the walk-up
/// and this read — not an impossible state, so it gets a real message rather
/// than an `unwrap`.
pub(crate) fn read_manifest(layout: &Layout) -> Result<Manifest, Failure> {
    Manifest::read(layout)?.ok_or_else(|| {
        Failure::blocked(
            "hall.manifest_vanished",
            format!("`{}` disappeared while reading it", layout.manifest()),
        )
        .expected("the ivar.json that was there a moment ago")
        .actual("it is gone")
        .fix(FixAction::safe("hall.retry", "Run the command again.").command("ivar sync"))
    })
}

/// The alias specs every instruction bootstrap/audit shares: one
/// [`instructions::Alias`](crate::harness::config::instructions::Alias) per
/// distinct alias path, listing every provider that owns it and whether any
/// owner has it enabled.
pub(crate) fn collect_instruction_aliases(
    layout: &Layout,
    manifest: &Manifest,
) -> Vec<crate::harness::config::instructions::Alias> {
    use crate::domain::provider::Provider;
    use crate::harness::config::instructions::Alias;

    let mut aliases: Vec<Alias> = Vec::new();
    for provider in Provider::ALL {
        let path = layout.instruction_alias(&provider);
        let enabled = manifest.providers().available().contains(&provider);
        match aliases.iter_mut().find(|alias| alias.path == path) {
            Some(existing) => {
                if !existing.owners.contains(&provider) {
                    existing.owners.push(provider);
                }
                existing.enabled |= enabled;
            }
            None => aliases.push(Alias {
                path,
                owners: vec![provider],
                enabled,
            }),
        }
    }
    aliases
}

#[cfg(test)]
#[path = "../../tests/unit/action/mod.rs"]
mod tests;
