//! The filesystem walk behind `ivar context inspect`.
//!
//! Closed roots only: a path is read when its canonical form lies inside an
//! allowed root, so a symlink or `..` that leaves the roots is an exclusion,
//! never a read. A file over [`MAX_FILE_BYTES`] is listed but not tokenized.
//! Nothing here fails the walk: what cannot be read is reported and the rest
//! is still returned.

use std::collections::{BTreeSet, HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::session::repo_skills::SOURCE_DIRS;
use crate::domain::context::policy::LineRange;
use crate::domain::context::root_file;
use crate::domain::context::{
    ContextSource, Delivery, Observability, ObservabilityState, Owner, Part, Scope, SourceClass,
    SourceId, classify_hall,
};
use crate::domain::provider::Provider;
use crate::infra::fs;
use crate::store::layout::Layout;

mod hooks;
mod instructions;
mod plugins;
mod shared;

/// Files above this size are never tokenized.
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// How many `@import` levels are followed.
pub(super) const MAX_IMPORT_DEPTH: usize = 4;
/// Allowed for user files only, beside the hall, repo and home roots:
/// home-manager links them into it.
const NIX_STORE: &str = "/nix/store";

/// Why something was left out of the inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    TooLarge,
    Unreadable,
    OutsideRoots,
    ImportDepth,
    Cycle,
}

impl Why {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Unreadable => "unreadable",
            Self::OutsideRoots => "outside_roots",
            Self::ImportDepth => "import_depth",
            Self::Cycle => "cycle",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Exclusion {
    pub path: String,
    pub why: Why,
}

/// One source and the text of each part to measure.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub source: ContextSource,
    /// The file on disk. `None` for generated text. Only `--full` shows it.
    pub path: Option<Utf8PathBuf>,
    pub parts: Vec<(Part, String)>,
}

/// An `@import` whose file does not exist.
#[derive(Debug, Clone)]
pub(super) struct BrokenImport {
    /// The instruction file that imports it.
    pub origin: String,
    /// What it imports, as written, without an absolute path.
    pub target: String,
}

#[derive(Debug, Default)]
pub(super) struct Scan {
    pub items: Vec<Item>,
    pub exclusions: Vec<Exclusion>,
    pub broken_imports: Vec<BrokenImport>,
    pub plugin_skills: HashMap<SourceId, String>,
    /// Skills a `SessionStart` hook names: the harness injects them, so no
    /// tool call needs to show their use.
    pub hook_injected: HashSet<SourceId>,
    /// The `HALL.md` lines whose `@import` chain reaches each file `HALL.md`
    /// imports: a file is listed once but may be reached from several.
    pub hall_imports: HashMap<SourceId, BTreeSet<usize>>,
}

impl Scan {
    /// The memory brief the session-start hook injects.
    pub(super) fn push_brief(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        let source = ContextSource::new(
            SourceClass::Memory,
            "memory brief",
            Scope::Hall,
            Owner::Ivar,
            Delivery::Always,
            ObservabilityState::Known(Observability::Inferred),
            text.as_bytes(),
        );
        self.items.push(Item {
            source,
            path: None,
            parts: vec![(Part::Whole, text)],
        });
    }
}

struct Walker {
    roots: Vec<Utf8PathBuf>,
    scan: Scan,
    /// The files each scope has already listed.
    visited: HashSet<(Scope, Utf8PathBuf)>,
    /// The importing file and the missing path of each broken import.
    missing: HashSet<(Utf8PathBuf, Utf8PathBuf)>,
    /// The instruction files whose imports are being followed.
    importing: Vec<Utf8PathBuf>,
    /// Each import followed in the hall scope: importing file, import as
    /// written, imported file.
    hall_edges: Vec<(Utf8PathBuf, String, Utf8PathBuf)>,
    home: Option<Utf8PathBuf>,
}

/// Where an instruction file sits and how the harness delivers it.
struct Placement {
    class: SourceClass,
    owner: Owner,
    scope: Scope,
    delivery: Delivery,
    part: Part,
    observability: ObservabilityState,
}

impl Placement {
    fn repo(name: &str) -> Self {
        Self {
            class: SourceClass::Instruction,
            owner: Owner::Project,
            scope: Scope::Repo(name.to_owned()),
            delivery: Delivery::PathScoped,
            part: Part::Body,
            observability: ObservabilityState::Known(Observability::Inferred),
        }
    }

    fn hall() -> Self {
        Self {
            class: SourceClass::Instruction,
            owner: Owner::Project,
            scope: Scope::Hall,
            delivery: Delivery::Always,
            part: Part::Whole,
            observability: ObservabilityState::Known(Observability::Inferred),
        }
    }

    fn user() -> Self {
        Self {
            class: SourceClass::External,
            owner: Owner::User,
            scope: Scope::User,
            delivery: Delivery::Always,
            part: Part::Whole,
            observability: ObservabilityState::Unknown {
                reason: "user-level: delivery depends on the harness".to_owned(),
            },
        }
    }
}

/// Walk every root the hall's sessions draw context from.
pub(super) fn walk(
    layout: &Layout,
    repos: &[(String, Utf8PathBuf)],
    home: Option<&Utf8Path>,
) -> Scan {
    walk_with_store(layout, repos, home, Utf8Path::new(NIX_STORE))
}

/// [`walk`] with the store root as a parameter: tests cannot write to the real one.
fn walk_with_store(
    layout: &Layout,
    repos: &[(String, Utf8PathBuf)],
    home: Option<&Utf8Path>,
    store: &Utf8Path,
) -> Scan {
    let mut roots = vec![canon(layout.root())];
    roots.extend(repos.iter().map(|(_, wt)| canon(wt)));
    if let Some(home) = home {
        roots.push(canon(home));
    }
    let mut w = Walker {
        roots,
        scan: Scan::default(),
        visited: HashSet::new(),
        missing: HashSet::new(),
        importing: Vec::new(),
        hall_edges: Vec::new(),
        home: home.map(Utf8Path::to_owned),
    };
    w.hall(layout);
    for (name, worktree) in repos {
        w.repo(name, worktree);
    }
    // Added once the hall and repo files were read: only the user's files, the
    // directories above the hall and the home, may link into the store.
    w.roots.push(canon(store));
    w.parents(layout.root());
    if let Some(home) = home {
        w.user(layout.root(), home);
    }
    w.link_shared();
    w.scan
}

/// Catalog walk for suggestions, including personal Hall skills and native
/// user skills even when no Hall can be discovered.
pub(super) fn walk_for_skill_ranking(
    layout: Option<&Layout>,
    repos: &[(String, Utf8PathBuf)],
    home: Option<&Utf8Path>,
) -> Scan {
    let mut roots: Vec<_> = layout
        .into_iter()
        .map(|layout| canon(layout.root()))
        .collect();
    roots.extend(repos.iter().map(|(_, path)| canon(path)));
    roots.extend(home.map(canon));
    roots.push(canon(Utf8Path::new(NIX_STORE)));
    let mut w = Walker {
        roots,
        scan: Scan::default(),
        visited: HashSet::new(),
        missing: HashSet::new(),
        importing: Vec::new(),
        hall_edges: Vec::new(),
        home: home.map(Utf8Path::to_owned),
    };
    if let Some(layout) = layout {
        for dir in [layout.hall_skills_local(), layout.hall_skills()] {
            w.skills(
                &dir,
                layout.root(),
                "",
                &Scope::Hall,
                SourceClass::Skill,
                Owner::Project,
            );
        }
        for (name, worktree) in repos {
            w.repo_skills(name, worktree);
        }
    }
    if let Some(home) = home {
        let hall = layout.map_or(home, Layout::root);
        w.user_skills(hall, home);
        let first = w.scan.items.len();
        for provider in Provider::ALL {
            w.skills(
                &home.join(provider.user_skills_dir()),
                home,
                "",
                &Scope::User,
                SourceClass::External,
                Owner::User,
            );
        }
        w.mark_copies(first);
        let dir = crate::store::layout::GlobalLayout::at(home).skills();
        w.skills(
            &dir,
            home,
            "",
            &Scope::User,
            SourceClass::External,
            Owner::User,
        );
    }
    w.link_shared();
    w.scan
}

fn canon(path: &Utf8Path) -> Utf8PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn logical(root: &Utf8Path, path: &Utf8Path) -> String {
    path.strip_prefix(root)
        .map_or_else(|_| path.as_str().to_owned(), |p| p.as_str().to_owned())
}

impl Walker {
    fn exclude(&mut self, path: &str, why: Why) {
        self.scan.exclusions.push(Exclusion {
            path: path.to_owned(),
            why,
        });
    }

    /// Read `path` quietly: nothing is recorded, whatever the outcome. It must
    /// resolve to a regular file inside `roots` and be at most `max` bytes.
    fn read_within(path: &Utf8Path, roots: &[Utf8PathBuf], max: u64) -> Option<String> {
        let real = fs::canonicalize(path).ok()?;
        if !roots.iter().any(|r| real.starts_with(r)) {
            return None;
        }
        let meta = fs::stat(&real).ok()??;
        if !meta.is_file() || meta.len() > max {
            return None;
        }
        let bytes = fs::read_bytes(&real).ok()??;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Read `path` when it lies inside the roots and is small enough.
    fn read(&mut self, path: &Utf8Path, shown: &str) -> Option<String> {
        self.read_allowing(path, shown, None)
    }

    /// [`Self::read`], also allowing the one file `also`, which is outside the
    /// roots: a link that resolves anywhere else stays excluded.
    fn read_allowing(
        &mut self,
        path: &Utf8Path,
        shown: &str,
        also: Option<&Utf8Path>,
    ) -> Option<String> {
        let real = match fs::canonicalize(path) {
            Ok(real) => real,
            Err(_) => {
                if matches!(fs::exists(path), Ok(false)) {
                    return None;
                }
                self.exclude(shown, Why::Unreadable);
                return None;
            }
        };
        if also != Some(real.as_path()) && !self.roots.iter().any(|r| real.starts_with(r)) {
            self.exclude(shown, Why::OutsideRoots);
            return None;
        }
        let Ok(Some(meta)) = fs::stat(&real) else {
            self.exclude(shown, Why::Unreadable);
            return None;
        };
        if !meta.is_file() {
            return None;
        }
        if meta.len() > MAX_FILE_BYTES {
            self.exclude(shown, Why::TooLarge);
            return None;
        }
        match fs::read_bytes(&real) {
            Ok(Some(bytes)) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            _ => {
                self.exclude(shown, Why::Unreadable);
                None
            }
        }
    }

    fn push(&mut self, source: ContextSource, path: &Utf8Path, parts: Vec<(Part, String)>) {
        self.scan.items.push(Item {
            source,
            path: Some(path.to_owned()),
            parts,
        });
    }

    fn hall(&mut self, layout: &Layout) {
        let root = layout.root().to_owned();
        let hall_md = layout.hall_instructions();
        let mut hall_ids = Vec::new();
        let mut hall_text = None;
        if let Some(text) = self.read(&hall_md, "HALL.md") {
            for region in classify_hall(&text) {
                let slice = lines(&text, region.lines);
                let mut source = ContextSource::new(
                    region.class,
                    "HALL.md",
                    Scope::Hall,
                    region.owner,
                    Delivery::Always,
                    ObservabilityState::Known(Observability::Inferred),
                    slice.as_bytes(),
                );
                source.region = Some(region.lines);
                source.id = SourceId::new(
                    region.class,
                    &format!("HALL.md#L{}-{}", region.lines.start, region.lines.end),
                );
                hall_ids.push(source.id.clone());
                self.push(source, &hall_md, vec![(Part::Whole, slice)]);
            }
            let real = canon(&hall_md);
            self.visited.insert((Scope::Hall, real.clone()));
            let imports = instructions::imports_of(&text);
            self.follow("HALL.md", &Placement::hall(), &hall_md, &real, &imports, 0);
            self.trace_hall_imports(&real, &text);
            hall_text = Some(text);
        }
        // The provider aliases are copies of HALL.md (the whole of it, or its
        // policy blocks when ivar generated them): one source with
        // `derived_from`, so a double delivery stays visible.
        let mut seen = HashSet::new();
        for provider in Provider::ALL {
            let name = provider.instruction_file();
            if !seen.insert(name) {
                continue;
            }
            let alias = layout.instruction_alias(&provider);
            if let Some(text) = self.read(&alias, name) {
                let mut source = ContextSource::new(
                    SourceClass::Instruction,
                    name,
                    Scope::Hall,
                    Owner::Ivar,
                    Delivery::Always,
                    ObservabilityState::Known(Observability::Inferred),
                    text.as_bytes(),
                );
                if (hall_text.as_deref() == Some(text.as_str()) || root_file::is_generated(&text))
                    && let Some(first) = hall_ids.first()
                {
                    source = source.derived_from(first.clone());
                }
                self.push(source, &alias, vec![(Part::Whole, text)]);
            }
        }
        self.skills(
            &layout.hall_skills(),
            &root,
            "",
            &Scope::Hall,
            SourceClass::Skill,
            Owner::Project,
        );
        for rel in [".claude/settings.json", ".codex/hooks.json"] {
            let path = root.join(rel);
            if let Some(text) = self.read(&path, rel) {
                let source = ContextSource::new(
                    SourceClass::Injected,
                    rel,
                    Scope::Hall,
                    Owner::Ivar,
                    Delivery::Always,
                    ObservabilityState::Known(Observability::Inferred),
                    text.as_bytes(),
                );
                self.push(source, &path, vec![(Part::Whole, text)]);
            }
        }
    }

    fn repo(&mut self, name: &str, worktree: &Utf8Path) {
        let placement = Placement::repo(name);
        for file in ["AGENTS.md", "CLAUDE.md"] {
            let path = worktree.join(file);
            let shown = format!("{name}/{file}");
            if let Some(text) = self.read(&path, &shown) {
                self.instruction(&shown, &placement, &path, text, 0);
            }
        }
        self.repo_skills(name, worktree);
    }

    fn repo_skills(&mut self, name: &str, worktree: &Utf8Path) {
        let first = self.scan.items.len();
        for dir in SOURCE_DIRS {
            self.skills(
                &worktree.join(dir),
                worktree,
                &format!("{name}/"),
                &Scope::Repo(name.to_owned()),
                SourceClass::Skill,
                Owner::Project,
            );
        }
        self.mark_copies(first);
    }

    /// One skill is often installed in several providers' dirs, of which a
    /// harness reads its own: the later copies from `first` on are derived from
    /// the first one.
    fn mark_copies(&mut self, first: usize) {
        let mut canonical = HashMap::new();
        for item in self.scan.items.iter_mut().skip(first) {
            let skill = Utf8Path::new(&item.source.origin)
                .parent()
                .and_then(Utf8Path::file_name)
                .map(str::to_owned);
            let id = canonical
                .entry((skill, item.source.version.clone()))
                .or_insert_with(|| item.source.id.clone());
            if *id != item.source.id {
                item.source.derived_from = Some(id.clone());
            }
        }
    }

    fn user(&mut self, hall: &Utf8Path, home: &Utf8Path) {
        let placement = Placement::user();
        for rel in [".claude/CLAUDE.md", ".codex/AGENTS.md"] {
            let path = home.join(rel);
            if let Some(text) = self.read(&path, rel) {
                self.instruction(rel, &placement, &path, text, 0);
            }
        }
        self.user_skills(hall, home);
        self.settings_hooks(hall, home);
    }

    fn user_skills(&mut self, hall: &Utf8Path, home: &Utf8Path) {
        let first = self.scan.items.len();
        for rel in [".claude/skills", ".agents/skills", ".codex/skills"] {
            self.skills(
                &home.join(rel),
                home,
                "",
                &Scope::User,
                SourceClass::External,
                Owner::User,
            );
        }
        self.mark_copies(first);
        for (plugin, name) in self.plugin_roots(hall, home) {
            self.plugin_skills(&plugin, home, &name);
        }
    }

    fn skills(
        &mut self,
        dir: &Utf8Path,
        base: &Utf8Path,
        prefix: &str,
        scope: &Scope,
        class: SourceClass,
        owner: Owner,
    ) {
        if !matches!(fs::is_dir(dir), Ok(true)) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.exclude(&logical(base, dir), Why::Unreadable);
            return;
        };
        for entry in entries {
            if !matches!(fs::is_dir(&entry), Ok(true)) {
                continue;
            }
            let file = entry.join("SKILL.md");
            let shown = format!("{prefix}{}", logical(base, &file));
            self.skill_file(&file, &shown, scope, class, owner);
        }
    }

    /// A skill is two measurements: the catalog entry that is always loaded
    /// (the front matter) and the body that is loaded on use.
    fn skill_file(
        &mut self,
        path: &Utf8Path,
        shown: &str,
        scope: &Scope,
        class: SourceClass,
        owner: Owner,
    ) {
        if let Some(text) = self.read_skill(path, shown, scope) {
            self.record_skill(path, shown, scope, class, owner, &text);
        }
    }

    fn read_skill(&mut self, path: &Utf8Path, shown: &str, scope: &Scope) -> Option<String> {
        // Two skill dirs of one scope linked to one another hold one skill.
        let key = (scope.clone(), canon(path));
        if self.visited.contains(&key) {
            return None;
        }
        let text = self.read(path, shown)?;
        self.visited.insert(key);
        Some(text)
    }

    fn record_skill(
        &mut self,
        path: &Utf8Path,
        shown: &str,
        scope: &Scope,
        class: SourceClass,
        owner: Owner,
        text: &str,
    ) {
        let (catalog, body) = split_front_matter(text);
        let source = ContextSource::new(
            class,
            shown,
            scope.clone(),
            owner,
            Delivery::Always,
            if class == SourceClass::External {
                ObservabilityState::Unknown {
                    reason: "outside the hall: delivery depends on the harness".to_owned(),
                }
            } else {
                ObservabilityState::Known(Observability::Inferred)
            },
            text.as_bytes(),
        );
        self.push(
            source,
            path,
            vec![(Part::Catalog, catalog), (Part::Body, body)],
        );
    }
}

/// The text of the 1-based inclusive `range`, keeping line breaks.
fn lines(text: &str, range: LineRange) -> String {
    text.split_inclusive('\n')
        .skip(range.start.saturating_sub(1))
        .take(range.end.saturating_sub(range.start) + 1)
        .collect()
}

/// `---` front matter and the rest. With no front matter the whole text is the
/// body and the catalog is empty.
fn split_front_matter(text: &str) -> (String, String) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (String::new(), text.to_owned());
    };
    match rest.find("\n---") {
        Some(end) => {
            let close = end + "\n---".len();
            let after = rest[close..].strip_prefix('\n').unwrap_or(&rest[close..]);
            (
                text[..text.len() - after.len()].to_owned(),
                after.to_owned(),
            )
        }
        None => (String::new(), text.to_owned()),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/scan/plugins.rs"]
mod plugin_tests;
