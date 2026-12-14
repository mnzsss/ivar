//! The name a conversion promotes: the discovery doc's that lists the session.

use crate::action::Ctx;
use crate::domain::name::{FeatureName, SessionId};
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::discovery;
use crate::store::layout::Layout;

/// The feature name of the one discovery doc that lists `session_id`.
pub(super) fn find_owning_feature_name(
    ctx: &Ctx,
    layout: &Layout,
    session_id: &SessionId,
) -> Result<FeatureName, Failure> {
    let listed = crate::action::discovery::list::list(
        ctx,
        &crate::action::discovery::list::ListInput { status: None },
    )?
    .value;
    let mut matching_names: Vec<FeatureName> = Vec::new();
    for summary in &listed.discoveries {
        let (doc_path, fallback_name) = match &summary.name {
            crate::action::discovery::list::DiscoveryName::Feature(feature_name) => (
                layout.discovery_doc(feature_name),
                Some(feature_name.clone()),
            ),
            crate::action::discovery::list::DiscoveryName::Session(id) => {
                (layout.discovery_session(id).join("discovery.md"), None)
            }
        };

        // Parsed directly rather than through `load_at`: the loop skips a
        // doc it cannot read, so `load_at`'s only added value — the
        // "no discovery doc for `<name>`" failure — is discarded, and a
        // session-rooted entry has no `FeatureName` to hand it anyway.
        let Some(source) = fs::read_text(&doc_path)? else {
            continue;
        };
        let doc = discovery::parse(&source);

        if doc
            .frontmatter
            .sessions
            .iter()
            .any(|id| id == session_id.as_str())
        {
            let resolved_name = match fallback_name {
                Some(f) => f,
                None => match FeatureName::new(&doc.frontmatter.name) {
                    Ok(f) => f,
                    Err(_) => {
                        return Err(Failure::blocked(
                            "session.convert_invalid_feature_name",
                            format!(
                                "discovery doc at `{doc_path}` specifies invalid feature name `{}`",
                                doc.frontmatter.name
                            ),
                        )
                        .expected("a valid kebab-case feature name in the discovery doc frontmatter `name`")
                        .actual(format!("`{}`", doc.frontmatter.name))
                        .fix(FixAction::safe(
                            "discovery.fix_name",
                            "Edit the `name` field in the discovery doc frontmatter to a valid feature name, then convert again.",
                        )));
                    }
                },
            };
            matching_names.push(resolved_name);
        }
    }

    match matching_names.len() {
        0 => Err(Failure::blocked(
            "session.convert_no_discovery",
            format!("no discovery doc names session `{session_id}`"),
        )
        .expected("a session recorded in exactly one discovery doc's `sessions`")
        .actual("no discovery doc lists this session")
        .fix(FixAction::safe(
            "discovery.amend_first",
            "Write the discovery first — `ivar discovery amend <name>` from inside the session — then convert.",
        ))),
        1 => match matching_names.pop() {
            Some(name) => Ok(name),
            None => unreachable!("length checked"),
        },
        count => Err(Failure::blocked(
            "session.convert_discovery_ambiguous",
            format!("session `{session_id}` is listed by {count} discovery docs"),
        )
        .expected("a session recorded in exactly one discovery doc")
        .actual("more than one discovery doc claims the session")
        .fix(FixAction::safe(
            "discovery.remove_duplicate_session",
            "Remove the session id from every discovery doc except the one it belongs to, then convert again.",
        ))),
    }
}
