pub mod links;

use serde::Deserialize;

pub(crate) const MAX_SHARED_PAGE_BYTES: u64 = 1024 * 1024;

pub const DURABLE_ROOT: &str = "docs/memory/";
pub const EPHEMERAL_ROOT: &str = ".ivar/memory/";
/// Where personal pages live: gitignored by the hall's `.ivar/*`, never committed.
/// Only the `preference` kind may be personal.
pub const PERSONAL_ROOT: &str = ".ivar/memory-local/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    Product,
    Update,
    Decision,
    Gotcha,
    Procedure,
    Concept,
    Preference,
    Session,
}

impl PageKind {
    pub const ALL: [Self; 8] = [
        Self::Product,
        Self::Update,
        Self::Decision,
        Self::Gotcha,
        Self::Procedure,
        Self::Concept,
        Self::Preference,
        Self::Session,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Product => "product",
            Self::Update => "update",
            Self::Decision => "decision",
            Self::Gotcha => "gotcha",
            Self::Procedure => "procedure",
            Self::Concept => "concept",
            Self::Preference => "preference",
            Self::Session => "session",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "product" => Some(Self::Product),
            "update" => Some(Self::Update),
            "decision" => Some(Self::Decision),
            "gotcha" => Some(Self::Gotcha),
            "procedure" => Some(Self::Procedure),
            "concept" => Some(Self::Concept),
            "preference" => Some(Self::Preference),
            "session" => Some(Self::Session),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_durable(self) -> bool {
        !matches!(self, Self::Session)
    }

    #[must_use]
    pub const fn numbered(self) -> bool {
        matches!(self, Self::Product | Self::Update)
    }

    #[must_use]
    pub const fn tier(self) -> Tier {
        match self {
            Self::Product | Self::Decision | Self::Concept | Self::Preference => Tier::Semantic,
            Self::Gotcha | Self::Procedure => Tier::Procedural,
            Self::Update | Self::Session => Tier::Episodic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Semantic,
    Procedural,
    Episodic,
    Working,
}

impl Tier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
            Self::Episodic => "episodic",
            Self::Working => "working",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "semantic" => Some(Self::Semantic),
            "procedural" => Some(Self::Procedural),
            "episodic" => Some(Self::Episodic),
            "working" => Some(Self::Working),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Relation {
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
}

/// Whether `rel` lies where `preference` pages live, shared or personal.
#[must_use]
pub fn is_preference_path(rel: &str) -> bool {
    [DURABLE_ROOT, PERSONAL_ROOT].iter().any(|root| {
        rel.strip_prefix(root)
            .and_then(|rest| rest.strip_prefix("preference/"))
            .is_some_and(|file| !file.contains('/') && file.ends_with(".md"))
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PageMeta {
    pub title: Option<String>,
    pub kind: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub relations: Vec<Relation>,
    pub expires_at: Option<String>,
    /// The hall repos a `preference` applies to. Empty means every repo.
    /// Parsed separately so these keys stay unknown on other page kinds.
    #[serde(skip)]
    pub repos: Vec<String>,
    /// Whether a shared `preference` beats a personal one.
    #[serde(skip)]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub path: String,
    pub kind: PageKind,
    pub slug: String,
    pub title: String,
    pub meta: PageMeta,
    pub body: String,
    pub unknown_fields: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageIssueCode {
    KindUnknown,
    KindMismatch,
    FrontmatterInvalid,
    ExpiresAtInvalid,
    Misplaced,
    FieldUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageIssue {
    pub code: PageIssueCode,
    pub message: String,
}

impl PageIssue {
    #[must_use]
    pub const fn is_error(&self) -> bool {
        !matches!(self.code, PageIssueCode::FieldUnknown)
    }
}

#[derive(Debug, Clone)]
pub struct ParsedFrontmatter {
    pub meta: PageMeta,
    pub unknown_fields: Vec<String>,
}

impl Page {
    #[must_use]
    pub fn warnings(&self) -> Vec<PageIssue> {
        self.unknown_fields
            .iter()
            .map(|key| PageIssue {
                code: PageIssueCode::FieldUnknown,
                message: format!("unknown frontmatter field `{key}`"),
            })
            .collect()
    }
}

fn issue(code: PageIssueCode, message: impl Into<String>) -> PageIssue {
    PageIssue {
        code,
        message: message.into(),
    }
}

#[must_use]
pub fn is_kebab(slug: &str) -> bool {
    !slug.is_empty()
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The number of a name that starts `NNN-`, three digits or more, and what
/// follows the dash.
#[must_use]
pub fn number_prefix(name: &str) -> Option<(u32, &str)> {
    let (digits, rest) = name.split_once('-')?;
    if digits.len() < 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, rest))
}

/// One past the highest `NNN-` prefix among `names`, whatever their
/// extension; 1 when there is none.
#[must_use]
pub fn next_page_number(names: &[String]) -> u32 {
    names
        .iter()
        .filter_map(|name| number_prefix(name))
        .map(|(number, _)| number)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

#[must_use]
pub fn has_number_prefix(slug: &str) -> bool {
    number_prefix(slug).is_some_and(|(_, rest)| !rest.is_empty())
}

fn locate(rel_path: &str) -> Result<(PageKind, String), PageIssue> {
    let (root, rest, durable_root) = if let Some(rest) = rel_path.strip_prefix(DURABLE_ROOT) {
        (DURABLE_ROOT, rest, true)
    } else if let Some(rest) = rel_path.strip_prefix(EPHEMERAL_ROOT) {
        (EPHEMERAL_ROOT, rest, false)
    } else if let Some(rest) = rel_path.strip_prefix(PERSONAL_ROOT) {
        (PERSONAL_ROOT, rest, true)
    } else {
        return Err(issue(
            PageIssueCode::Misplaced,
            format!(
                "`{rel_path}` is outside `docs/memory/`, `.ivar/memory/` and `.ivar/memory-local/`"
            ),
        ));
    };
    let (dir, file) = rest.split_once('/').ok_or_else(|| {
        issue(
            PageIssueCode::Misplaced,
            format!("`{rel_path}` has no kind directory"),
        )
    })?;
    let kind = PageKind::parse(dir)
        .filter(|kind| kind.is_durable() == durable_root)
        .filter(|kind| root != PERSONAL_ROOT || *kind == PageKind::Preference)
        .ok_or_else(|| {
            issue(
                PageIssueCode::KindUnknown,
                format!("`{root}{dir}` is not a page kind of this root"),
            )
        })?;
    if file.contains('/') {
        return Err(issue(
            PageIssueCode::Misplaced,
            format!("`{rel_path}` is nested; pages are flat"),
        ));
    }
    let Some(slug) = file.strip_suffix(".md") else {
        return Err(issue(
            PageIssueCode::Misplaced,
            format!("`{rel_path}` must end in `.md`"),
        ));
    };
    if !is_kebab(slug) || (kind.numbered() && !has_number_prefix(slug)) {
        return Err(issue(
            PageIssueCode::Misplaced,
            format!(
                "`{rel_path}` needs a kebab-case slug{}",
                if kind.numbered() {
                    " with an `NNN-` prefix"
                } else {
                    ""
                }
            ),
        ));
    }
    Ok((kind, slug.to_owned()))
}

fn kind_mismatch(meta: &PageMeta, kind: PageKind) -> Option<PageIssue> {
    let declared = meta.kind.as_deref()?;
    (declared != kind.as_str()).then(|| {
        issue(
            PageIssueCode::KindMismatch,
            format!(
                "`kind: {declared}` differs from the directory `{}`",
                kind.as_str()
            ),
        )
    })
}

fn is_valid_rfc3339_utc(s: &str) -> bool {
    const SHAPE: &[u8] = b"dddd-dd-ddTdd:dd:ddZ";
    let shaped = s.len() == SHAPE.len()
        && s.bytes().zip(SHAPE).all(|(byte, &shape)| {
            if shape == b'd' {
                byte.is_ascii_digit()
            } else {
                byte == shape
            }
        });
    let field = |range: std::ops::Range<usize>| s.get(range)?.parse::<u8>().ok();
    shaped
        && matches!(field(5..7), Some(1..=12))
        && matches!(field(8..10), Some(1..=31))
        && matches!(field(11..13), Some(0..=23))
        && matches!(field(14..16), Some(0..=59))
        && matches!(field(17..19), Some(0..=60))
}

fn validate_expires_at(meta: &PageMeta) -> Option<PageIssue> {
    let expires = meta.expires_at.as_deref()?;
    (!is_valid_rfc3339_utc(expires)).then(|| {
        issue(
            PageIssueCode::ExpiresAtInvalid,
            format!("`expires_at: {expires}` is not a valid UTC RFC 3339 timestamp (YYYY-MM-DDTHH:MM:SSZ)"),
        )
    })
}

fn extract_h1(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let rest = line.trim().strip_prefix('#')?;
        let heading = rest.trim();
        (!rest.starts_with('#') && !heading.is_empty()).then(|| heading.to_owned())
    })
}

/// # Errors
///
/// Returns every issue found in the path, the frontmatter and its `expires_at`.
pub fn build_page(
    rel_path: &str,
    front: Result<ParsedFrontmatter, String>,
    body: &str,
) -> Result<Page, Vec<PageIssue>> {
    let mut issues = Vec::new();

    let located = match locate(rel_path) {
        Ok(loc) => Some(loc),
        Err(err) => {
            issues.push(err);
            None
        }
    };

    let parsed_front = match front {
        Ok(pf) => Some(pf),
        Err(err) => {
            issues.push(issue(PageIssueCode::FrontmatterInvalid, err));
            None
        }
    };

    if let (Some((kind, _)), Some(pf)) = (&located, &parsed_front)
        && let Some(mismatch) = kind_mismatch(&pf.meta, *kind)
    {
        issues.push(mismatch);
    }

    if let Some(pf) = &parsed_front
        && let Some(err) = validate_expires_at(&pf.meta)
    {
        issues.push(err);
    }

    let (
        Some((kind, slug)),
        Some(ParsedFrontmatter {
            meta,
            unknown_fields,
        }),
    ) = (located, parsed_front)
    else {
        return Err(issues);
    };
    if !issues.is_empty() {
        return Err(issues);
    }

    let title = meta
        .title
        .as_ref()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| extract_h1(body))
        .unwrap_or_else(|| slug.clone());

    Ok(Page {
        path: rel_path.to_owned(),
        kind,
        slug,
        title,
        meta,
        body: body.to_owned(),
        unknown_fields,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/domain/memory_page.rs"]
mod tests;
