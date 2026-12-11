use super::*;
use crate::action::memory::legacy;
use crate::domain::memory_page::{next_page_number, number_prefix};

const FINGERPRINT_PREFIX: &str = "sha256:";

/// The update pages directory, relative to the hall root.
pub(super) const UPDATE_DIR_REL: &str = "docs/memory/update";

/// The names in the update pages directory.
pub(super) fn update_file_names(
    layout: &crate::store::layout::Layout,
) -> Result<Vec<String>, Failure> {
    crate::action::memory::lint::update_file_names(layout).map_err(|source| {
        Failure::failed(
            "feature.cleanup_update_dir_unreadable",
            format!(
                "could not read the update pages directory `{}`: {source}",
                layout.update_pages_dir()
            ),
        )
    })
}

/// Refuses a record whose `NNN` is missing or repeated in the update pages
/// directory. Only uniqueness is required, not the next free number: a record
/// keeps no outcome after a partial cleanup, so a retry cannot be told from a
/// fresh apply, and files added since the record was written must not refuse
/// it. The record itself is left out of the count.
fn check_record_number(
    layout: &crate::store::layout::Layout,
    canonical_record: &std::path::Path,
    canonical_update_pages: &std::path::Path,
    record_path: &Utf8Path,
    feature_hint: &str,
) -> Result<(), Failure> {
    let file_name = canonical_record
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let direct = canonical_record.parent() == Some(canonical_update_pages);
    let mut others = update_file_names(layout)?;
    if direct {
        others.retain(|name| *name != file_name);
    }
    let expected = next_page_number(&others);
    let tail = number_prefix(&file_name).map_or_else(
        || format!("{feature_hint}.cleanup.json"),
        |(_, rest)| rest.to_owned(),
    );
    let expected_path = format!("{UPDATE_DIR_REL}/{expected:03}-{tail}");
    let reason = match number_prefix(&file_name) {
        None => format!("cleanup record `{record_path}` has no `NNN-` number in its name"),
        Some((number, _))
            if others
                .iter()
                .any(|name| number_prefix(name).is_some_and(|(n, _)| n == number)) =>
        {
            format!("cleanup record `{record_path}` repeats the number {number:03} of another file")
        }
        Some(_) => return Ok(()),
    };
    Err(Failure::blocked("feature.cleanup_record_number_invalid", reason)
        .expected(format!("`{expected_path}`"))
        .actual(format!("`{record_path}`"))
        .fix(FixAction::safe(
            "feature.cleanup_rename_record",
            format!(
                "Rename the record to `{expected_path}`, or copy `record_path` from `ivar feature cleanup {feature_hint} --preview --json`."
            ),
        )))
}

pub(super) fn write_record_outcome(
    layout: &crate::store::layout::Layout,
    mut record: CleanupRecord,
    record_path: &Utf8Path,
    apply_outcome: &CleanupApplyOutcome,
) -> Result<(), Failure> {
    let abs_record_path = if record_path.is_absolute() {
        record_path.to_path_buf()
    } else {
        layout.root().join(record_path)
    };
    record.outcome = Some(apply_outcome.clone());
    let record_json = json::to_canonical_string(&record)?;
    fs::write_atomic(&abs_record_path, record_json.as_bytes()).map_err(|source| {
        Failure::failed(
            "feature.cleanup_record_write_failed",
            format!("could not write cleanup outcome to record `{record_path}`: {source}"),
        )
    })
}

/// The migration command, when `docs/updates` still holds pages `feature cleanup` cannot read.
fn legacy_migration_fix(layout: &crate::store::layout::Layout) -> Option<String> {
    if !legacy::updates_need_migration(layout) {
        return None;
    }
    legacy::migration_command(layout, crate::git::inside_work_tree(layout.root()))
}

pub(super) fn load_and_validate_record(
    record_path: &Utf8Path,
    layout: &crate::store::layout::Layout,
    feature_hint: &str,
) -> Result<CleanupRecord, Failure> {
    let update_pages = layout.update_pages_dir();

    let abs_record_path = if record_path.is_absolute() {
        record_path.to_path_buf()
    } else {
        layout.root().join(record_path)
    };

    let outside = |reason: String| {
        let mut failure = Failure::blocked("feature.cleanup_record_outside_docs_updates", reason);
        if let Some(command) = legacy_migration_fix(layout) {
            failure = failure.fix(
                FixAction::safe(
                    "feature.cleanup_migrate_legacy_updates",
                    "This hall still keeps its pages in `docs/updates`; move them under `docs/memory`, commit the move, then pass the record from `docs/memory/update`.",
                )
                .command(command),
            );
        }
        failure
    };

    let canonical_update_pages = fs_err::canonicalize(&update_pages).map_err(|_| {
        outside(format!(
            "the update pages directory `{update_pages}` does not exist, so cleanup record `{record_path}` cannot be read from it"
        ))
    })?;

    let canonical_record = fs_err::canonicalize(&abs_record_path).map_err(|_| {
        Failure::blocked(
            "feature.cleanup_record_not_found",
            format!("cleanup record `{record_path}` does not exist"),
        )
    })?;

    if !canonical_record.starts_with(&canonical_update_pages) {
        return Err(outside(format!(
            "cleanup record `{record_path}` must resolve inside `{update_pages}`"
        )));
    }

    let content = crate::infra::fs::read_text(&abs_record_path)
        .map_err(|err| {
            Failure::blocked(
                "feature.cleanup_record_not_found",
                format!("failed to read cleanup record `{record_path}`: {err}"),
            )
        })?
        .ok_or_else(|| {
            Failure::blocked(
                "feature.cleanup_record_not_found",
                format!("cleanup record `{record_path}` does not exist"),
            )
        })?;

    let record: CleanupRecord = serde_json::from_str(&content).map_err(|err| {
        Failure::blocked(
            "feature.cleanup_record_malformed",
            format!("failed to parse cleanup record `{record_path}`: {err}"),
        )
    })?;

    record.validate().map_err(|err| {
        Failure::blocked(
            "feature.cleanup_record_invalid",
            format!("cleanup record at `{record_path}` is invalid: {err}"),
        )
    })?;

    check_record_number(
        layout,
        &canonical_record,
        &canonical_update_pages,
        record_path,
        feature_hint,
    )?;

    Ok(record)
}

pub(super) fn validate_record_against_preview(
    record: &CleanupRecord,
    preview: &CleanupPreview,
    forge_consulted: bool,
) -> Result<(), Failure> {
    if record.feature != preview.feature || record.branch != preview.branch {
        return Err(Failure::blocked(
            "feature.cleanup_record_feature_mismatch",
            format!(
                "cleanup record feature `{}` (branch `{}`) does not match feature `{}` (branch `{}`)",
                record.feature, record.branch, preview.feature, preview.branch
            ),
        ));
    }

    let recorded = record
        .fingerprint
        .strip_prefix(FINGERPRINT_PREFIX)
        .unwrap_or(&record.fingerprint);
    if recorded != preview.fingerprint {
        let mut failure = Failure::blocked(
            "feature.cleanup_fingerprint_mismatch",
            format!(
                "the state of feature `{}` has drifted since the cleanup record was written",
                preview.feature
            ),
        )
        .expected(format!("record fingerprint `{}`", record.fingerprint))
        .actual(format!(
            "current preview fingerprint `{}`",
            preview.fingerprint
        ))
        .fix(FixAction::safe(
            "feature.cleanup_re_preview",
            format!(
                "Rerun `/ivar-feature-cleanup {}` to update the docs and record with the new fingerprint.",
                preview.feature
            ),
        ));
        if forge_consulted {
            failure = failure.fix(FixAction::safe(
                "feature.cleanup_forge_moved",
                "A repo's delivery rests on a pull-request lookup, and the forge now answers differently than it did for the record. Re-run the preview to see the forge's current answer.",
            ));
        }
        return Err(failure);
    }

    if !record.approvals.delivery.approved {
        return Err(Failure::blocked(
            "feature.cleanup_delivery_not_approved",
            format!(
                "delivery approval is false in cleanup record for feature `{}`",
                preview.feature
            ),
        ));
    }

    if !record.approvals.teardown.approved {
        return Err(Failure::blocked(
            "feature.cleanup_teardown_not_approved",
            format!(
                "teardown approval is false in cleanup record for feature `{}`",
                preview.feature
            ),
        ));
    }

    if preview.has_blockers() {
        let command = format!("ivar feature cleanup {} --preview", preview.feature);
        return Err(Failure::blocked(
            "feature.cleanup_blocked",
            format!(
                "feature `{}` cannot be cleaned up due to blockers",
                preview.feature
            ),
        )
        .fix(
            FixAction::safe(
                "feature.cleanup_resolve_blockers",
                format!("List the blockers with `{command}`, resolve them, then clean up again."),
            )
            .command(command),
        ));
    }

    Ok(())
}
