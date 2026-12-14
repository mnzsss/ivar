//! Shared capability declarations for inspect, doctor and session reports.

use std::io;

use serde::Serialize;

use crate::action::session::env::SessionEnv;
use crate::action::{Ctx, read_manifest};
use crate::domain::capability::{
    CONTEXT_ALTERNATIVE, ContextState, ContextSupport, provider_support,
};
use crate::domain::context::usage::Harness;
use crate::domain::provider::Provider;
use crate::error::{Failure, WriteHuman};
use crate::store::layout::Layout;

#[derive(Debug, Clone, Serialize)]
pub struct ContextCapabilities {
    pub provider: Provider,
    pub harness: &'static str,
    /// The gateway covered by the declaration. Actual routing is session-specific.
    pub gateway: Option<&'static str>,
    pub features: ContextSupport,
}

impl ContextCapabilities {
    pub(super) fn new(provider: Provider, harness: Option<Harness>) -> Self {
        let features = match harness {
            Some(harness) => provider_support(provider).context_for(harness),
            None => provider_support(provider).context,
        };
        Self {
            provider,
            harness: harness.map_or(provider.id(), Harness::as_str),
            gateway: (features.gateway_importer.state != ContextState::Unsupported)
                .then_some("OmniRouter"),
            features,
        }
    }
}

pub(crate) fn for_provider(provider: Provider) -> Vec<ContextCapabilities> {
    let harnesses: &[_] = match provider {
        Provider::ClaudeCode => &[Some(Harness::ClaudeCode)],
        Provider::Codex => &[Some(Harness::Codex)],
        Provider::T3 => &[Some(Harness::ClaudeCode), Some(Harness::Codex)],
        Provider::OpenCode | Provider::Omp => &[None],
    };
    harnesses
        .iter()
        .map(|&harness| ContextCapabilities::new(provider, harness))
        .collect()
}

pub(crate) fn current_provider(ctx: &Ctx) -> Option<Provider> {
    let session_id = std::env::var("IVAR_SESSION_ID").ok();
    SessionEnv::resolve_for_agent(&ctx.cwd, session_id.as_deref())
        .ok()
        .flatten()
        .map(|env| env.provider)
        .or_else(|| std::env::var("IVAR_PROVIDER").ok()?.parse().ok())
}

/// The providers an inventory answers for: the session's own, or every
/// available one outside a session. Refused only when none supports context.
pub(super) fn inventory_providers(ctx: &Ctx, layout: &Layout) -> Result<Vec<Provider>, Failure> {
    if let Some(provider) = current_provider(ctx) {
        require_support(provider)?;
        return Ok(vec![provider]);
    }
    let manifest = read_manifest(layout)?;
    let providers = manifest.providers();
    if !providers.available().iter().copied().any(supports_context) {
        require_support(providers.default_provider())?;
    }
    Ok(providers.available().to_vec())
}

pub(crate) fn supports_context(provider: Provider) -> bool {
    provider_support(provider).context.static_inventory.state != ContextState::Unsupported
}

pub(super) fn require_support(provider: Provider) -> Result<(), Failure> {
    if !supports_context(provider) {
        return Err(Failure::blocked(
            "context.unsupported",
            format!("Context is unsupported for {provider}. {CONTEXT_ALTERNATIVE}"),
        ));
    }
    Ok(())
}

impl WriteHuman for ContextCapabilities {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Context capabilities for {} (harness {})",
            self.provider, self.harness
        )?;
        if self.features.static_inventory.state == ContextState::Unsupported {
            return writeln!(w, "  unsupported — {CONTEXT_ALTERNATIVE}");
        }
        if let Some(gateway) = self.gateway {
            let importer = self.features.gateway_importer;
            writeln!(
                w,
                "  Gateway: {gateway}: {} — {}",
                importer.state.as_str(),
                importer.detail
            )?;
        }
        let features = self.features;
        for (name, capability) in [
            ("Static inventory", features.static_inventory),
            ("Telemetry import", features.telemetry_import),
            ("Gateway importer", features.gateway_importer),
            ("Skill filters", features.skill_filters),
            ("MCP tool filters", features.mcp_tool_filters),
            ("Per-profile native agents", features.native_agents),
            ("Tool search / deferred schemas", features.deferred_schemas),
            ("Request capture", features.request_capture),
        ] {
            write!(w, "  {name}: {}", capability.state.as_str())?;
            if name == "Telemetry import"
                && let Some(version) = features.verified_telemetry_version
            {
                write!(w, " (harness {version})")?;
            }
            writeln!(w, " — {}", capability.detail)?;
        }
        match features.instruction_limit_bytes {
            Some(limit) => writeln!(w, "  Instruction limit: {limit} bytes")?,
            None => writeln!(w, "  Instruction limit: not declared")?,
        }
        Ok(())
    }
}
