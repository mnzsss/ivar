//! The local git exclude that keeps hall-root skill links out of commits.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::skill_sync::{Action, State, Step};
use crate::error::{Failure, Warning};
use crate::infra::{fs, proc};
use crate::store::layout::Layout;

const EXCLUDE_BEGIN: &str =
    "# >>> ivar: skill links at the hall root (managed, local to this clone)";
const EXCLUDE_END: &str = "# <<< ivar";

/// Exclude every link before it exists, so no moment has one git would pick
/// up. Without the exclude (`file` is an error or cannot be written), only the
/// removals stay in `steps`: no link is created that could be committed.
pub(super) fn exclude_before_linking(
    layout: &Layout,
    file: Result<Option<&Utf8PathBuf>, &String>,
    state: &State,
    steps: &mut Vec<Step>,
    warnings: &mut Vec<Warning>,
) {
    let written = file.is_ok_and(|file| {
        let Some(file) = file else { return true };
        let mut paths = recorded_paths(state);
        paths.extend(
            steps
                .iter()
                .filter(|step| step.action != Action::Remove)
                .filter_map(|step| step.target.strip_prefix(layout.root()).ok())
                .map(|path| format!("/{path}")),
        );
        write_exclude(file, paths, warnings)
    });
    if !written {
        steps.retain(|step| step.action == Action::Remove);
    }
}

/// The local exclude file git reads for this hall, wherever the git dir is:
/// a worktree or submodule hall has a `.git` file, not a directory.
pub(super) fn exclude_file(layout: &Layout) -> Result<Option<Utf8PathBuf>, String> {
    // No `.git` at all: not a repository, so nothing to keep out of a commit.
    if !fs::exists(&layout.root().join(".git")).map_err(|e| Failure::from(e).what)? {
        return Ok(None);
    }
    let command = proc::Command::new("git")
        .args(["rev-parse", "--git-path", "info/exclude"])
        .cwd(layout.root());
    let output = proc::capture(&command).map_err(|e| e.to_string())?;
    if !output.success() {
        return Err(format!(
            "could not find the git exclude file ({})",
            output.diagnostic()
        ));
    }
    let path = Utf8PathBuf::from(output.stdout.trim());
    Ok(Some(if path.is_absolute() {
        path
    } else {
        layout.root().join(path)
    }))
}

/// The `/`-rooted exclude line of every link `state` records.
pub(super) fn recorded_paths(state: &State) -> Vec<String> {
    state
        .installations
        .values()
        .flat_map(|entry| entry.providers.values())
        .map(|provider| format!("/{}", provider.target_path))
        .collect()
}

/// Keep the exclude file listing exactly `paths`, the root links ivar has
/// recorded.
///
/// The file is local and never committed, which is the point: a link is
/// absolute, so committing it would break every other clone, and a personal
/// skill's link must not publish its name. `.gitignore` would also hide
/// skills a user committed under the same dirs. Only the block between the
/// markers is rewritten, and only when it says something else. Returns whether
/// the file is right now.
pub(super) fn write_exclude(
    file: &Utf8Path,
    mut paths: Vec<String>,
    warnings: &mut Vec<Warning>,
) -> bool {
    paths.sort();
    paths.dedup();

    let current = fs::read_text(file).ok().flatten().unwrap_or_default();
    let mut kept = Vec::new();
    let mut inside = false;
    for line in current.lines() {
        if line == EXCLUDE_BEGIN {
            inside = true;
        } else if inside && line == EXCLUDE_END {
            inside = false;
        } else if !inside {
            kept.push(line);
        }
    }
    let mut text = kept.join("\n");
    if !paths.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(EXCLUDE_BEGIN);
        for path in &paths {
            text.push('\n');
            text.push_str(path);
        }
        text.push('\n');
        text.push_str(EXCLUDE_END);
    }
    if !text.is_empty() {
        text.push('\n');
    }
    if text == current {
        return true;
    }
    let written = match file.parent() {
        Some(parent) => fs::ensure_dir(parent),
        None => Ok(()),
    }
    .and_then(|()| fs::write_text(file, &text));
    if let Err(e) = written {
        warnings.push(Warning::new(
            "skill.sync.exclude_failed",
            file.to_string(),
            Failure::from(e).what,
        ));
        return false;
    }
    true
}
