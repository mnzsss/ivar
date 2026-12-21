//! The refusal `feature delete` and `feature cleanup` share while a feature
//! holds writer reservations.

use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::store::workflow_state::Held;

/// Refuse a teardown while any of `features` holds a writer reservation that
/// has not been reported.
///
/// A reservation lives in the routing state, outside the feature's directory,
/// so removing the directory would drop the receipt and the child references
/// that identify the writer while the reservation stayed behind, and a new
/// feature of the same name would then wait on it. The reservations are
/// reconciled first, as for a rename. `routing` is the state the caller holds
/// until the teardown ends, so no reservation can be made in between.
///
/// # Errors
///
/// A blocked [`Failure`] naming the features and their task packets.
pub(crate) fn refuse_open_writers<'a>(
    routing: &Held,
    features: impl IntoIterator<Item = &'a FeatureName>,
) -> Result<(), Failure> {
    let mut held = Vec::new();
    for feature in features {
        let tasks: Vec<String> = routing
            .open_writers(feature.as_str())
            .into_iter()
            .map(|writer| writer.task)
            .collect();
        if !tasks.is_empty() {
            held.push((feature, tasks));
        }
    }
    let Some((first, _)) = held.first() else {
        return Ok(());
    };
    let list = held
        .iter()
        .map(|(feature, tasks)| format!("`{feature}` (task {})", tasks.join(", ")))
        .collect::<Vec<_>>()
        .join("; ");
    let command = format!("ivar workflow writers {first}");
    Err(Failure::blocked(
        "feature.open_writers",
        format!("open writer reservations remain for {list}"),
    )
    .expected("every writer reservation to be reported before the feature is torn down")
    .actual(list)
    .fix(
        FixAction::safe(
            "feature.reconcile_writers",
            format!(
                "`{command}` lists them, and `ivar workflow record` releases each once its \
                 writer has stopped. Then run the command again."
            ),
        )
        .command(command),
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/feature/open_writers.rs"]
pub(crate) mod tests;
