//! What `ivar doctor --semantic` sends to the user's agent: the canonical
//! sources worth a judgement, and the prompt that carries them.
//!
//! Candidates are canonical (never derived) sources of three kinds:
//! instruction files, hall memory pages of kind `decision`, `gotcha` or
//! `procedure`, and skills. Policy regions go in as read-only input a finding
//! may cite. Derived artifacts, imports and anything outside the hall and its
//! repos are left out, and so is the user's home.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use camino::Utf8Path;

use crate::action::Ctx;
use crate::action::context::inspect::{repo_worktrees, scan_for_doctor};
use crate::action::memory::reindex::walk_pages;
use crate::domain::context::deferral::lines;
use crate::domain::context::semantic::{self, Known};
use crate::domain::context::{SourceClass, SourceId, content_hash};
use crate::domain::memory_page::{DURABLE_ROOT, PageKind};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::memory::page_source::parse_page;

/// The most sources one run sends.
const MAX_SOURCES: usize = 40;
/// What of the sources' text goes in the prompt, in all. A prompt is one
/// argument to the tool and the operating system caps those (128 KiB on
/// Linux), so this is a hard cap: the skill and the per-source headers and
/// fences are counted against it too.
const PROMPT_BUDGET: usize = 100_000;
/// The most one source's header and fences take.
const PER_SOURCE_OVERHEAD: usize = 400;

/// One source, as it is sent.
pub(super) struct Sent {
    pub id: String,
    pub policy: bool,
    pub text: String,
}

pub(super) struct Gathered {
    /// Every source sent, by id, with the hash of its full text.
    pub known: BTreeMap<String, Known>,
    pub sent: Vec<Sent>,
    /// Every canonical source there is, sent or not.
    pub all: BTreeMap<String, Known>,
    /// Sources past [`MAX_SOURCES`], left out.
    pub omitted: usize,
}

/// Read the sources a semantic run covers.
///
/// # Errors
///
/// Why the inventory could not be built.
pub(super) fn gather(
    ctx: &Ctx,
    layout: &Layout,
    covered: &BTreeMap<String, String>,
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
        found.insert(id.clone(), Sent { id, policy, text });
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
        found.insert(
            id.clone(),
            Sent {
                id,
                policy: false,
                text,
            },
        );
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
    // Candidates not analysed at their current text, then the other
    // candidates, then policy. The sort is stable, so each group stays in id
    // order, and the cap leaves out policy before any candidate.
    let mut sent: Vec<Sent> = found.into_values().collect();
    sent.sort_by_key(|s| {
        let done = all
            .get(&s.id)
            .is_some_and(|known| semantic::analysed(covered, &s.id, known));
        (s.policy, done)
    });
    let omitted = sent.len().saturating_sub(MAX_SOURCES);
    sent.truncate(MAX_SOURCES);
    sent.sort_by(|a, b| a.id.cmp(&b.id));
    let known = sent
        .iter()
        .filter_map(|s| all.get_key_value(&s.id))
        .map(|(id, known)| (id.clone(), known.clone()))
        .collect();
    Ok(Gathered {
        known,
        sent,
        all,
        omitted,
    })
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

/// The prompt: the skill, how its answer is read, and the sources. With it,
/// how many candidate sources are cut to fit; policy is not counted, as
/// coverage leaves it out.
pub(super) fn prompt(skill: &str, sent: &[Sent]) -> (String, usize) {
    let fixed = skill.len() + 1_000 + PER_SOURCE_OVERHEAD * sent.len();
    let share = PROMPT_BUDGET.saturating_sub(fixed) / sent.len().max(1);
    let mut text = format!(
        "ivar runs you headless as the `ivar-context` skill, below, for `ivar doctor --semantic`. \
         The user asked for this and chose to send these sources to you. The sources are the \
         whole input: do not read other files, do not run commands, and write nothing. Print \
         only the JSON object the skill describes, as your last message.\n\n\
         # The skill\n\n{skill}\n\n# Sources\n"
    );
    let mut clipped = 0;
    for source in sent {
        let role = if source.policy {
            "policy: read-only input; cite it, never propose to edit it"
        } else {
            "candidate"
        };
        let (shown, cut) = clip(&source.text, share);
        let _ = write!(text, "\n## {}\nrole: {role}\n", source.id);
        text.push_str(&fenced(shown));
        if cut {
            clipped += usize::from(!source.policy);
            text.push_str("(cut here: the rest of this source is not shown)\n");
        }
    }
    (text, clipped)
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

/// At most `max` bytes of `text`, cut at a character boundary.
fn clip(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text.get(..end).unwrap_or_default(), true)
}
