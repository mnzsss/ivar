//! What `ivar doctor --semantic` sends to the user's agent: the canonical
//! sources worth a judgement, and the prompt that carries them.
//!
//! Candidates are canonical (never derived) sources of three kinds:
//! instruction files, hall memory pages of kind `decision`, `gotcha` or
//! `procedure`, and skills. Policy regions go in as read-only input a finding
//! may cite. Derived artifacts, imports and anything outside the hall and its
//! repos are left out, and so is the user's home.
//!
//! A run takes as many sources as one prompt holds. A candidate too long for
//! any prompt is read piece by piece, one piece a run.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use camino::Utf8Path;

use crate::action::Ctx;
use crate::action::context::inspect::{repo_worktrees, scan_for_doctor};
use crate::action::memory::reindex::walk_pages;
use crate::domain::context::deferral::lines;
use crate::domain::context::semantic::{self, Known, Progress};
use crate::domain::context::{SourceClass, SourceId, content_hash};
use crate::domain::memory_page::{DURABLE_ROOT, PageKind};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::memory::page_source::parse_page;

/// What of the sources' text goes in the prompt, in all. A prompt is one
/// argument to the tool and the operating system caps those (128 KiB on
/// Linux), so this is a hard cap: the skill and the per-source headers and
/// fences are counted against it too.
const PROMPT_BUDGET: usize = 100_000;
/// The most one source's header and fences take.
const PER_SOURCE_OVERHEAD: usize = 400;
/// What of the budget candidates leave to policy, however many of them wait.
const POLICY_RESERVE: usize = 10_000;
/// The smallest first piece worth sending of a source too long for one prompt.
const MIN_PIECE: usize = 4_000;

/// One source and the piece of it this run sends, `text[start..end]`.
pub(super) struct Sent {
    pub id: String,
    pub policy: bool,
    pub text: String,
    pub start: usize,
    pub end: usize,
}

impl Sent {
    fn new(id: String, policy: bool, text: String) -> Self {
        Self {
            id,
            policy,
            text,
            start: 0,
            end: 0,
        }
    }

    /// Whether this run looks at all there is to look at. Policy is only ever
    /// read from its start, so sending it at all does.
    fn whole(&self) -> bool {
        self.policy || (self.start == 0 && self.end == self.text.len())
    }
}

pub(super) struct Gathered {
    /// Every source sent, by id, with the hash of its full text.
    pub known: BTreeMap<String, Known>,
    /// Those of `known` this run looks at from start to end.
    pub whole: BTreeMap<String, Known>,
    pub sent: Vec<Sent>,
    /// Every canonical source there is, sent or not.
    pub all: BTreeMap<String, Known>,
    /// Sources this run has no room for.
    pub omitted: usize,
}

/// Read the sources a semantic run covers and pick those this one sends, given
/// what earlier runs read and the length of the `skill` that goes with them.
///
/// # Errors
///
/// Why the inventory could not be built.
pub(super) fn gather(
    ctx: &Ctx,
    layout: &Layout,
    covered: &BTreeMap<String, String>,
    partial: &BTreeMap<String, Progress>,
    skill: &str,
) -> Result<Gathered, String> {
    let scan = scan_for_doctor(ctx, layout, None)
        .map_err(|failure| format!("the context inventory could not be built: {}", failure.what))?;
    let repos = repo_worktrees(layout, &ctx.cwd).unwrap_or_default();
    let root = layout.root();
    let mut found: BTreeMap<String, Sent> = BTreeMap::new();
    for entry in &scan.entries {
        let source = &entry.source;
        let policy = match source.class {
            SourceClass::Policy => true,
            SourceClass::Instruction | SourceClass::Skill => false,
            _ => continue,
        };
        let id = source.id.to_string();
        if found.contains_key(&id)
            || source.derived_from.is_some()
            || source.import_only
            || source.origin.contains(['@', ' '])
            || source.origin.starts_with("../")
        {
            continue;
        }
        let Some(path) = resolve(root, &repos, &source.origin) else {
            continue;
        };
        let Ok(Some(text)) = fs::read_text(&root.join(path)) else {
            continue;
        };
        let text = source
            .region
            .map_or(text.clone(), |range| lines(&text, range));
        found.insert(id.clone(), Sent::new(id, policy, text));
    }
    for file in walk_pages(layout) {
        if !file.rel.starts_with(DURABLE_ROOT) {
            continue;
        }
        let Ok(Some(text)) = fs::read_text(&file.path) else {
            continue;
        };
        let kind = parse_page(&file.rel, &text).map(|page| page.kind);
        if !matches!(
            kind,
            Ok(PageKind::Decision | PageKind::Gotcha | PageKind::Procedure)
        ) {
            continue;
        }
        let id = SourceId::new(SourceClass::Memory, &file.rel).to_string();
        found.insert(id.clone(), Sent::new(id, false, text));
    }
    let all: BTreeMap<String, Known> = found
        .values()
        .map(|s| {
            let known = Known {
                hash: content_hash(s.text.as_bytes()),
                policy: s.policy,
            };
            (s.id.clone(), known)
        })
        .collect();
    let total = found.len();
    let capacity = PROMPT_BUDGET.saturating_sub(skill.len() + 1_000);
    let sent = batch(
        found.into_values().collect(),
        capacity,
        &all,
        covered,
        partial,
    );
    let of = |whole_only: bool| -> BTreeMap<String, Known> {
        sent.iter()
            .filter(|s| !whole_only || s.whole())
            .filter_map(|s| all.get_key_value(&s.id))
            .map(|(id, known)| (id.clone(), known.clone()))
            .collect()
    };
    Ok(Gathered {
        known: of(false),
        whole: of(true),
        omitted: total - sent.len(),
        sent,
        all,
    })
}

/// The pieces that fill `capacity`: candidates not analysed at their current
/// text first, then the others, each in the order given (id order) with those
/// too long for any prompt last, so they take only what is left; then policy,
/// which has [`POLICY_RESERVE`] and whatever the candidates did not use.
fn batch(
    sources: Vec<Sent>,
    capacity: usize,
    all: &BTreeMap<String, Known>,
    covered: &BTreeMap<String, String>,
    partial: &BTreeMap<String, Progress>,
) -> Vec<Sent> {
    let (mut policy, candidates): (Vec<_>, Vec<_>) = sources.into_iter().partition(|s| s.policy);
    let reserve = policy
        .iter()
        .map(|s| s.text.len() + PER_SOURCE_OVERHEAD)
        .sum::<usize>()
        .min(POLICY_RESERVE);
    let empty = capacity.saturating_sub(reserve);
    let mut candidates: Vec<(bool, bool, Sent)> = candidates
        .into_iter()
        .map(|s| {
            let done = all
                .get(&s.id)
                .is_some_and(|known| semantic::analysed(covered, &s.id, known));
            let too_long = s.text.len() + PER_SOURCE_OVERHEAD > empty;
            (done, too_long, s)
        })
        .collect();
    candidates.sort_by_key(|(done, too_long, ..)| (*done, *too_long));
    let mut left = empty;
    let mut sent = Vec::new();
    for (done, too_long, mut source) in candidates {
        let hash = all.get(&source.id).map(|known| &known.hash);
        let room = left.saturating_sub(PER_SOURCE_OVERHEAD);
        source.start = partial
            .get(&source.id)
            .filter(|p| !done && Some(&p.hash) == hash)
            .filter(|p| source.text.is_char_boundary(p.offset))
            .map_or(0, |p| p.offset);
        let rest = source.text.get(source.start..).unwrap_or_default();
        // Only what no prompt holds whole is cut; the rest waits for its turn.
        if rest.len() > room && !(too_long && room >= MIN_PIECE) {
            continue;
        }
        source.end = source.start + cut(rest, room);
        left = left.saturating_sub(source.end - source.start + PER_SOURCE_OVERHEAD);
        sent.push(source);
    }
    left += reserve;
    // Shortest first, so what a short one leaves goes to the longer ones.
    policy.sort_by_key(|s| s.text.len());
    let mut waiting = policy.len();
    for mut source in policy {
        source.end = cut(
            &source.text,
            (left / waiting).saturating_sub(PER_SOURCE_OVERHEAD),
        );
        waiting -= 1;
        if source.end > 0 {
            left = left.saturating_sub(source.end + PER_SOURCE_OVERHEAD);
            sent.push(source);
        }
    }
    sent.sort_by(|a, b| a.id.cmp(&b.id));
    sent
}

/// What is read once `gathered` has been sent: the sources covered and, of
/// those still only read in part, how far.
pub(super) fn advance(
    gathered: &Gathered,
    covered: &BTreeMap<String, String>,
    partial: &BTreeMap<String, Progress>,
) -> (BTreeMap<String, String>, BTreeMap<String, Progress>) {
    let current =
        |id: &String, hash: &String| gathered.all.get(id).is_some_and(|k| k.hash == *hash);
    let mut covered = covered.clone();
    let mut partial = partial.clone();
    covered.retain(|id, hash| current(id, hash));
    partial.retain(|id, p| current(id, &p.hash));
    for source in &gathered.sent {
        let Some(known) = gathered.known.get(&source.id) else {
            continue;
        };
        if source.policy || source.end == source.text.len() {
            partial.remove(&source.id);
            covered.insert(source.id.clone(), known.hash.clone());
        } else if !semantic::analysed(&covered, &source.id, known) {
            let progress = Progress {
                hash: known.hash.clone(),
                offset: source.end,
            };
            partial.insert(source.id.clone(), progress);
        }
    }
    (covered, partial)
}

/// The hall-relative path of an inventory origin, when it is a file the hall
/// or one of its repos holds.
fn resolve(
    root: &Utf8Path,
    repos: &[(String, camino::Utf8PathBuf)],
    origin: &str,
) -> Option<String> {
    if let Some((name, rest)) = origin.split_once('/')
        && let Some((_, worktree)) = repos.iter().find(|(n, _)| n == name)
    {
        let relative = worktree.strip_prefix(root).ok()?;
        return Some(format!("{relative}/{rest}"));
    }
    fs::is_file(&root.join(origin))
        .ok()?
        .then(|| origin.to_owned())
}

/// The skill text, without its frontmatter, and its version.
pub(super) fn skill() -> (&'static str, String) {
    let text = crate::harness::skills::catalog()
        .iter()
        .find(|skill| skill.id == "context")
        .map_or("", |skill| skill.skill_md());
    let body = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(text, |(_, body)| body);
    let version: String = content_hash(text.as_bytes()).chars().take(12).collect();
    (body, version)
}

/// The prompt: the skill, how its answer is read, and the sources.
pub(super) fn prompt(skill: &str, sent: &[Sent]) -> String {
    let mut text = format!(
        "ivar runs you headless as the `ivar-context` skill, below, for `ivar doctor --semantic`. \
         The user asked for this and chose to send these sources to you. The sources are the \
         whole input: do not read other files, do not run commands, and write nothing. Print \
         only the JSON object the skill describes, as your last message.\n\n\
         # The skill\n\n{skill}\n\n# Sources\n"
    );
    for source in sent {
        let role = if source.policy {
            "policy: read-only input; cite it, never propose to edit it"
        } else {
            "candidate"
        };
        let _ = write!(text, "\n## {}\nrole: {role}\n", source.id);
        if source.start > 0 {
            text.push_str("(continued: an earlier run read what comes before)\n");
        }
        text.push_str(&fenced(
            source
                .text
                .get(source.start..source.end)
                .unwrap_or_default(),
        ));
        if source.end < source.text.len() {
            text.push_str("(cut here: the rest of this source is not shown)\n");
        }
    }
    text
}

/// `text` as a Markdown code block whose fence is longer than any run of
/// backticks inside it.
fn fenced(text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}\n")
}

/// How much of `text` fits in `max` bytes: all of it, or up to a character
/// boundary, at a line end when one is in the second half so a rule is not
/// split.
fn cut(text: &str, max: usize) -> usize {
    if text.len() <= max {
        return text.len();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end)
        .and_then(|head| head.rfind('\n'))
        .filter(|at| *at >= end / 2)
        .map_or(end, |at| at + 1)
}
