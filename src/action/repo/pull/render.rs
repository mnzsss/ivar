//! The human surface of `ivar repo pull`: one line per repo, its divergence
//! when diagnosed, its setup re-run, and the counts.

use super::*;

impl WriteHuman for PullOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Pulled in {}:", self.root)?;
        if self.repos.is_empty() {
            writeln!(w, "  (no repos declared)")?;
        }
        for repo in &self.repos {
            match &repo.status {
                PullStatus::Refreshed => writeln!(w, "  {}  refreshed", repo.repo)?,
                PullStatus::Resolved => writeln!(
                    w,
                    "  {}  resolved — local commits were duplicates already upstream; reset to the remote tip",
                    repo.repo
                )?,
                PullStatus::Failed { reason } => writeln!(w, "  {}  FAILED — {reason}", repo.repo)?,
                PullStatus::Skipped { reason, divergence } => {
                    writeln!(w, "  {}  skipped — {reason}", repo.repo)?;
                    if let Some(divergence) = divergence {
                        write_divergence(w, &repo.repo, divergence)?;
                    }
                }
            }
            if let Some(setup) = &repo.setup {
                match &setup.detail {
                    Some(detail) => writeln!(
                        w,
                        "      {} {} — {detail}",
                        setup.change.symbol(),
                        setup.label
                    )?,
                    None => writeln!(w, "      {} {}", setup.change.symbol(), setup.label)?,
                }
            }
        }
        let (refreshed, resolved, failed, skipped) = self.counts();
        writeln!(
            w,
            "refreshed: {refreshed}  resolved: {resolved}  failed: {failed}  skipped: {skipped}"
        )
    }
}

/// The `--diagnose` detail under a skipped repo: the local-only and
/// remote-only commits, so a human can tell a branch that fell behind from
/// one that genuinely diverged — and spot local commits already re-landed
/// upstream.
fn write_divergence(
    w: &mut impl io::Write,
    repo: &RepoName,
    divergence: &Divergence,
) -> io::Result<()> {
    let Divergence {
        local_only,
        remote_only,
    } = divergence;

    if !local_only.is_empty() {
        writeln!(
            w,
            "      {repo} is {} commit(s) ahead — only here:",
            local_only.len()
        )?;
        for commit in local_only {
            writeln!(
                w,
                "        {sha:.8}  {subject}",
                sha = commit.sha,
                subject = commit.subject
            )?;
        }
    }
    if !remote_only.is_empty() {
        writeln!(
            w,
            "      {repo} is {} commit(s) behind — only upstream:",
            remote_only.len()
        )?;
        for commit in remote_only {
            writeln!(
                w,
                "        {sha:.8}  {subject}",
                sha = commit.sha,
                subject = commit.subject
            )?;
        }
    }
    if local_only.is_empty() && remote_only.is_empty() {
        writeln!(w, "      {repo} is neither ahead nor behind the remote")?;
    }
    Ok(())
}
