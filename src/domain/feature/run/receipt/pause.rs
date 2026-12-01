//! Pausing an in-flight run and adopting a newly approved plan.

use super::{
    CheckpointKind, CoordinatorReport, Provider, RunCheckpoint, RunDiff, RunReceipt, RunStatus,
    RunTransition, SessionId,
};

impl RunReceipt {
    /// Record a blocked finish: the coordinator stopped on a question.
    ///
    /// Keeps the baseline, the run id, and the lock, because the run is not
    /// over. The report and diff land on a checkpoint rather than on
    /// `final_diff`, which only a terminal checkpoint fills.
    ///
    /// # Errors
    ///
    /// Returns [`RunTransition`] if the run is not `Active`.
    pub fn block(
        &mut self,
        report: CoordinatorReport,
        diff: RunDiff,
        session: SessionId,
        provider: Provider,
        at: impl Into<String>,
    ) -> Result<(), RunTransition> {
        self.require(&[RunStatus::Active], "block")?;
        let at = at.into();
        self.status = RunStatus::Blocked;
        self.push(RunCheckpoint {
            at,
            kind: CheckpointKind::Blocked,
            status: RunStatus::Blocked,
            session: Some(session),
            provider: Some(provider),
            report: Some(report),
            diff: Some(diff),
            plan_fingerprint_from: None,
            plan_fingerprint_to: None,
            wave: None,
            mode_from: None,
            mode_to: None,
            summary: None,
        });
        Ok(())
    }

    /// Record that the approved plan changed under a run in flight.
    ///
    /// The submitted report is preserved — the coordinator's work is evidence
    /// whether or not its authorisation still holds — but no outcome is
    /// accepted and the pinned fingerprint is *not* rewritten. Both
    /// fingerprints go on the checkpoint so the divergence is legible after
    /// the fact.
    ///
    /// # Errors
    ///
    /// Returns [`RunTransition`] unless the run is active or blocked.
    pub fn diverge(
        &mut self,
        observed_fingerprint: impl Into<String>,
        report: Option<CoordinatorReport>,
        session: SessionId,
        provider: Provider,
        at: impl Into<String>,
    ) -> Result<(), RunTransition> {
        self.require(&[RunStatus::Active, RunStatus::Blocked], "diverge")?;
        let at = at.into();
        self.status = RunStatus::Diverged;
        self.push(RunCheckpoint {
            at,
            kind: CheckpointKind::Diverged,
            status: RunStatus::Diverged,
            session: Some(session),
            provider: Some(provider),
            report,
            diff: None,
            plan_fingerprint_from: Some(self.plan_fingerprint.clone()),
            plan_fingerprint_to: Some(observed_fingerprint.into()),
            wave: None,
            mode_from: None,
            mode_to: None,
            summary: None,
        });
        Ok(())
    }

    /// Adopt a newly approved plan revision for a diverged run.
    ///
    /// Lands on `Blocked`, never straight on `Active`: attaching a
    /// coordinator is `start --resume`'s job, and collapsing the two would
    /// mean a revision could be accepted by a session that then never picks
    /// the work up.
    ///
    /// A fingerprint identical to the pinned one is refused rather than
    /// accepted as a no-op — the receipt says the plan diverged, so "nothing
    /// changed" means the caller is looking at a different file than finish
    /// was.
    ///
    /// # Errors
    ///
    /// Returns [`RunTransition`] if the run is not `Diverged`, or
    /// [`RunTransition::RevisionUnchanged`] if `new_fingerprint` matches the
    /// fingerprint already pinned.
    pub fn accept_revision(
        &mut self,
        new_fingerprint: impl Into<String>,
        session: SessionId,
        provider: Provider,
        at: impl Into<String>,
    ) -> Result<(), RunTransition> {
        self.require(&[RunStatus::Diverged], "accept-revision")?;
        let new_fingerprint = new_fingerprint.into();
        if new_fingerprint == self.plan_fingerprint {
            return Err(RunTransition::RevisionUnchanged {
                fingerprint: new_fingerprint,
            });
        }
        let previous = std::mem::replace(&mut self.plan_fingerprint, new_fingerprint.clone());
        self.status = RunStatus::Blocked;
        self.push(RunCheckpoint {
            at: at.into(),
            kind: CheckpointKind::RevisionAccepted,
            status: RunStatus::Blocked,
            session: Some(session),
            provider: Some(provider),
            report: None,
            diff: None,
            plan_fingerprint_from: Some(previous),
            plan_fingerprint_to: Some(new_fingerprint),
            wave: None,
            mode_from: None,
            mode_to: None,
            summary: None,
        });
        Ok(())
    }

    /// Record a mid-wave stop: the coordinator stops before the wave is done
    /// (a usage limit, the end of the day, a switch of machine) and says where
    /// it left off.
    ///
    /// Lands on `Blocked`, the status `start --resume` re-attaches from, and
    /// keeps the lock, because the run is not over.
    ///
    /// # Errors
    ///
    /// Returns [`RunTransition`] if the run is not `Active`.
    pub fn pause(
        &mut self,
        session: SessionId,
        provider: Provider,
        summary: String,
        at: impl Into<String>,
    ) -> Result<(), RunTransition> {
        self.require(&[RunStatus::Active], "pause")?;
        self.status = RunStatus::Blocked;
        self.push(RunCheckpoint {
            at: at.into(),
            kind: CheckpointKind::Paused,
            status: RunStatus::Blocked,
            session: Some(session),
            provider: Some(provider),
            report: None,
            diff: None,
            plan_fingerprint_from: None,
            plan_fingerprint_to: None,
            wave: None,
            mode_from: None,
            mode_to: None,
            summary: Some(summary),
        });
        Ok(())
    }
}
