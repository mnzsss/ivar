//! Local routing state for workflow fallback: which provider instances and
//! models are cooling down, which attempts are open, and which feature/task
//! pairs have a writer.
//!
//! One file, `.ivar/workflow/state.json`, changed only inside a short
//! transaction ([`transact`]) that holds an exclusive lock, so two `ivar`
//! processes never interleave. It is local to the machine and holds no raw
//! harness output, only structured outcomes. Every time is a Unix second
//! passed in, so the rules are testable without a clock.
//!
//! A cooldown ends at `until`. The first selection after it claims an
//! exclusive, expiring probe on the entry; a probe nobody answers expires and
//! can be claimed again. A success clears only the cooldown generation its
//! probe claimed, so an old success never erases a newer failure.

use serde::{Deserialize, Serialize};

use crate::domain::workflow::Runner;
use crate::infra::hash;

mod persist;

pub use persist::{transact, transact_at, unix_now};

#[cfg(test)]
#[path = "../../tests/unit/store/workflow_state.rs"]
mod tests;

/// The shape of `state.json`.
pub const CURRENT_VERSION: u32 = 1;
/// How long a probe holds its cooldown before another may claim it.
pub const PROBE_SECONDS: u64 = 600;
/// The furthest a reported retry time can push a cooldown.
pub const MAX_RETRY_SECONDS: u64 = 30 * 24 * 60 * 60;
/// How long a finished attempt stays, so a repeated report is idempotent.
const FINISHED_TTL: u64 = 24 * 60 * 60;
/// How long an open attempt with no writer stays before it is forgotten.
const OPEN_TTL: u64 = 24 * 60 * 60;
/// How long an expired cooldown with no probe stays before it is forgotten.
const STALE_COOLDOWN: u64 = 7 * 24 * 60 * 60;
const MAX_FINISHED: usize = 256;

/// What a cooldown covers: a provider instance, or one model on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// The logical provider id.
    pub provider: String,
    /// The harness instance that serves it.
    pub instance: String,
    /// The model, for a cooldown narrower than the instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Whether a scope is the whole instance or one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    /// Every model of the instance.
    Instance,
    /// One model of the instance.
    Model,
}

/// How an attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The work finished.
    Succeeded,
    /// The instance's quota is spent.
    InstanceRateLimited,
    /// The instance cannot serve anything now.
    InstanceUnavailable,
    /// The model, and only the model, cannot be served.
    ModelUnavailable,
    /// The task failed for a reason that is not the provider's.
    TaskFailed,
    /// The attempt was stopped.
    Cancelled,
}

impl Outcome {
    /// The name this outcome has on the command line and in the JSON answers.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::InstanceRateLimited => "instance_rate_limited",
            Self::InstanceUnavailable => "instance_unavailable",
            Self::ModelUnavailable => "model_unavailable",
            Self::TaskFailed => "task_failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// The scope this outcome cools down, when it does.
    #[must_use]
    pub const fn cooldown(self) -> Option<ScopeKind> {
        match self {
            Self::InstanceRateLimited | Self::InstanceUnavailable => Some(ScopeKind::Instance),
            Self::ModelUnavailable => Some(ScopeKind::Model),
            Self::Succeeded | Self::TaskFailed | Self::Cancelled => None,
        }
    }
}

/// A choice the caller considers: a resolved target on a real instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The target's place in the stage's list.
    pub index: usize,
    /// The logical provider of the target.
    pub provider: String,
    /// The model of the target.
    pub model: String,
    /// The instance that would run it.
    pub instance: String,
    /// How it is launched; the terminal evidence of its attempt must match.
    pub runner: Runner,
}

/// The one writer a feature's task may have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Writer {
    /// The feature being written.
    pub feature: String,
    /// The task packet.
    pub task: String,
    /// The ivar execution run that reserved the packet; not the child's T3 run.
    pub run_id: String,
}

/// What a selection needs.
#[derive(Debug, Clone)]
pub struct Request {
    /// The stage, for the record.
    pub stage: String,
    /// The eligible candidates, in chain order.
    pub candidates: Vec<Candidate>,
    /// Candidates already tried: never selected again, but their cooldown
    /// still counts when nothing else can be selected.
    pub attempted: Vec<Candidate>,
    /// The cooldown a classified failure of this attempt starts.
    pub cooldown_seconds: u32,
    /// Set when the attempt writes into a task.
    pub writer: Option<Writer>,
}

/// Why a candidate was passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    /// The target's place in the stage's list.
    pub index: usize,
    /// When it is eligible again.
    pub retry_at: u64,
}

/// The answer of a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Run this candidate, then report with the token.
    Selected {
        /// The chosen target.
        index: usize,
        /// The instance that runs it.
        instance: String,
        /// Opaque; ties the report to this attempt.
        token: String,
        /// Whether it is the first try after a cooldown.
        probe: bool,
        /// Candidates passed over for a cooldown.
        skipped: Vec<Skipped>,
    },
    /// Every candidate is cooling down; the earliest return time.
    CoolingDown {
        /// The earliest time a candidate is eligible.
        retry_at: u64,
        /// Every candidate and when it returns.
        skipped: Vec<Skipped>,
    },
    /// Another attempt already writes this feature's task.
    WriterBusy {
        /// The attempt token that holds the writer.
        token: String,
        /// The ivar execution run that reserved it.
        run_id: String,
    },
    /// No candidate is left to try.
    Unavailable,
}

/// What recording an attempt did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recorded {
    /// How the attempt ended.
    pub outcome: Outcome,
    /// What the cooldown covers, when one was started or extended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<ScopeKind>,
    /// When the cooldown ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<u64>,
}

/// Recording was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    /// No such token, or it was forgotten.
    UnknownAttempt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Probe {
    token: String,
    expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Cooldown {
    scope: Scope,
    until: u64,
    generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    probe: Option<Probe>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Claim {
    scope: Scope,
    generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Finished {
    at: u64,
    result: Recorded,
}

/// One selection that has not been answered, or has been.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    token: String,
    stage: String,
    index: usize,
    provider: String,
    model: String,
    instance: String,
    #[serde(default)]
    runner: Runner,
    cooldown_seconds: u32,
    created_at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    claims: Vec<Claim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writer: Option<Writer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    finished: Option<Finished>,
}

impl Attempt {
    /// The provider of the selected target.
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The model of the selected target.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// How the selected target is launched.
    #[must_use]
    pub const fn runner(&self) -> Runner {
        self.runner
    }
}

/// The contents of `state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    version: u32,
    /// Counts tokens and cooldown generations; never reused.
    seq: u64,
    #[serde(default)]
    cooldowns: Vec<Cooldown>,
    #[serde(default)]
    attempts: Vec<Attempt>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            seq: 0,
            cooldowns: Vec::new(),
            attempts: Vec::new(),
        }
    }
}

/// How one cooldown entry treats a new attempt.
enum Gate {
    Free,
    /// Expired, no live probe: the attempt may claim it.
    Probe(usize),
    /// Busy until this time: cooling, or another attempt's probe.
    Blocked(u64),
}

impl State {
    /// The attempt a token names.
    #[must_use]
    pub fn attempt(&self, token: &str) -> Option<&Attempt> {
        self.attempts.iter().find(|a| a.token == token)
    }

    fn gate(&self, scope: &Scope, now: u64) -> Gate {
        let Some((at, entry)) = self
            .cooldowns
            .iter()
            .enumerate()
            .find(|(_, c)| &c.scope == scope)
        else {
            return Gate::Free;
        };
        if entry.until > now {
            return Gate::Blocked(entry.until);
        }
        match &entry.probe {
            Some(probe) if probe.expires_at > now => Gate::Blocked(probe.expires_at),
            _ => Gate::Probe(at),
        }
    }

    /// Drop what is old: finished attempts past their window or the cap,
    /// open attempts with no writer, and long-expired cooldowns. A pending
    /// writer and a live probe are never dropped.
    fn prune(&mut self, now: u64) {
        self.attempts.retain(|a| match &a.finished {
            Some(done) => now.saturating_sub(done.at) <= FINISHED_TTL,
            None => a.writer.is_some() || now.saturating_sub(a.created_at) <= OPEN_TTL,
        });
        let finished = self
            .attempts
            .iter()
            .filter(|a| a.finished.is_some())
            .count();
        let mut excess = finished.saturating_sub(MAX_FINISHED);
        self.attempts.retain(|a| {
            if excess > 0 && a.finished.is_some() {
                excess -= 1;
                return false;
            }
            true
        });
        self.cooldowns.retain(|c| {
            c.until > now
                || c.probe.as_ref().is_some_and(|p| p.expires_at > now)
                || now.saturating_sub(c.until) <= STALE_COOLDOWN
        });
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    /// Choose the first candidate that is not cooling down, claiming the
    /// writer key and any expired cooldown's probe in the same step. When none
    /// can be chosen, a cooling candidate (tried or not) makes the answer
    /// `CoolingDown` rather than `Unavailable`.
    pub fn select(&mut self, request: &Request, now: u64) -> Selection {
        if let Some(writer) = &request.writer {
            let holder = self.attempts.iter().find_map(|a| {
                let held = a.writer.as_ref()?;
                (a.finished.is_none() && held.feature == writer.feature && held.task == writer.task)
                    .then(|| (a.token.clone(), held.run_id.clone()))
            });
            if let Some((token, run_id)) = holder {
                return Selection::WriterBusy { token, run_id };
            }
        }
        let mut skipped = Vec::new();
        for candidate in &request.candidates {
            let (blocked, claims) = self.gates(candidate, now);
            if let Some(retry_at) = blocked {
                skipped.push(Skipped {
                    index: candidate.index,
                    retry_at,
                });
                continue;
            }
            return self.reserve(request, candidate, &claims, now, skipped);
        }
        for candidate in &request.attempted {
            if let (Some(retry_at), _) = self.gates(candidate, now) {
                skipped.push(Skipped {
                    index: candidate.index,
                    retry_at,
                });
            }
        }
        skipped.sort_by_key(|s| s.index);
        match skipped.iter().map(|s| s.retry_at).min() {
            Some(retry_at) => Selection::CoolingDown { retry_at, skipped },
            None => Selection::Unavailable,
        }
    }

    /// The latest time a candidate's scopes are blocked until, if they are,
    /// and the expired cooldowns it would probe otherwise.
    fn gates(&self, candidate: &Candidate, now: u64) -> (Option<u64>, Vec<usize>) {
        let mut claims = Vec::new();
        let mut blocked: Option<u64> = None;
        for kind in [ScopeKind::Instance, ScopeKind::Model] {
            match self.gate(&scope_of(candidate, kind), now) {
                Gate::Free => {}
                Gate::Probe(at) => claims.push(at),
                Gate::Blocked(until) => blocked = blocked.max(Some(until)),
            }
        }
        (blocked, claims)
    }

    fn reserve(
        &mut self,
        request: &Request,
        candidate: &Candidate,
        probes: &[usize],
        now: u64,
        skipped: Vec<Skipped>,
    ) -> Selection {
        let seq = self.next_seq();
        let nonce = hash::text(&format!("{seq}:{now}:{}", std::process::id()));
        let token = format!("wf_{seq}_{}", nonce.get(..24).unwrap_or(&nonce));
        let mut claims = Vec::new();
        for &at in probes {
            let Some(entry) = self.cooldowns.get_mut(at) else {
                continue;
            };
            entry.probe = Some(Probe {
                token: token.clone(),
                expires_at: now.saturating_add(PROBE_SECONDS),
            });
            claims.push(Claim {
                scope: entry.scope.clone(),
                generation: entry.generation,
            });
        }
        self.attempts.push(Attempt {
            token: token.clone(),
            stage: request.stage.clone(),
            index: candidate.index,
            provider: candidate.provider.clone(),
            model: candidate.model.clone(),
            instance: candidate.instance.clone(),
            runner: candidate.runner,
            cooldown_seconds: request.cooldown_seconds,
            created_at: now,
            claims,
            writer: request.writer.clone(),
            finished: None,
        });
        Selection::Selected {
            index: candidate.index,
            instance: candidate.instance.clone(),
            token,
            probe: !probes.is_empty(),
            skipped,
        }
    }

    /// End an attempt. Repeating a report returns the first result. A
    /// classified failure starts or extends a cooldown to the latest of its
    /// current end, `now` plus the stage's cooldown and `retry_at`; a success
    /// clears only the cooldown generation its probe claimed.
    ///
    /// # Errors
    ///
    /// [`RecordError::UnknownAttempt`] when the token is not in the state.
    pub fn record(
        &mut self,
        token: &str,
        outcome: Outcome,
        retry_at: Option<u64>,
        now: u64,
    ) -> Result<(Recorded, bool), RecordError> {
        let attempt = self
            .attempts
            .iter()
            .find(|a| a.token == token)
            .ok_or(RecordError::UnknownAttempt)?
            .clone();
        if let Some(done) = &attempt.finished {
            return Ok((done.result.clone(), true));
        }
        let mut recorded = Recorded {
            outcome,
            scope: None,
            retry_at: None,
        };
        let cooled = outcome.cooldown().map(|kind| {
            let scope = scope_of_attempt(&attempt, kind);
            let reported = retry_at
                .unwrap_or(0)
                .min(now.saturating_add(MAX_RETRY_SECONDS));
            let mine = now.saturating_add(u64::from(attempt.cooldown_seconds));
            let generation = self.next_seq();
            let until = match self.cooldowns.iter_mut().find(|c| c.scope == scope) {
                Some(entry) => {
                    entry.until = entry.until.max(mine).max(reported);
                    entry.generation = generation;
                    entry.probe = None;
                    entry.until
                }
                None => {
                    let until = mine.max(reported);
                    self.cooldowns.push(Cooldown {
                        scope: scope.clone(),
                        until,
                        generation,
                        probe: None,
                    });
                    until
                }
            };
            (kind, scope, until)
        });
        if let Some((kind, _, until)) = &cooled {
            recorded.scope = Some(*kind);
            recorded.retry_at = Some(*until);
        }
        for claim in &attempt.claims {
            if cooled
                .as_ref()
                .is_some_and(|(_, scope, _)| scope == &claim.scope)
            {
                continue;
            }
            self.settle(token, claim, outcome == Outcome::Succeeded);
        }
        if let Some(open) = self.attempts.iter_mut().find(|a| a.token == token) {
            open.finished = Some(Finished {
                at: now,
                result: recorded.clone(),
            });
        }
        Ok((recorded, false))
    }

    /// Release the probe `token` holds on `claim`'s cooldown; on success, and
    /// only if no failure replaced the generation it claimed, clear it.
    fn settle(&mut self, token: &str, claim: &Claim, succeeded: bool) {
        let Some(entry) = self.cooldowns.iter_mut().find(|c| c.scope == claim.scope) else {
            return;
        };
        let mine = entry.probe.as_ref().is_none_or(|p| p.token == token);
        if succeeded && mine && entry.generation == claim.generation {
            self.cooldowns.retain(|c| c.scope != claim.scope);
        } else if entry.probe.as_ref().is_some_and(|p| p.token == token) {
            entry.probe = None;
        }
    }
}

fn scope_of(candidate: &Candidate, kind: ScopeKind) -> Scope {
    Scope {
        provider: candidate.provider.clone(),
        instance: candidate.instance.clone(),
        model: (kind == ScopeKind::Model).then(|| candidate.model.clone()),
    }
}

fn scope_of_attempt(attempt: &Attempt, kind: ScopeKind) -> Scope {
    Scope {
        provider: attempt.provider.clone(),
        instance: attempt.instance.clone(),
        model: (kind == ScopeKind::Model).then(|| attempt.model.clone()),
    }
}
