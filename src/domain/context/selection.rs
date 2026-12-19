/// Whether Codex CLI exposes only skill names and locations in its initial
/// catalog. `None` means the version is not known well enough to project.
#[must_use]
pub fn selection_mode(version: Option<(u32, u32, u32)>, omit: Option<bool>) -> Option<bool> {
    let (major, minor, patch) = version?;
    Some(omit.unwrap_or((major, minor, patch) >= (0, 176, 0)))
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/selection.rs"]
mod tests;
