//! Instruction files: what a harness reads as instructions, and the files
//! they `@import`.

use std::collections::HashSet;

use camino::{Utf8Path, Utf8PathBuf};

use super::{BrokenImport, MAX_IMPORT_DEPTH, Placement, Walker, Why, canon};
use crate::domain::context::{
    ContextSource, Delivery, ObservabilityState, Owner, Part, Scope, SourceClass,
};
use crate::infra::fs;

fn import_path(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix('@')
        .filter(|path| !path.is_empty() && !path.contains(char::is_whitespace))
}

fn non_blank_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.trim().is_empty())
}

fn is_import_only(text: &str) -> bool {
    let mut lines = non_blank_lines(text).peekable();
    lines.peek().is_some() && lines.all(|line| import_path(line).is_some())
}

/// What `text` `@import`s, in order.
pub(super) fn imports_of(text: &str) -> Vec<String> {
    import_lines(text)
        .map(|(_, path)| path.to_owned())
        .collect()
}

/// Each `@import` of `text` with its line number. An `@` line in a fenced code
/// block is an example, so it imports nothing.
fn import_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut open: Option<(char, usize)> = None;
    text.lines().enumerate().filter_map(move |(index, line)| {
        if let Some((mark, len)) = open {
            let line = line.trim();
            if line.len() >= len && line.chars().all(|c| c == mark) {
                open = None;
            }
            return None;
        }
        open = opened_fence(line);
        if open.is_some() {
            return None;
        }
        import_path(line).map(|path| (index + 1, path))
    })
}

/// The mark and length of the code fence `line` opens, which may be on the
/// line of a list item.
fn opened_fence(line: &str) -> Option<(char, usize)> {
    let mut line = line.trim();
    while let Some((marker, rest)) = line.split_once(' ')
        && (matches!(marker, "-" | "*" | "+") || is_ordinal(marker))
    {
        line = rest.trim_start();
    }
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let info = line.trim_start_matches(mark);
    let count = line.len() - info.len();
    // A backtick after the opening run makes it inline code.
    (count >= 3 && !(mark == '`' && info.contains('`'))).then_some((mark, count))
}

/// Whether `marker` opens an ordered list item: `1.` or `1)`.
fn is_ordinal(marker: &str) -> bool {
    marker
        .strip_suffix(['.', ')'])
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Where a missing `target` would be: two scopes that import one shared file
/// miss the same path, two links to it may miss different ones.
fn resolved(target: &Utf8Path) -> Utf8PathBuf {
    match (target.parent(), target.file_name()) {
        (Some(dir), Some(name)) => canon(dir).join(name),
        _ => target.to_owned(),
    }
}

impl Walker {
    /// An instruction file, then the files it `@import`s, up to
    /// [`MAX_IMPORT_DEPTH`] levels.
    pub(super) fn instruction(
        &mut self,
        origin: &str,
        placement: &Placement,
        path: &Utf8Path,
        text: String,
        depth: usize,
    ) {
        let real = canon(path);
        if self.importing.contains(&real) {
            self.exclude(origin, Why::Cycle);
            return;
        }
        // Already a source: `CLAUDE.md` importing `AGENTS.md` leaves nothing out.
        if !self.visited.insert((placement.scope.clone(), real.clone())) {
            return;
        }
        let imports = imports_of(&text);
        let mut source = ContextSource::new(
            placement.class,
            origin,
            placement.scope.clone(),
            placement.owner,
            placement.delivery,
            placement.observability.clone(),
            text.as_bytes(),
        );
        source.import_only = is_import_only(&text);
        self.push(source, path, vec![(placement.part, text)]);
        self.follow(origin, placement, path, &real, &imports, depth);
    }

    /// List the files `imports` names. `real` is the file that holds them.
    pub(super) fn follow(
        &mut self,
        origin: &str,
        placement: &Placement,
        path: &Utf8Path,
        real: &Utf8Path,
        imports: &[String],
        depth: usize,
    ) {
        let dir = path.parent().map(Utf8Path::to_owned).unwrap_or_default();
        self.importing.push(real.to_owned());
        for import in imports {
            // Claude Code resolves `@~/x` against the home. With no home the
            // import cannot be resolved: skip it rather than call it broken.
            let target = match (import.strip_prefix("~/"), self.home.as_deref()) {
                (Some(rest), Some(home)) => home.join(rest),
                (Some(_), None) => continue,
                (None, _) => dir.join(import),
            };
            // An id never carries an absolute path; `~/x` keeps its spelling.
            let named = match Utf8Path::new(import) {
                p if p.is_absolute() => p.file_name().unwrap_or_default(),
                p => p.as_str(),
            };
            let shown = format!("{origin}@{named}");
            if depth + 1 > MAX_IMPORT_DEPTH {
                self.exclude(&shown, Why::ImportDepth);
                continue;
            }
            if let Some(t) = self.read(&target, &shown) {
                if placement.scope == Scope::Hall {
                    self.hall_edges
                        .push((real.to_owned(), import.clone(), canon(&target)));
                }
                self.instruction(&shown, placement, &target, t, depth + 1);
            } else if matches!(fs::exists(&target), Ok(false))
                && self.missing.insert((real.to_owned(), resolved(&target)))
            {
                self.scan.broken_imports.push(BrokenImport {
                    origin: origin.to_owned(),
                    target: named.to_owned(),
                });
            }
        }
        self.importing.pop();
    }

    /// Record which `@` lines of `HALL.md` (the file `hall`, holding `text`)
    /// reach each file it imports, directly or through other imports.
    pub(super) fn trace_hall_imports(&mut self, hall: &Utf8Path, text: &str) {
        let files: Vec<_> = self
            .scan
            .items
            .iter()
            .filter(|item| {
                item.source.scope == Scope::Hall && item.source.origin.starts_with("HALL.md@")
            })
            .filter_map(|item| Some((item.source.id.clone(), canon(item.path.as_deref()?))))
            .collect();
        for (number, written) in import_lines(text) {
            let mut next: Vec<&Utf8Path> = self
                .hall_edges
                .iter()
                .filter(|(from, import, _)| from == hall && import == written)
                .map(|(_, _, to)| to.as_path())
                .collect();
            // `HALL.md` itself is never expanded: an import of it must not
            // lend this line to everything else it imports.
            let mut reached = HashSet::from([hall]);
            while let Some(file) = next.pop() {
                if reached.insert(file) {
                    next.extend(
                        self.hall_edges
                            .iter()
                            .filter(|(from, _, _)| from == file)
                            .map(|(_, _, to)| to.as_path()),
                    );
                }
            }
            for (id, file) in &files {
                if file != hall && reached.contains(file.as_path()) {
                    self.scan
                        .hall_imports
                        .entry(id.clone())
                        .or_default()
                        .insert(number);
                }
            }
        }
    }

    /// Instruction files in the directories above the hall: they are loaded by
    /// the harness, but are not the hall's. None above the discovery ceiling
    /// is read, so a test hall never reports the files around its temp dir. A
    /// ceiling that is not above the hall is ignored, as discovery ignores it.
    pub(super) fn parents(&mut self, hall: &Utf8Path) {
        let ceiling =
            crate::store::layout::discovery_ceiling().filter(|c| canon(hall).starts_with(c));
        let mut dir = hall.parent();
        let mut up = String::new();
        while let Some(d) = dir {
            if ceiling.as_ref().is_some_and(|c| !canon(d).starts_with(c)) {
                break;
            }
            up.push_str("../");
            for file in ["AGENTS.md", "CLAUDE.md"] {
                let path = d.join(file);
                // Relative to the hall: an id never carries an absolute path.
                let shown = format!("{up}{file}");
                let in_place = canon(d).join(file);
                if let Some(text) = self.read_allowing(&path, &shown, Some(&in_place)) {
                    let mut source = ContextSource::new(
                        SourceClass::External,
                        &shown,
                        Scope::User,
                        Owner::User,
                        Delivery::Always,
                        ObservabilityState::Unknown {
                            reason: "outside the hall: delivery depends on the harness".to_owned(),
                        },
                        text.as_bytes(),
                    );
                    source.import_only = is_import_only(&text);
                    self.push(source, &path, vec![(Part::Whole, text)]);
                }
            }
            dir = d.parent();
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/context/scan/instructions.rs"]
mod tests;
