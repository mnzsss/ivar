//! The filesystem walk behind `ivar context inspect`.
//!
//! Closed roots only: a path is read when its canonical form lies inside an
//! allowed root, so a symlink or `..` that leaves the roots is an exclusion,
//! never a read. A file over [`MAX_FILE_BYTES`] is listed but not tokenized.
//! Nothing here fails the walk: what cannot be read is reported and the rest
//! is still returned.

use std::collections::{HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::session::repo_skills::SOURCE_DIRS;
use crate::domain::context::policy::LineRange;
use crate::domain::context::{
    ContextSource, Delivery, Observability, ObservabilityState, Owner, Part, Scope, SourceClass,
    SourceId, classify_hall,
};
use crate::domain::provider::Provider;
use crate::infra::fs;
use crate::store::layout::Layout;

mod plugins;

/// Files above this size are never tokenized.
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// How many `@import` levels are followed.
pub(super) const MAX_IMPORT_DEPTH: usize = 4;
/// How deep the plugin tree is searched for skills.
const MAX_PLUGIN_DEPTH: usize = 6;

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
    visited: HashSet<Utf8PathBuf>,
    /// The instruction files whose imports are being followed.
    importing: Vec<Utf8PathBuf>,
}

/// Walk every root the hall's sessions draw context from.
pub(super) fn walk(
    layout: &Layout,
    repos: &[(String, Utf8PathBuf)],
    home: Option<&Utf8Path>,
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
        importing: Vec::new(),
    };
    w.hall(layout);
    for (name, worktree) in repos {
        w.repo(name, worktree);
    }
    w.parents(layout.root());
    if let Some(home) = home {
        w.user(layout.root(), home);
    }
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
            hall_text = Some(text);
        }
        // The provider aliases are copies of HALL.md: one source with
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
                if hall_text.as_deref() == Some(text.as_str())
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
        for provider in Provider::ALL {
            let path = layout.mcp_config(&provider);
            let shown = logical(&root, &path);
            if let Some(text) = self.read(&path, &shown) {
                let source = ContextSource::new(
                    SourceClass::ToolSchema,
                    &shown,
                    Scope::Hall,
                    Owner::Ivar,
                    Delivery::Always,
                    ObservabilityState::Unknown {
                        reason: "static inventory: MCP servers are not started".to_owned(),
                    },
                    text.as_bytes(),
                );
                self.push(source, &path, vec![(Part::Whole, text)]);
            }
        }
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
        for file in ["AGENTS.md", "CLAUDE.md"] {
            let path = worktree.join(file);
            let shown = format!("{name}/{file}");
            if let Some(text) = self.read(&path, &shown) {
                self.instruction(
                    &shown,
                    &Scope::Repo(name.to_owned()),
                    Owner::Project,
                    &path,
                    text,
                    0,
                );
            }
        }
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

    /// An instruction file, then the files it `@import`s, up to
    /// [`MAX_IMPORT_DEPTH`] levels.
    fn instruction(
        &mut self,
        origin: &str,
        scope: &Scope,
        owner: Owner,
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
        if !self.visited.insert(real.clone()) {
            return;
        }
        let imports: Vec<String> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix('@'))
            .filter(|p| !p.is_empty() && !p.contains(char::is_whitespace))
            .map(str::to_owned)
            .collect();
        let source = ContextSource::new(
            SourceClass::Instruction,
            origin,
            scope.clone(),
            owner,
            Delivery::Always,
            ObservabilityState::Known(Observability::Inferred),
            text.as_bytes(),
        );
        self.push(source, path, vec![(Part::Whole, text)]);
        let dir = path.parent().map(Utf8Path::to_owned).unwrap_or_default();
        self.importing.push(real);
        for import in imports {
            let target = dir.join(&import);
            // An id never carries an absolute path.
            let named = match Utf8Path::new(&import) {
                p if p.is_absolute() => p.file_name().unwrap_or_default(),
                p => p.as_str(),
            };
            let shown = format!("{origin}@{named}");
            if depth + 1 > MAX_IMPORT_DEPTH {
                self.exclude(&shown, Why::ImportDepth);
                continue;
            }
            if let Some(t) = self.read(&target, &shown) {
                self.instruction(&shown, scope, owner, &target, t, depth + 1);
            } else if matches!(fs::exists(&target), Ok(false)) {
                self.scan.broken_imports.push(BrokenImport {
                    origin: origin.to_owned(),
                    target: named.to_owned(),
                });
            }
        }
        self.importing.pop();
    }

    /// Instruction files in the directories above the hall: they are loaded by
    /// the harness, but are not the hall's.
    fn parents(&mut self, hall: &Utf8Path) {
        let mut dir = hall.parent();
        let mut up = String::new();
        while let Some(d) = dir {
            up.push_str("../");
            for file in ["AGENTS.md", "CLAUDE.md"] {
                let path = d.join(file);
                // Relative to the hall: an id never carries an absolute path.
                let shown = format!("{up}{file}");
                let in_place = canon(d).join(file);
                if let Some(text) = self.read_allowing(&path, &shown, Some(&in_place)) {
                    let source = ContextSource::new(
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
                    self.push(source, &path, vec![(Part::Whole, text)]);
                }
            }
            dir = d.parent();
        }
    }

    fn user(&mut self, hall: &Utf8Path, home: &Utf8Path) {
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
        for plugin in self.plugin_roots(hall, home) {
            let mut found = Vec::new();
            self.find_skills(&plugin, 0, &mut found);
            for path in found {
                let shown = format!("~/{}", logical(home, &path));
                self.skill_file(
                    &path,
                    &shown,
                    &Scope::User,
                    SourceClass::External,
                    Owner::Vendor,
                );
            }
        }
    }

    fn find_skills(&mut self, dir: &Utf8Path, depth: usize, found: &mut Vec<Utf8PathBuf>) {
        if depth > MAX_PLUGIN_DEPTH || !matches!(fs::is_dir(dir), Ok(true)) {
            return;
        }
        let real = canon(dir);
        if !self.roots.iter().any(|r| real.starts_with(r)) {
            self.exclude(dir.as_str(), Why::OutsideRoots);
            return;
        }
        if !self.visited.insert(real) {
            self.exclude(dir.as_str(), Why::Cycle);
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.exclude(dir.as_str(), Why::Unreadable);
            return;
        };
        for entry in entries {
            if entry.file_name() == Some("SKILL.md") {
                found.push(entry);
            } else {
                self.find_skills(&entry, depth + 1, found);
            }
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
        // Two skill dirs linked to one another hold one skill.
        let real = canon(path);
        if self.visited.contains(&real) {
            return;
        }
        let Some(text) = self.read(path, shown) else {
            return;
        };
        self.visited.insert(real);
        let (catalog, body) = split_front_matter(&text);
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
