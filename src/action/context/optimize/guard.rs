//! What an edit to a hall file may touch.
//!
//! The same rules apply when a proposal is built (an edit that would be
//! refused becomes a recommendation) and when it is applied.

use camino::Utf8Path;

use crate::domain::context::policy;
use crate::domain::context::proposal::{REPO_PREFIX, is_safe_relative};
use crate::domain::context::root_file;
use crate::infra::fs;

/// Files at the hall root that ivar generates for the providers.
const GENERATED_ROOT_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md", "GEMINI.md"];

/// Whether a repo file: a proposal that touches one becomes a plan draft.
#[must_use]
pub(super) fn is_repo_path(path: &str) -> bool {
    path.starts_with(REPO_PREFIX)
}

/// Why `path` may not be written, or `None` when it is an ordinary hall file.
///
/// Ownership: ivar owns generated artifacts, its manifest, the provider
/// config and its own state; the user's secrets and git internals are never
/// written either. What is left is the hall's authored content.
pub(super) fn path_refusal(path: &str) -> Option<String> {
    if !is_safe_relative(path) {
        return Some(format!("`{path}` is not a path inside the hall"));
    }
    let first = path.split('/').next().unwrap_or_default();
    let skills = path.starts_with(".ivar/skills/");
    if path == "ivar.json" || first == ".git" || first.starts_with(".env") {
        return Some(format!("`{path}` is owned by ivar or holds secrets"));
    }
    if first.starts_with('.') && !skills {
        return Some(format!(
            "`{path}` is generated or local state, not an authored hall file"
        ));
    }
    if GENERATED_ROOT_FILES.contains(&path) {
        return Some(format!(
            "`{path}` is a generated artifact; the canonical source is `HALL.md`"
        ));
    }
    None
}

/// Why `path` on disk may not be replaced: it is a symlink, or resolves
/// outside the hall.
pub(super) fn disk_refusal(root: &Utf8Path, path: &str) -> Option<String> {
    let abs = root.join(path);
    let Ok(real_root) = fs::canonicalize(root) else {
        return None;
    };
    // A file that does not exist yet is judged by its nearest existing
    // ancestor: a link there would carry the write outside the hall.
    let mut existing = abs.as_path();
    let real = loop {
        if let Ok(real) = fs::canonicalize(existing) {
            break real;
        }
        existing = existing.parent()?;
    };
    let suffix = existing.strip_prefix(root).ok()?;
    (real != real_root.join(suffix)).then(|| format!("`{path}` is a link, or sits behind one"))
}

/// Why replacing `old` with `new` in the hall file `path` is refused, or
/// `None`. Policy and managed regions are compared byte for byte.
pub(super) fn edit_refusal(path: &str, old: &str, new: &str) -> Option<String> {
    if root_file::is_generated(old) {
        return Some(format!("`{path}` is a file ivar generated"));
    }
    if let Err(problem) = policy::validate(old) {
        return Some(format!(
            "`{path}` has invalid policy markers ({problem}); nothing is edited until they are fixed"
        ));
    }
    if let Err(problem) = policy::validate(new) {
        return Some(format!(
            "the edit would break the markers of `{path}`: {problem}"
        ));
    }
    if path == "HALL.md" && !policy::has_policy(old) {
        return Some(
            "`HALL.md` has no explicit `ivar:policy` block, so all of it counts as policy"
                .to_owned(),
        );
    }
    if regions(old) != regions(new) {
        return Some(format!(
            "the edit would change a policy or managed region of `{path}`"
        ));
    }
    None
}

/// The text of every policy block and of the managed region, in order.
fn regions(text: &str) -> (Vec<String>, Option<String>) {
    let layout = policy::scan(text);
    let slice = |range: std::ops::Range<usize>| text.get(range).unwrap_or_default().to_owned();
    (
        layout
            .policy
            .iter()
            .map(|b| slice(b.bytes.clone()))
            .collect(),
        layout.managed.map(slice),
    )
}
