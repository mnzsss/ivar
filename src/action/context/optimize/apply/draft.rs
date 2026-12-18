//! Plan drafts for proposals that target repository files.

use super::{Action, Layout, OptimizeInput, Planned, Proposal, Refused, fs, refuse};
use crate::domain::name::FeatureName;

/// A repo file is never written: the proposal becomes a plan draft in an
/// existing feature, and never over an existing file.
pub(super) fn plan_draft(
    layout: &Layout,
    proposal: Proposal,
    input: &OptimizeInput,
) -> Result<Planned, Refused> {
    let id = proposal.id.clone();
    let Some(name) = input.feature.as_deref() else {
        return Err(refuse(
            &id,
            "optimize.feature_required",
            "the target is a repo file, which ivar never writes; pass `--feature <name>` to write a plan draft in that feature",
        ));
    };
    let feature = FeatureName::new(name)
        .map_err(|e| refuse(&id, "optimize.unknown_feature", e.to_string()))?;
    let dir = layout.plan_dir(&feature);
    if !fs::is_dir(&dir).unwrap_or(false) {
        return Err(refuse(
            &id,
            "optimize.unknown_feature",
            format!("there is no feature `{name}`"),
        ));
    }
    let path = dir.join(format!("context-proposal-{id}.md"));
    if fs::exists(&path).unwrap_or(true) {
        return Err(refuse(
            &id,
            "optimize.draft_exists",
            "a plan draft for this proposal already exists and is never overwritten",
        ));
    }
    let draft = draft_text(&proposal);
    Ok(Planned {
        proposal,
        action: Action::Draft(path, draft),
    })
}

fn draft_text(p: &Proposal) -> String {
    let sources: String = p
        .sources
        .iter()
        .map(|s| format!("- `{}` sha256 `{}`\n", s.path, s.sha256))
        .collect();
    format!(
        "# Context proposal {id}\n\n\
         Drafted by `ivar context optimize`. ivar never writes repo files: review this\n\
         with `ivar-plan-feature` and make the edit in a feature session.\n\n\
         - Origin: `{origin}`\n- Destination: `{destination}` ({kind})\n- Reason: {reason}\n\
         - Evidence: {evidence}\n\n## Sources at proposal time\n\n{sources}\n\
         The edit is stale if any of them changed.\n\n## Edit\n\n```diff\n{edit}```\n",
        id = p.id,
        origin = p.origin.path,
        destination = p.destination.path,
        kind = p.destination.kind,
        reason = p.reason,
        evidence = p.evidence.join(", "),
        edit = p.edit.as_deref().unwrap_or_default(),
    )
}
