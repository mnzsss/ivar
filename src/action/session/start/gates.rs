//! The checks `start` runs before it creates anything: the provider to run,
//! what a relay needs, and whether the harness would load under ivar's guard.

use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::error::{Failure, FixAction, Warning};
use crate::providers;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::super::lookup;

/// Refuse a Codex session that would start without ivar's guard, or an
/// OpenCode one that would load a config layer outside it. The refusal is only
/// a warning for a detached session, asked for or forced by a stdout that is
/// not a tty: its launch command goes through the same check
/// (`session::launch::provider_command`) when it is run.
pub(super) fn launch_preflight(
    layout: &Layout,
    feature: Option<&Feature>,
    provider: Provider,
    detached: bool,
) -> Result<Option<Warning>, Failure> {
    if !matches!(provider, Provider::Codex | Provider::OpenCode) {
        return Ok(None);
    }
    let detached = detached || !crate::infra::term::is_tty(crate::infra::term::Stream::Stdout);
    // The view dir does not exist yet; every layer above it does.
    let sessions_dir = match feature {
        Some(feature) => layout.feature_sessions_dir(&feature.name),
        None => layout.discovery_sessions_dir(),
    };
    let checked = if provider == Provider::Codex {
        providers::codex::trust::preflight(layout.root(), &sessions_dir)
    } else {
        providers::opencode::layers::preflight(layout.root(), &sessions_dir)
    };
    match checked {
        Ok(()) => Ok(None),
        Err(failure) if detached => Ok(Some(Warning::new(
            failure.code,
            layout.root().as_str(),
            format!(
                "{}; launching this session will be refused until this is fixed",
                failure.what
            ),
        ))),
        Err(failure) => Err(failure),
    }
}

/// A relay hands one feature's work to a different provider. With no feature
/// named there is no work to hand over.
pub(super) fn relay_needs_feature() -> Failure {
    Failure::blocked(
        "session.relay_needs_feature",
        "a relay must name the feature to relay on",
    )
    .expected("a feature argument on a relay")
    .actual("no feature given, which would be a discovery session")
    .fix(FixAction::safe(
        "session.relay_pass_feature",
        "Pass the feature to relay on, or drop `--relay` to start a discovery session.",
    ))
}

/// Resolve the provider to run: `raw` parsed, or the manifest's default.
pub(super) fn resolve_provider(
    manifest: &Manifest,
    raw: Option<&str>,
) -> Result<Provider, Failure> {
    match raw {
        Some(value) => value.parse::<Provider>().map_err(Failure::from),
        None => Ok(manifest.providers().default_provider()),
    }
}

/// The relay gates, checked before any state is touched. A relay must name
/// the provider to switch to, there must be a previous session on the feature
/// to relay from, and the provider must actually differ — a same-provider
/// restart is a plain session, not a relay (valhalla: "a Relay passes the
/// work, never the thread").
pub(super) fn check_relay(
    layout: &Layout,
    feature_name: &FeatureName,
    raw_provider: Option<&str>,
    provider: Provider,
) -> Result<(), Failure> {
    if raw_provider.is_none() {
        return Err(Failure::blocked(
            "session.relay_needs_provider",
            "a relay must name the provider to switch to",
        )
        .expected("an explicit `--provider` on a relay")
        .actual("no `--provider` given")
        .fix(FixAction::safe(
            "session.relay_pass_provider",
            "Pass `--provider` with the provider you want the relay to run under.",
        )));
    }

    let previous = lookup::most_recent(layout, feature_name)?.ok_or_else(|| {
        Failure::blocked(
            "session.relay_no_previous",
            format!("feature `{feature_name}` has no previous session to relay from"),
        )
        .expected("an earlier session on this feature")
        .actual("no live session with a session record on this feature")
        .fix(FixAction::safe(
            "session.start_plain",
            "Start a plain session instead — a relay continues the work of an ended one.",
        ))
    })?;

    let previous_provider = previous.state.as_ref().map(SessionState::provider);
    if previous_provider == Some(provider) {
        return Err(Failure::blocked(
            "session.relay_same_provider",
            format!(
                "relay must switch provider; the most recent session on `{feature_name}` already ran `{provider}`"
            ),
        )
        .expected("a provider different from the previous session's")
        .actual(format!("the previous session ran `{provider}`"))
        .fix(FixAction::safe(
            "session.relay_other_provider",
            "Pass `--provider` with a different provider, or drop `--relay` for a plain fresh session.",
        )));
    }

    Ok(())
}
