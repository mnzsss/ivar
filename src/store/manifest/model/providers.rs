//! A hall's provider configuration.

use serde::{Deserialize, Serialize};

use crate::domain::provider::Provider;

/// A hall's provider configuration: which harnesses it knows about, and which
/// one `ivar session start` picks when none is named explicitly.
///
/// Unlike [`Manifest`], this type does not validate its own invariants at
/// construction — `providers.default` being a member of `providers.available`
/// is checked by [`Manifest::validate`], not here, because the check needs
/// nothing from `Providers` that `Manifest` cannot already see, and keeping
/// every invariant check in one place (rather than splitting it between this
/// type and `Manifest`) is what keeps [`Error`]'s variants exhaustive and easy
/// to audit against the module doc comment's list of three.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Providers {
    /// Every provider id this hall knows about.
    pub(super) available: Vec<Provider>,
    pub(super) default: Provider,
}

impl Providers {
    /// Build a `Providers` value. Not validated here — see the type doc
    /// comment for why; [`Manifest::new`] validates the whole `Manifest` this
    /// ends up inside.
    #[must_use]
    pub fn new(available: Vec<Provider>, default: Provider) -> Self {
        Self { available, default }
    }

    /// Every provider this hall knows about.
    #[must_use]
    pub fn available(&self) -> &[Provider] {
        &self.available
    }

    /// The provider `ivar session start` picks when none is named explicitly.
    #[must_use]
    pub fn default_provider(&self) -> Provider {
        self.default
    }

    /// The listed providers that own their harness config, hosted ones excluded.
    pub fn config_owners(&self) -> impl Iterator<Item = Provider> + '_ {
        self.available
            .iter()
            .copied()
            .filter(|provider| provider.config_owner() == *provider)
    }
}

/// The comma-joined provider ids in `providers`, for error messages.
pub(in crate::store::manifest) fn provider_ids(providers: &[Provider]) -> String {
    providers
        .iter()
        .map(Provider::id)
        .collect::<Vec<_>>()
        .join(", ")
}
