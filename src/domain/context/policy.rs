//! Explicit `ivar:policy` blocks and the layout rules between them and the
//! `ivar:managed` region of `HALL.md`.
//!
//! Everything here is a pure function of text. The guard and `ivar sync` read
//! the file and hand the content in.

use std::ops::Range;

/// Opens an explicit policy block.
pub const POLICY_START: &str = "<!-- ivar:policy:start -->";
/// Closes an explicit policy block.
pub const POLICY_END: &str = "<!-- ivar:policy:end -->";
/// Opens the region of `HALL.md` that ivar owns. Mirrors the harness constant;
/// `domain` cannot import it, and a test in the harness pins the two together.
pub const MANAGED_START: &str = "<!-- ivar:managed:start -->";
/// Closes the region of `HALL.md` that ivar owns.
pub const MANAGED_END: &str = "<!-- ivar:managed:end -->";

/// An inclusive, 1-based range of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    pub start: usize,
    pub end: usize,
}

impl std::fmt::Display for LineRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.start == self.end {
            write!(f, "line {}", self.start)
        } else {
            write!(f, "lines {}-{}", self.start, self.end)
        }
    }
}

/// One explicit policy block, markers included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyBlock {
    /// Byte range, markers included.
    pub bytes: Range<usize>,
    pub lines: LineRange,
}

/// What is wrong with the marker layout of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutProblem {
    /// A policy start with no end (the block is taken to run to the end of the file).
    UnbalancedPolicyStart {
        line: usize,
    },
    /// A policy end with no start.
    UnbalancedPolicyEnd {
        line: usize,
    },
    /// A policy start inside an open policy block.
    NestedPolicyStart {
        line: usize,
    },
    UnbalancedManagedStart {
        line: usize,
    },
    UnbalancedManagedEnd {
        line: usize,
    },
    /// A policy block and the managed region share bytes.
    Overlap {
        policy: LineRange,
        managed: LineRange,
    },
}

impl std::fmt::Display for LayoutProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnbalancedPolicyStart { line } => {
                write!(
                    f,
                    "`{POLICY_START}` on line {line} has no matching end marker"
                )
            }
            Self::UnbalancedPolicyEnd { line } => {
                write!(
                    f,
                    "`{POLICY_END}` on line {line} has no matching start marker"
                )
            }
            Self::NestedPolicyStart { line } => {
                write!(
                    f,
                    "`{POLICY_START}` on line {line} opens inside another policy block"
                )
            }
            Self::UnbalancedManagedStart { line } => {
                write!(
                    f,
                    "`{MANAGED_START}` on line {line} has no matching end marker"
                )
            }
            Self::UnbalancedManagedEnd { line } => {
                write!(
                    f,
                    "`{MANAGED_END}` on line {line} has no matching start marker"
                )
            }
            Self::Overlap { policy, managed } => write!(
                f,
                "the policy block ({policy}) overlaps the managed region ({managed})"
            ),
        }
    }
}

/// The marker layout of one file, read leniently: whatever is recoverable is
/// returned alongside every problem found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub policy: Vec<PolicyBlock>,
    /// Byte range of the managed region, markers included.
    pub managed: Option<Range<usize>>,
    pub problems: Vec<LayoutProblem>,
}

/// 1-based line of a byte offset.
#[must_use]
pub fn line_of(content: &str, offset: usize) -> usize {
    let end = offset.min(content.len());
    1 + content
        .as_bytes()
        .iter()
        .take(end)
        .filter(|b| **b == b'\n')
        .count()
}

fn line_range(content: &str, bytes: &Range<usize>) -> LineRange {
    LineRange {
        start: line_of(content, bytes.start),
        end: line_of(content, bytes.end.saturating_sub(1).max(bytes.start)),
    }
}

/// Read the policy blocks and managed region of `content`.
///
/// An unterminated policy block runs to the end of the file: when in doubt,
/// more is protected, never less.
#[must_use]
pub fn scan(content: &str) -> Layout {
    let mut layout = Layout::default();

    // A marker wrapped in backticks is prose about the marker (an inline code
    // span renders it literally), not a marker.
    let quoted = |at: usize, len: usize| {
        content[..at].ends_with('`') && content[at + len..].starts_with('`')
    };
    let mut markers: Vec<(usize, bool)> = content
        .match_indices(POLICY_START)
        .filter(|(i, _)| !quoted(*i, POLICY_START.len()))
        .map(|(i, _)| (i, true))
        .chain(
            content
                .match_indices(POLICY_END)
                .filter(|(i, _)| !quoted(*i, POLICY_END.len()))
                .map(|(i, _)| (i, false)),
        )
        .collect();
    markers.sort_unstable();
    let mut open: Option<usize> = None;
    for (at, is_start) in markers {
        match (is_start, open) {
            (true, None) => open = Some(at),
            (true, Some(_)) => layout.problems.push(LayoutProblem::NestedPolicyStart {
                line: line_of(content, at),
            }),
            (false, Some(start)) => {
                let bytes = start..at + POLICY_END.len();
                let lines = line_range(content, &bytes);
                layout.policy.push(PolicyBlock { bytes, lines });
                open = None;
            }
            (false, None) => layout.problems.push(LayoutProblem::UnbalancedPolicyEnd {
                line: line_of(content, at),
            }),
        }
    }
    if let Some(start) = open {
        layout.problems.push(LayoutProblem::UnbalancedPolicyStart {
            line: line_of(content, start),
        });
        let bytes = start..content.len();
        let lines = line_range(content, &bytes);
        layout.policy.push(PolicyBlock { bytes, lines });
    }

    // The managed region is the first start to the first end after it, the
    // same reading the harness uses to splice it.
    match (content.find(MANAGED_START), content.find(MANAGED_END)) {
        (Some(start), Some(end)) if end >= start => {
            layout.managed = Some(start..end + MANAGED_END.len());
        }
        (Some(start), _) => layout.problems.push(LayoutProblem::UnbalancedManagedStart {
            line: line_of(content, start),
        }),
        (None, Some(end)) => layout.problems.push(LayoutProblem::UnbalancedManagedEnd {
            line: line_of(content, end),
        }),
        (None, None) => {}
    }

    if let Some(managed) = &layout.managed {
        for block in &layout.policy {
            if managed.start < block.bytes.end && block.bytes.start < managed.end {
                layout.problems.push(LayoutProblem::Overlap {
                    policy: block.lines,
                    managed: line_range(content, managed),
                });
            }
        }
    }
    layout
}

/// The first marker problem in `content`, if any. `ivar sync` leaves a file
/// that fails this check unchanged.
///
/// # Errors
///
/// Returns the first [`LayoutProblem`].
pub fn validate(content: &str) -> Result<(), LayoutProblem> {
    match scan(content).problems.into_iter().next() {
        Some(problem) => Err(problem),
        None => Ok(()),
    }
}

/// Whether `content` has at least one explicit policy block.
#[must_use]
pub fn has_policy(content: &str) -> bool {
    !scan(content).policy.is_empty()
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// The first policy block that an occurrence of any `old` string overlaps.
/// Empty strings never match.
#[must_use]
pub fn edit_hits_policy(content: &str, old_strings: &[&str]) -> Option<PolicyBlock> {
    let layout = scan(content);
    for old in old_strings.iter().filter(|o| !o.is_empty()) {
        for (at, _) in content.match_indices(old) {
            let occurrence = at..at + old.len();
            if let Some(block) = layout
                .policy
                .iter()
                .find(|b| overlaps(&occurrence, &b.bytes))
            {
                return Some(block.clone());
            }
        }
    }
    None
}

/// The first existing policy block that `new_content` does not keep
/// byte-identical, markers included. The new content must hold exactly the
/// same blocks, in the same order and count, so a block cannot be moved,
/// duplicated, or redrawn by changing the text around its markers.
#[must_use]
pub fn write_drops_policy(existing: &str, new_content: &str) -> Option<PolicyBlock> {
    let old = scan(existing).policy;
    let new = scan(new_content).policy;
    let text = |s: &str, b: &PolicyBlock| s.get(b.bytes.clone()).map(str::to_owned);
    for (i, block) in old.iter().enumerate() {
        let kept = new
            .get(i)
            .is_some_and(|nb| text(new_content, nb) == text(existing, block));
        if !kept {
            return Some(block.clone());
        }
    }
    // Extra blocks the write introduces change what is protected.
    if new.len() > old.len() {
        return old.last().cloned().or_else(|| new.first().cloned());
    }
    None
}

/// Whether `text` contains a policy marker.
#[must_use]
pub fn mentions_policy_marker(text: &str) -> bool {
    text.contains(POLICY_START) || text.contains(POLICY_END)
}

/// One line of a patch hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkKind {
    Context,
    Remove,
    Add,
}

/// What a patch does to one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchOp {
    Add {
        content: String,
    },
    Delete,
    Update {
        hunks: Vec<Vec<(HunkKind, String)>>,
        /// The `*** Move to:` target, when the patch renames the file.
        move_to: Option<String>,
    },
}

/// One file section of a Codex `apply_patch` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePatch {
    pub path: String,
    pub op: PatchOp,
}

/// Parse a Codex `apply_patch` text into per-file sections.
#[must_use]
pub fn parse_patch(text: &str) -> Vec<FilePatch> {
    enum Cur {
        None,
        Add(String, String),
        Update(String, Vec<Vec<(HunkKind, String)>>, Option<String>),
    }
    fn flush(cur: Cur, out: &mut Vec<FilePatch>) {
        match cur {
            Cur::None => {}
            Cur::Add(path, content) => out.push(FilePatch {
                path,
                op: PatchOp::Add { content },
            }),
            Cur::Update(path, hunks, move_to) => out.push(FilePatch {
                path,
                op: PatchOp::Update { hunks, move_to },
            }),
        }
    }
    let mut out = Vec::new();
    let mut cur = Cur::None;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("*** Add File:") {
            flush(std::mem::replace(&mut cur, Cur::None), &mut out);
            cur = Cur::Add(path.trim().to_owned(), String::new());
        } else if let Some(path) = line.strip_prefix("*** Update File:") {
            flush(std::mem::replace(&mut cur, Cur::None), &mut out);
            cur = Cur::Update(path.trim().to_owned(), Vec::new(), None);
        } else if let Some(path) = line.strip_prefix("*** Delete File:") {
            flush(std::mem::replace(&mut cur, Cur::None), &mut out);
            out.push(FilePatch {
                path: path.trim().to_owned(),
                op: PatchOp::Delete,
            });
        } else if let Some(target) = line.strip_prefix("*** Move to:") {
            if let Cur::Update(_, _, move_to) = &mut cur {
                *move_to = Some(target.trim().to_owned());
            }
        } else if line.starts_with("*** ") {
            // Begin/End Patch, Move to, End of File.
            if line.starts_with("*** End Patch") {
                flush(std::mem::replace(&mut cur, Cur::None), &mut out);
            }
        } else {
            match &mut cur {
                Cur::Add(_, content) => {
                    if let Some(added) = line.strip_prefix('+') {
                        content.push_str(added);
                        content.push('\n');
                    }
                }
                Cur::Update(_, hunks, _) => {
                    if line.starts_with("@@") {
                        hunks.push(Vec::new());
                        continue;
                    }
                    let (kind, rest) = match line.chars().next() {
                        Some('+') => (HunkKind::Add, &line[1..]),
                        Some('-') => (HunkKind::Remove, &line[1..]),
                        Some(' ') => (HunkKind::Context, &line[1..]),
                        None => (HunkKind::Context, ""),
                        Some(_) => continue,
                    };
                    if hunks.is_empty() {
                        hunks.push(Vec::new());
                    }
                    if let Some(hunk) = hunks.last_mut() {
                        hunk.push((kind, rest.to_owned()));
                    }
                }
                Cur::None => {}
            }
        }
    }
    flush(cur, &mut out);
    out
}

/// The first policy block a patch to `existing` removes, changes, or inserts
/// into.
#[must_use]
pub fn patch_hits_policy(existing: &str, patch: &FilePatch) -> Option<PolicyBlock> {
    let layout = scan(existing);
    if layout.policy.is_empty() {
        return None;
    }
    match &patch.op {
        PatchOp::Delete => layout.policy.into_iter().next(),
        PatchOp::Add { content } => write_drops_policy(existing, content),
        PatchOp::Update { hunks, move_to } => {
            if move_to.is_some() {
                // The block would leave its protected location.
                return layout.policy.into_iter().next();
            }
            let lines: Vec<&str> = existing.lines().collect();
            let block_at = |idx: usize| {
                layout
                    .policy
                    .iter()
                    .find(|b| b.lines.start - 1 <= idx && idx < b.lines.end)
            };
            for hunk in hunks {
                let old: Vec<&str> = hunk
                    .iter()
                    .filter(|(k, _)| *k != HunkKind::Add)
                    .map(|(_, t)| t.as_str())
                    .collect();
                let removes = hunk.iter().any(|(k, _)| *k == HunkKind::Remove);
                let mut located = false;
                if !old.is_empty() && old.len() <= lines.len() {
                    for at in 0..=lines.len() - old.len() {
                        if !old
                            .iter()
                            .zip(lines.iter().skip(at))
                            .all(|(a, b)| a.trim() == b.trim())
                        {
                            continue;
                        }
                        located = true;
                        let mut idx = at;
                        for (kind, _) in hunk {
                            match kind {
                                HunkKind::Context => idx += 1,
                                HunkKind::Remove => {
                                    if let Some(b) = block_at(idx) {
                                        return Some(b.clone());
                                    }
                                    idx += 1;
                                }
                                HunkKind::Add => {
                                    // Inserted before line `idx`: inside a block
                                    // when it lands after the start marker and
                                    // no later than the end marker.
                                    if let Some(b) = layout
                                        .policy
                                        .iter()
                                        .find(|b| b.lines.start <= idx && idx < b.lines.end)
                                    {
                                        return Some(b.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                if removes && !located {
                    // The hunk does not line up with the file; the patch will
                    // probably fail, but never on a guess that it is harmless.
                    for (kind, text) in hunk {
                        if *kind == HunkKind::Remove
                            && !text.trim().is_empty()
                            && let Some(idx) = lines.iter().position(|l| l.trim() == text.trim())
                            && let Some(b) = block_at(idx)
                        {
                            return Some(b.clone());
                        }
                    }
                }
            }
            None
        }
    }
}
