//! Outcome structs and human-readable output formatting for `ivar feature deliver`.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::feature::{
    DeliveryAction, DeliveryMode, DeliveryPreview, DeliveryRepo, DraftAction, VerificationResult,
};
use crate::domain::name::RepoName;
use crate::error::{CAUTION, FixAction, HEADER, MUTED, WriteHuman, paint};

/// The pull request a push created or updated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PullRequestRef {
    pub number: u64,
    pub url: String,
    pub draft: bool,
}

/// One repo's push, in apply mode.
#[derive(Debug, Clone, Serialize)]
pub struct PushResult {
    /// The repo that was pushed (or not).
    pub repo: RepoName,
    /// Whether the push landed.
    pub ok: bool,
    /// Why it failed, when it did — or, for a push that landed, what is worth
    /// knowing about it: that it replaced the remote branch, or that no pull
    /// request followed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The pull request created or updated for this repo, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<PullRequestRef>,
    /// The way out, when this repo's push failed or produced no pull request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<FixAction>,
}

/// One repo's land result, in apply mode.
#[derive(Debug, Clone, Serialize)]
pub struct LandResult {
    /// The repo that landed.
    pub repo: RepoName,
    /// Whether the local default branch fast-forwarded to the feature tip.
    pub merged: bool,
    /// Whether pushing the default branch to remote succeeded.
    pub pushed: bool,
    /// Detail when a step was skipped or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One root repo's ordered checks, run in its worktree before the push.
#[derive(Debug, Clone, Serialize)]
pub struct RepoCheckResult {
    /// The repo whose checks ran.
    pub repo: RepoName,
    /// Whether every check passed.
    pub passed: bool,
    /// The ordered results, in execution order.
    pub results: Vec<VerificationResult>,
}

/// The role an artifact plays in a contract's evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactRole {
    /// The artifact already released, the one consumers run against today.
    Released,
    /// The artifact this delivery would release.
    Candidate,
}

impl ArtifactRole {
    /// The word evidence and failure details use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::Candidate => "candidate",
        }
    }
}

/// One artifact a contract script vouched for: its role, hash and verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContractArtifact {
    pub role: ArtifactRole,
    pub sha256: String,
    pub passed: bool,
}

/// What running one approved contract script produced. Only identifiers,
/// hashes and the exit code: never the script's raw output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContractResult {
    pub id: String,
    pub producer_sha: String,
    pub consumer_sha: String,
    pub config_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_sha256: Option<String>,
    pub script_sha256: String,
    pub exit_code: i32,
    /// Empty when the script printed nothing and only its exit code counted.
    pub artifacts: Vec<ContractArtifact>,
}

/// What `ivar feature deliver` produced.
///
/// One value for both modes, so `--json` and the human surface cannot drift:
/// preview mode returns the preview with an empty `pushes`; apply mode returns
/// the same preview (the state that was actually pushed) plus the per-repo
/// results.
#[derive(Debug, Clone, Serialize)]
pub struct DeliverOutcome {
    /// Root path of the hall.
    pub root: Utf8PathBuf,
    /// The preview summary, present for both preview and apply mode.
    pub preview: DeliveryPreview,
    /// Everything that refuses apply, present in preview mode when any is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
    /// The exact command that applies this preview, present in preview mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apply_command: Option<String>,
    /// Per-repo push results, present in apply mode for non-land delivery.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pushes: Vec<PushResult>,
    /// Per-repo land results, present in apply mode for land delivery.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub land: Vec<LandResult>,
    /// Verification checks run per root repo before delivery.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<RepoCheckResult>,
    /// What each triggered contract's approved script produced, run before
    /// the first delivery write. Present in apply mode when any triggered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contract_results: Vec<ContractResult>,
}

pub(crate) fn action_word(action: DeliveryAction, draft: Option<DraftAction>) -> String {
    let action = match action {
        DeliveryAction::NewPr => "new pr",
        DeliveryAction::UpdatePr => "update pr",
        DeliveryAction::PushOnly => "push only",
        DeliveryAction::LandOnDefault => "land on default",
    };
    match draft {
        Some(DraftAction::CreateAsDraft) => format!("{action} (draft)"),
        Some(DraftAction::ConvertToDraft) => "convert pr to draft".to_owned(),
        None => action.to_owned(),
    }
}

fn write_revision(w: &mut impl io::Write, repo: &DeliveryRepo) -> io::Result<()> {
    writeln!(
        w,
        "    {}  {}",
        paint(MUTED, "source:"),
        repo.source_sha.as_deref().unwrap_or("-")
    )?;
    writeln!(
        w,
        "    {}  {}",
        paint(MUTED, "checks:"),
        repo.checks_fingerprint
    )
}

fn write_human_push_preview(w: &mut impl io::Write, outcome: &DeliverOutcome) -> io::Result<()> {
    writeln!(
        w,
        "Delivery preview for `{}` in {}:",
        outcome.preview.feature, outcome.root
    )?;
    writeln!(
        w,
        "  {} {}",
        paint(MUTED, "plan identity:"),
        outcome.preview.plan_identity.as_deref().unwrap_or("none")
    )?;
    if outcome.preview.repos.is_empty() {
        writeln!(w, "  no repos promoted")?;
    }
    for repo in &outcome.preview.repos {
        writeln!(w, "  {}", paint(HEADER, &format!("{}:", repo.repo)))?;
        writeln!(w, "    {}  {}", paint(MUTED, "branch:"), repo.local_branch)?;
        write_revision(w, repo)?;
        writeln!(w, "    {}  {}", paint(MUTED, "remote:"), repo.remote)?;
        writeln!(w, "    {} {}", paint(MUTED, "refspec:"), repo.push_refspec)?;
        writeln!(
            w,
            "    {}    {}",
            paint(MUTED, "base:"),
            repo.remote_branch(repo.base_branch.as_str())
        )?;
        if repo.draft == Some(DraftAction::ConvertToDraft) {
            writeln!(
                w,
                "    {}  {}",
                paint(MUTED, "action:"),
                action_word(repo.action, None)
            )?;
            writeln!(
                w,
                "    {}  {}",
                paint(MUTED, "action:"),
                action_word(repo.action, repo.draft)
            )?;
        } else {
            writeln!(
                w,
                "    {}  {}",
                paint(MUTED, "action:"),
                action_word(repo.action, repo.draft)
            )?;
        }
        if matches!(
            repo.action,
            DeliveryAction::NewPr | DeliveryAction::UpdatePr
        ) {
            let title = repo
                .pr_title
                .clone()
                .unwrap_or_else(|| format!("{} (default)", outcome.preview.feature));
            writeln!(w, "    {}   {title}", paint(MUTED, "title:"))?;
            match repo.pr_body.as_deref() {
                Some(body) => {
                    let lines: Vec<&str> = body.lines().collect();
                    let mut shown = lines.iter().take(5);
                    if let Some(first) = shown.next() {
                        writeln!(w, "    {}    {first}", paint(MUTED, "body:"))?;
                    } else {
                        writeln!(w, "    {}    (empty)", paint(MUTED, "body:"))?;
                    }
                    for line in shown {
                        writeln!(w, "           {line}")?;
                    }
                    if lines.len() > 5 {
                        writeln!(w, "           …")?;
                    }
                }
                None => {
                    let note = if repo.action == DeliveryAction::NewPr {
                        "(default)"
                    } else {
                        "(unchanged)"
                    };
                    writeln!(w, "    {}    {note}", paint(MUTED, "body:"))?;
                }
            }
        }
        for pending in &repo.pending {
            writeln!(w, "    {} {pending}", paint(MUTED, "pending:"))?;
        }
        if repo.blockers.is_empty() {
            writeln!(w, "    {} none", paint(MUTED, "blockers:"))?;
        } else {
            for blocker in &repo.blockers {
                writeln!(w, "    {} {blocker}", paint(CAUTION, "blocker:"))?;
            }
        }
    }
    write_contracts(w, &outcome.preview)?;
    Ok(())
}

fn write_contracts(w: &mut impl io::Write, preview: &DeliveryPreview) -> io::Result<()> {
    for contract in &preview.contracts {
        writeln!(
            w,
            "  {}",
            paint(HEADER, &format!("contract {}:", contract.id))
        )?;
        for (role, side) in [
            ("producer", &contract.producer),
            ("consumer", &contract.consumer),
        ] {
            writeln!(
                w,
                "    {role}: {} ({:?}) {} @ {}",
                side.repo,
                side.source,
                side.paths.join(", "),
                side.sha.as_deref().unwrap_or("unknown")
            )?;
        }
        writeln!(
            w,
            "    {} {} / {}",
            paint(MUTED, "verifies:"),
            contract.decision,
            contract.script
        )?;
        for pending in &contract.pending {
            writeln!(w, "    {} {pending}", paint(MUTED, "pending:"))?;
        }
        for blocker in &contract.blockers {
            writeln!(w, "    {} {blocker}", paint(CAUTION, "blocker:"))?;
        }
    }
    Ok(())
}

fn write_human_land_preview(w: &mut impl io::Write, outcome: &DeliverOutcome) -> io::Result<()> {
    writeln!(
        w,
        "Delivery preview (land on default) for `{}` in {}:",
        outcome.preview.feature, outcome.root
    )?;
    if outcome.preview.repos.is_empty() {
        writeln!(w, "  no repos promoted")?;
    }
    for repo in &outcome.preview.repos {
        let target = repo.default_branch.as_ref().map_or("-", |b| b.as_str());
        let ff_verdict = match repo.ff_possible {
            Some(true) => "fast-forward",
            Some(false) => "diverged",
            None => "unknown",
        };
        writeln!(
            w,
            "  {}  {} -> {}  {}",
            repo.repo, repo.local_branch, target, ff_verdict
        )?;
        let pushed = repo
            .default_branch
            .as_ref()
            .map_or_else(|| "-".to_owned(), |b| repo.remote_branch(b.as_str()));
        writeln!(w, "    then push {pushed} to {}", repo.remote)?;
        writeln!(
            w,
            "    source {}  checks {}",
            repo.source_sha.as_deref().unwrap_or("-"),
            repo.checks_fingerprint
        )?;
        for blocker in &repo.blockers {
            writeln!(w, "    blocker: {blocker}")?;
        }
    }
    Ok(())
}

fn write_human_land_result(w: &mut impl io::Write, outcome: &DeliverOutcome) -> io::Result<()> {
    writeln!(
        w,
        "Landed `{}` in {} (fingerprint {}):",
        outcome.preview.feature, outcome.root, outcome.preview.fingerprint
    )?;
    for res in &outcome.land {
        if res.merged && res.pushed {
            writeln!(w, "  {}: merged and pushed", res.repo)?;
        } else if res.merged {
            if let Some(detail) = &res.detail {
                writeln!(w, "  {}: merged, not pushed — {detail}", res.repo)?;
            } else {
                writeln!(w, "  {}: merged, not pushed", res.repo)?;
            }
        } else if let Some(detail) = &res.detail {
            writeln!(w, "  {}: not merged — {detail}", res.repo)?;
        } else {
            writeln!(w, "  {}: not merged", res.repo)?;
        }
    }
    Ok(())
}

fn write_human_push_result(w: &mut impl io::Write, outcome: &DeliverOutcome) -> io::Result<()> {
    writeln!(
        w,
        "Delivered `{}` in {} (fingerprint {}):",
        outcome.preview.feature, outcome.root, outcome.preview.fingerprint
    )?;
    for push in &outcome.pushes {
        if push.ok {
            match &push.pr {
                Some(pr) => {
                    let draft = if pr.draft { " (draft)" } else { "" };
                    writeln!(
                        w,
                        "  {}: pushed — PR #{}{draft} {}",
                        push.repo, pr.number, pr.url
                    )?;
                    if let Some(detail) = &push.detail {
                        writeln!(w, "    {detail}")?;
                    }
                }
                None => match &push.detail {
                    Some(detail) => writeln!(w, "  {}: pushed — {detail}", push.repo)?,
                    None => writeln!(w, "  {}: pushed", push.repo)?,
                },
            }
        } else if let Some(detail) = &push.detail {
            writeln!(w, "  {}: not pushed — {detail}", push.repo)?;
        } else {
            writeln!(w, "  {}: not pushed", push.repo)?;
        }
        if let Some(fix) = &push.fix {
            writeln!(w, "    fix: {}", fix.what)?;
            if let Some(command) = &fix.command {
                writeln!(w, "    run: {command}")?;
            }
        }
    }
    Ok(())
}

impl WriteHuman for DeliverOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.pushes.is_empty() && self.land.is_empty() {
            match self.preview.mode {
                DeliveryMode::Push => write_human_push_preview(w, self)?,
                DeliveryMode::Land => write_human_land_preview(w, self)?,
            }
            writeln!(
                w,
                "  {}   {}",
                paint(MUTED, "plan gate:"),
                self.preview.plan_gate
            )?;
            for blocker in &self.blockers {
                writeln!(w, "  {}     {blocker}", paint(CAUTION, "blocked:"))?;
            }
            writeln!(
                w,
                "  {} {}",
                paint(MUTED, "fingerprint:"),
                self.preview.fingerprint
            )?;
            if let Some(command) = &self.apply_command {
                writeln!(w, "  {}       {command}", paint(MUTED, "apply:"))?;
                writeln!(
                    w,
                    "  {}        --name, --body, --draft and --only are part of the fingerprint; apply with the same values",
                    paint(MUTED, "note:")
                )?;
            }
            Ok(())
        } else if !self.land.is_empty() {
            write_human_land_result(w, self)
        } else {
            write_human_push_result(w, self)
        }
    }
}
