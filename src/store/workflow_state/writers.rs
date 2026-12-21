//! The writer reservations a feature holds, as a reader sees them.

use serde::Serialize;

use super::State;
use crate::domain::workflow::Runner;

/// One open writer reservation: a packet an attempt may still be writing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenWriter {
    /// The task packet's stem.
    pub task: String,
    /// The ivar execution run that reserved it.
    pub run_id: String,
    /// The run's plan fingerprint when it was reserved; empty for a reservation
    /// made before the fingerprint was kept. Work is current only while this
    /// equals the run's fingerprint: `execute accept-revision` changes the
    /// fingerprint and leaves the run id.
    pub plan_fingerprint: String,
    /// The attempt that holds it; the token `record` takes.
    pub attempt_token: String,
    /// The logical provider of the writer.
    pub provider: String,
    /// The model of the writer.
    pub model: String,
    /// The instance that runs it.
    pub instance: String,
    /// How it is launched.
    pub runner: Runner,
    /// When it was reserved, in Unix seconds.
    pub created_at: u64,
}

impl State {
    /// Every writer `feature` holds that has not been reported, oldest first.
    #[must_use]
    pub fn open_writers(&self, feature: &str) -> Vec<OpenWriter> {
        let mut open: Vec<OpenWriter> = self
            .attempts
            .iter()
            .filter(|a| a.finished.is_none())
            .filter_map(|a| {
                let held = a.writer.as_ref().filter(|w| w.feature == feature)?;
                Some(OpenWriter {
                    task: held.task.clone(),
                    run_id: held.run_id.clone(),
                    plan_fingerprint: held.plan_fingerprint.clone(),
                    attempt_token: a.token.clone(),
                    provider: a.provider.clone(),
                    model: a.model.clone(),
                    instance: a.instance.clone(),
                    runner: a.runner,
                    created_at: a.created_at,
                })
            })
            .collect();
        open.sort_by(|a, b| (a.created_at, &a.task).cmp(&(b.created_at, &b.task)));
        open
    }
}
