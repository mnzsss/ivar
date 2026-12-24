//! `ivar repo create` — seed a new repo and register it in the hall.
//!
//! Creates a README-only commit on the default branch, pushes to either the
//! hall origin (local) or a new GitHub repo (remote), then delegates the
//! bare clone, worktree, and manifest entry to [`repo::add`].

use std::fmt;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use super::add;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::name::{BranchName, RepoName};
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::git::{self, Git};
use crate::infra::git_url::{carries_credentials, drop_credentials};
use crate::infra::proc;
use crate::store::manifest::local_ref_prefix;

// ── types ───────────────────────────────────────────────────────────

/// Whether to create the repo locally (in the hall origin) or on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CreateMode {
    /// Seed inside the hall origin under `repos/<name>/`.
    Local,
    /// Create a new GitHub repo (private by default, public when requested).
    Remote { public: bool },
}

impl fmt::Display for CreateMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreateMode::Local => write!(f, "local"),
            CreateMode::Remote { public: true } => write!(f, "public remote"),
            CreateMode::Remote { public: false } => write!(f, "private remote"),
        }
    }
}

/// What the caller wants to create.
#[derive(Debug, Clone)]
pub struct CreateInput {
    /// The repo name (validated by `RepoName::new`).
    pub name: String,
    /// Local or remote.
    pub mode: CreateMode,
    /// Optional default branch override (defaults to `main`).
    pub default_branch: Option<String>,
}

/// What `ivar repo create` did.
#[derive(Debug, Clone, Serialize)]
pub struct CreateOutcome {
    /// The hall root this ran against.
    pub root: camino::Utf8PathBuf,
    /// The repo name, as now recorded in `ivar.json`.
    pub repo: RepoName,
    /// The mode used.
    pub mode: CreateMode,
    /// The git remote URL, with any credential in it hidden.
    pub url: String,
    /// The ref prefix, if any.
    pub ref_prefix: Option<String>,
    /// Guided follow-up.
    pub next_action: String,
}

impl WriteHuman for CreateOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Created {} repo `{}` at {}",
            self.mode, self.repo, self.url
        )?;
        writeln!(w, "Next: run `{}`", self.next_action)
    }
}

// ── create ──────────────────────────────────────────────────────────

/// Create a new repo, seed it with a README, and register it in the hall.
///
/// The manifest is rewritten **after** the push lands, so a repo that fails
/// to seed never leaves a half-declared entry behind.
pub fn create(ctx: &Ctx, input: CreateInput) -> Outcome<CreateOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    let name = RepoName::new(input.name.clone())?;
    let default_branch = match input.default_branch.as_deref() {
        Some(raw) => BranchName::new(raw)?,
        None => BranchName::new("main").map_err(|_| {
            Failure::blocked(
                "repo.create_needs_branch",
                "cannot default to `main`: `main` is not a valid branch name",
            )
            .expected("a valid default branch")
            .actual("`main` was refused by git's branch-name rules")
            .fix(FixAction::safe(
                "repo.pass_branch",
                "Pass --default-branch with a branch name git accepts.",
            ))
        })?,
    };

    // Collision: the name must be free.
    super::ensure_name_free(&manifest, &name)?;

    let home = match &input.mode {
        CreateMode::Local => {
            let (url, credential_left_out) = hall_origin_url(layout.root())?;
            Home {
                url,
                ref_prefix: Some(local_ref_prefix(&name)),
                credential_left_out,
            }
        }
        CreateMode::Remote { public } => {
            let (url, ref_prefix) = remote::provision(&name, *public)?;
            Home {
                url,
                ref_prefix,
                credential_left_out: false,
            }
        }
    };

    seed_and_push(&home, default_branch.as_str(), &name)?;

    let add_input = add::AddInput {
        name: input.name.clone(),
        url: home.url,
        default_branch: Some(default_branch.as_str().to_owned()),
        reuse_existing: None,
        ref_prefix: home.ref_prefix.clone(),
    };
    let add_outcome = add::add(ctx, add_input)?;

    Ok(Report::new(CreateOutcome {
        root: add_outcome.value.root,
        repo: name,
        mode: input.mode,
        url: add_outcome.value.url,
        ref_prefix: home.ref_prefix,
        next_action: add_outcome.value.next_action,
    }))
}

// ── helpers ──────────────────────────────────────────────────────────

/// Where the new repo is stored.
struct Home {
    /// The one address the push, the clone and `ivar.json` all use.
    url: String,
    ref_prefix: Option<String>,
    /// The hall's `origin` carries a credential, and `url` does not.
    credential_left_out: bool,
}

/// The origin URL of the hall's own git repository without its credential, and
/// whether it carried one. The person never wrote it in `ivar.json`, which is
/// committed.
fn hall_origin_url(root: &Utf8Path) -> Result<(String, bool), Failure> {
    let output = proc::capture(
        &proc::Command::new("git")
            .args(["remote", "get-url", "origin"])
            .cwd(root),
    )
    .map_err(|e| Failure::failed("repo.hall_has_no_origin", e.to_string()))?;

    if output.success() {
        let url = output.stdout.trim();
        Ok((drop_credentials(url), carries_credentials(url)))
    } else {
        Err(
            Failure::blocked("repo.hall_has_no_origin", "hall has no `origin` remote").fix(
                FixAction::safe(
                    "repo.set_origin",
                    format!(
                        "In `{root}`, run `git remote add origin <url>`, or for a hall with no git repository yet, `ivar init --origin <url>`."
                    ),
                ),
            ),
        )
    }
}

/// Seed a temporary git repo with a README commit and push it to `home`.
fn seed_and_push(home: &Home, branch: &str, name: &RepoName) -> Result<(), Failure> {
    let dir = tempfile::TempDir::new()
        .map_err(|e| Failure::failed("repo.seed_push_failed", e.to_string()))?;
    let dir_path = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).map_err(|p| {
        Failure::failed(
            "repo.seed_push_failed",
            format!("path is not UTF-8: {}", p.display()),
        )
    })?;
    // git init
    let output = proc::capture(
        &proc::Command::new("git")
            .arg("init")
            .arg("-q")
            .arg("-b")
            .arg(branch)
            .cwd(&dir_path),
    )
    .map_err(|e| Failure::failed("repo.seed_push_failed", e.to_string()))?;
    if !output.success() {
        return Err(Failure::failed(
            "repo.seed_push_failed",
            output.diagnostic(),
        ));
    }

    // Write README
    std::fs::write(dir_path.join("README.md"), format!("# {name}\n"))
        .map_err(|e| Failure::failed("repo.seed_push_failed", e.to_string()))?;

    // git add
    let output = proc::capture(
        &proc::Command::new("git")
            .arg("add")
            .arg("README.md")
            .cwd(&dir_path),
    )
    .map_err(|e| Failure::failed("repo.seed_push_failed", e.to_string()))?;
    if !output.success() {
        return Err(Failure::failed(
            "repo.seed_push_failed",
            output.diagnostic(),
        ));
    }

    // git commit
    let output = proc::capture(
        &proc::Command::new("git")
            .args(["-c", "user.name=ivar"])
            .args(["-c", "user.email=ivar@localhost"])
            .args(["commit", "-q", "-m", "chore: initial commit"])
            .cwd(&dir_path),
    )
    .map_err(|e| Failure::failed("repo.seed_push_failed", e.to_string()))?;
    if !output.success() {
        return Err(Failure::failed(
            "repo.seed_push_failed",
            output.diagnostic(),
        ));
    }

    // git push, which like the clone after it never asks for a credential: an
    // answer given here would leave a branch that nothing can clone.
    let prefix = home.ref_prefix.as_deref().unwrap_or_default();
    git::System
        .push(
            &dir_path.join(".git"),
            &home.url,
            branch,
            &format!("refs/heads/{prefix}{branch}"),
        )
        .map_err(|e| {
            let failure = Failure::failed("repo.seed_push_failed", e.to_string());
            if home.credential_left_out {
                without_the_credential(failure)
            } else {
                failure
            }
        })
}

fn without_the_credential(failure: Failure) -> Failure {
    failure
        .expected("git to reach the hall's `origin` without a credential in its address")
        .actual("ivar left that credential out, because `ivar.json` is committed")
        .fix(FixAction::safe(
            "repo.use_credential_helper",
            "Set up a credential helper for git (on GitHub, `gh auth setup-git`), then create the repo again.",
        ))
}

// ── remote ──────────────────────────────────────────────────────────

/// Remote provisioning helpers.
mod remote {
    use crate::domain::name::RepoName;
    use crate::error::{Failure, FixAction};
    use crate::infra;

    /// Create or validate a GitHub repo, returning `(url, None)`.
    pub(super) fn provision(
        name: &RepoName,
        public: bool,
    ) -> Result<(String, Option<String>), Failure> {
        let login = infra::github::gh_login()?;
        let full_name = format!("{login}/{name}");

        if infra::github::gh_repo_exists(&full_name)? {
            return Err(Failure::blocked(
                "repo.github_repo_exists",
                format!("`{full_name}` already exists on GitHub"),
            )
            .expected("a repo name not already on GitHub")
            .actual(format!("`{full_name}` already exists"))
            .fix(FixAction::safe(
                "repo.use_add",
                format!("Run `ivar repo add {name} https://github.com/{full_name}` instead."),
            )));
        }

        let url = infra::github::gh_repo_create(&full_name, public)?;
        Ok((url, None))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/repo/create.rs"]
mod tests;
