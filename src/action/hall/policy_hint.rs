//! The one-time hint to add an `ivar:policy` block to an existing `HALL.md`.
//!
//! Shown by `ivar doctor` and `ivar status` in human output only, when `HALL.md`
//! has no policy block at all. Showing it records an empty marker file under
//! `.ivar/context/`, so it is not repeated; `--json` never shows it and never
//! writes the marker. Nothing here ever edits `HALL.md`.
//!
//! A `HALL.md` whose markers are invalid is read as all policy (the safe
//! reading), so it gets no hint either: the user has markers to fix first.

use std::io;

use camino::Utf8PathBuf;

use crate::domain::context::policy;
use crate::infra::fs;
use crate::store::layout::Layout;

/// A hint waiting to be printed.
#[derive(Debug, Clone)]
pub struct PolicyHint {
    marker: Utf8PathBuf,
}

/// The hint for `layout`, when `HALL.md` has no policy block and the hint has
/// not been shown before. Read-only.
pub(super) fn pending(layout: &Layout) -> Option<PolicyHint> {
    let marker = layout.policy_hint_marker();
    if fs::exists(&marker).unwrap_or(true) {
        return None;
    }
    let hall = fs::read_text(&layout.hall_instructions()).ok().flatten()?;
    let scanned = policy::scan(&hall);
    (scanned.problems.is_empty() && scanned.policy.is_empty()).then_some(PolicyHint { marker })
}

impl PolicyHint {
    /// Print the hint, then record that it was shown. The marker is written
    /// only once the line is out; a failed write only means the hint repeats.
    pub(super) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "[info] `HALL.md` has no `ivar:policy` block, so all of it is policy. Wrap the \
             standing rules in {} … {} to let the rest be organised. Shown once; nothing was \
             changed. See docs/guides/policy-block.md.",
            policy::POLICY_START,
            policy::POLICY_END
        )?;
        w.flush()?;
        if let Some(parent) = self.marker.parent() {
            let _ = fs::ensure_dir(parent);
        }
        let _ = fs::write_text(&self.marker, "");
        Ok(())
    }
}
