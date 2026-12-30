//! `ivar feature create <name>` — start a feature.
//!
//! A feature is a branch name plus the (initially empty) set of repos
//! promoted onto it. Creating it records that in `features/<name>/` and
//! nothing else: no repo is touched until `promote` says so, and no worktree
//! appears until a repo is promoted onto the branch.
//!
//! A **subfeature** is created with `--parent <feature>`: the child's `base`
//! is derived from the immediate parent's branch (never from `--base`, which
//! conflicts), and only the child-side `parent` fact is persisted — children
//! are derived by scanning, never stored. `--via`/`--strategy` persist the
//! feature's own integration-policy override; omitted fields stay
//! inheritable.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::feature::{Feature, IntegrationOverride, IntegrationStrategy, IntegrationVia};
use crate::domain::name::{BranchName, FeatureName};
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};

use super::super::discover_hall;
use super::relations;
use crate::action::Ctx;
use crate::action::linear::LinearSource;
use crate::store::feature::linear::LinearLink;
use crate::store::layout::Layout;

/// What `ivar feature create` needs.
#[derive(Debug, Clone)]
pub struct CreateInput {
    /// The feature's name, unvalidated — [`FeatureName`] is this module's job.
    pub name: String,
    /// The branch to use, unvalidated. `None` derives it from the name.
    ///
    /// The two differ when a branch that already exists cannot be spelled as a
    /// feature name: a [`FeatureName`] is one path segment, while `feat/login`
    /// is an ordinary branch. Without this, such a branch is unreachable —
    /// `promote` can adopt it, but no feature could ever name it.
    pub branch: Option<String>,
    /// The branch new promotions should start from, unvalidated. `None`
    /// leaves the feature's base undeclared — each repo's own default branch
    /// stands in, per [`crate::domain::feature::effective_base`]. Conflicts
    /// with `parent`.
    pub base: Option<String>,
    /// The parent feature's name, unvalidated. `Some` makes this a child:
    /// the base is derived from the parent's branch, and `base` must be
    /// `None`.
    pub parent: Option<String>,
    /// The feature's via override — `pr` or `local`, unvalidated.
    pub via: Option<String>,
    /// The feature's strategy override — `squash`, `merge`, or `rebase`,
    /// unvalidated.
    pub strategy: Option<String>,
}

/// What `ivar feature create` did.
#[derive(Debug, Clone, Serialize)]
pub struct CreateOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// The feature, as created.
    pub name: FeatureName,
    /// The branch every promoted repo's worktree will be checked out on.
    pub branch: BranchName,
    /// The branch new promotions will start from, if declared — the parent's
    /// branch for a subfeature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<BranchName>,
    /// The parent, for a subfeature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<FeatureName>,
    /// The issue the feature is planned from; absent for one planned on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear: Option<LinearSource>,
}

impl CreateOutcome {
    pub(super) fn new(layout: &Layout, feature: Feature, linear: Option<LinearSource>) -> Self {
        Self {
            root: layout.root().to_path_buf(),
            name: feature.name,
            branch: feature.branch,
            base: feature.base,
            parent: feature.parent,
            linear,
        }
    }
}

impl WriteHuman for CreateOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match (&self.parent, &self.base) {
            (Some(parent), Some(base)) => {
                writeln!(
                    w,
                    "Created subfeature `{}` of `{parent}` (branch: {}, base: {base}) in {}",
                    self.name, self.branch, self.root
                )?;
            }
            (Some(parent), None) => {
                writeln!(
                    w,
                    "Created subfeature `{}` of `{parent}` (branch: {}) in {}",
                    self.name, self.branch, self.root
                )?;
            }
            (None, Some(base)) => {
                writeln!(
                    w,
                    "Created feature `{}` (branch: {}, base: {base}) in {}",
                    self.name, self.branch, self.root
                )?;
            }
            (None, None) => {
                writeln!(
                    w,
                    "Created feature `{}` (branch: {}) in {}",
                    self.name, self.branch, self.root
                )?;
            }
        }
        if let Some(linear) = &self.linear {
            linear.write_human(w)?;
            writeln!(
                w,
                "Next: move the issue to in progress in Linear, so nobody else starts it."
            )?;
        }
        if let Some(parent) = &self.parent {
            writeln!(
                w,
                "Next: promote a repo into `{parent}` before `{name}` (`ivar feature promote {parent} <repo>`).",
                name = self.name
            )?;
            writeln!(
                w,
                "Before `ivar feature integrate {name}`, approve its plan: `ivar plan create {name} plan`, then `ivar plan approve {name} plan`.",
                name = self.name
            )?;
        }
        Ok(())
    }
}

/// Create a feature named `input.name`, on `input.branch` or on a branch of
/// the same name, under `input.parent` when one is named.
///
/// A [`FeatureName`] is one path segment; a [`BranchName`] is not. So
/// `<name>` → branch `<name>` covers the ordinary case, and `--branch` covers
/// the one it cannot spell: adopting `feat/login`, which is a perfectly good
/// branch and an impossible feature name.
///
/// Refuses when a feature with that name already exists — a second `create`
/// would overwrite promotions that a teammate is already working against.
/// A subfeature additionally requires its parent to exist, and refuses
/// `--base` alongside `--parent` (the base is the parent's branch).
pub fn create(ctx: &Ctx, input: CreateInput) -> Outcome<CreateOutcome> {
    let layout = discover_hall(ctx)?;
    let feature = prepare(&layout, input)?;
    refuse_unfinished(&layout, &feature.name)?;
    feature.write(&layout)?;
    Ok(Report::new(CreateOutcome::new(&layout, feature, None)))
}

/// A creation from a Linear issue that stopped halfway leaves its link, and
/// this feature would be planned in Linear with nobody asking for it.
fn refuse_unfinished(layout: &Layout, name: &FeatureName) -> Result<(), Failure> {
    let Some(link) = LinearLink::read(layout, name)? else {
        return Ok(());
    };
    let command = format!("ivar feature create {name} --issue {}", link.issue);
    Err(Failure::blocked(
        "linear.unfinished_create",
        format!("creating `{name}` from {} did not finish", link.issue),
    )
    .expected("no link to a Linear issue")
    .actual(format!("`{}`", layout.linear_link(name)))
    .fix(
        FixAction::safe(
            "linear.finish_create",
            format!(
                "Finish it with `{command}`. To plan it on disk, delete that file and the copied `requirements.md` first."
            ),
        )
        .command(command),
    ))
}

/// The feature `input` describes, checked against the hall and not written yet.
pub(super) fn prepare(layout: &Layout, input: CreateInput) -> Result<Feature, Failure> {
    let name = FeatureName::new(input.name.clone())?;
    let branch = BranchName::new(input.branch.unwrap_or(input.name))?;

    // A child's base is always derived from its immediate parent's branch;
    // an explicit base would silently disagree with the lineage.
    if input.base.is_some() && input.parent.is_some() {
        return Err(Failure::blocked(
            "feature.create_parent_and_base_conflict",
            format!("feature `{name}` cannot be created with both `--parent` and `--base`"),
        )
        .expected("`--parent` (which derives the base from the parent's branch) or `--base`, not both")
        .actual("both were provided")
        .fix(FixAction::safe(
            "feature.pick_one_base_source",
            "Use `--parent <feature>` for a subfeature, or `--base <branch>` for an explicit base — not both.",
        )));
    }

    let (base, parent) = match input.parent.clone() {
        Some(raw_parent) => {
            let parent_name = FeatureName::new(raw_parent)?;
            let parent_feature = relations::read_feature(layout, &parent_name)?;
            (Some(parent_feature.branch), Some(parent_name))
        }
        None => (input.base.map(BranchName::new).transpose()?, None),
    };

    // The feature's own integration-policy override, parsed independently per
    // field — an omitted field stays inheritable.
    let integration = IntegrationOverride {
        via: input
            .via
            .map(|raw| IntegrationVia::parse(&raw))
            .transpose()?,
        strategy: input
            .strategy
            .map(|raw| IntegrationStrategy::parse(&raw))
            .transpose()?,
    };

    // A feature exists when its record does — not when its directory does.
    // Working documents live in `.ivar/features/<name>/`, so a discovery doc
    // written before the feature was ever created has already made that
    // directory. Treating the directory as proof of existence would refuse
    // to promote precisely the names that earned promotion by being thought
    // about first, which is the whole path a discovery session takes.
    let dir = layout.feature_dir(&name);
    if Feature::read(layout, &name)?.is_some() {
        return Err(Failure::blocked(
            "feature.already_exists",
            format!("feature `{name}` already exists"),
        )
        .expected("a feature name that has not been used before")
        .actual(format!("`{dir}` already holds a feature record"))
        .fix(FixAction::safe(
            "feature.use_existing",
            "Use the existing feature, or pick a different name.",
        )));
    }

    if let Some(owner) = relations::read_all(layout)?
        .into_iter()
        .find(|other| other.branch == branch)
    {
        return Err(Failure::blocked(
            "feature.branch_taken",
            format!(
                "branch `{branch}` already belongs to feature `{}`",
                owner.name
            ),
        )
        .expected("a branch no other feature records")
        .actual(format!("`{}` records `{branch}`", owner.name))
        .fix(FixAction::safe(
            "feature.pick_branch",
            "Pass a different `--branch`, or keep working in the feature that owns it.",
        )));
    }

    let mut feature = Feature::new(name, branch);
    feature.base = base;
    feature.parent = parent;
    feature.integration = integration;
    Ok(feature)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/feature/create.rs"]
mod tests;
