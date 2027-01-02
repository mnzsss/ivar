use camino::Utf8Path;
use serde_json::{Value, json};

use super::page_args::{
    apply_metadata, apply_preference, body_arg, patched_fields, render, replace_once,
    set_preference_fields,
};
use super::page_number::numbered_matches;
use super::page_similarity::{overlap, words};
use super::page_slug::{kebab, validate_slug};
use super::{MemoryCaller, SIMILAR_TITLE_THRESHOLD, confine, to_text};
use crate::action::memory::events::{MemoryEventScope, report_memory_event};
use crate::action::memory::hall_sync::sync_hall_detached;
use crate::action::memory::page_file::{SESSION_PAGES_DIR, publish, render_meta};
use crate::action::memory::reindex;
use crate::action::memory::review::owns_page_locked;
use crate::domain::memory_page::next_page_number;
use crate::domain::memory_page::{DURABLE_ROOT, PERSONAL_ROOT, PageIssue, PageKind, PageMeta};
use crate::domain::observation::SourceEvent;
use crate::infra::{frontmatter, fs, hash};
use crate::store::layout::Layout;
use crate::store::memory::page_source::parse_page;

pub(super) fn write(
    layout: &Layout,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<String, String> {
    let kind_name = str_arg(args, "kind")?;
    let kind =
        PageKind::parse(kind_name).ok_or_else(|| format!("unknown page kind `{kind_name}`"))?;
    if !kind.is_durable() {
        return Err(
            "`session` pages are written by the consolidation, not by this tool".to_owned(),
        );
    }
    let title = str_arg(args, "title")?;
    let slug = write_slug(args, title, kind)?;
    let replace = args
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if replace && kind == PageKind::Update && caller.feature.is_none() {
        return Err(refuse_update("replaced"));
    }
    let personal = personal_visibility(args, kind)?;
    let (root, dir) = if personal {
        (PERSONAL_ROOT, layout.memory_local_dir().join(kind.as_str()))
    } else {
        (DURABLE_ROOT, layout.page_dir(kind))
    };
    confine::refuse_symlinks(layout.root(), &dir)?;

    let lock = fs::lock_exclusive(&layout.memory_lock()).map_err(|error| error.to_string())?;
    let file = if !kind.numbered() {
        format!("{slug}.md")
    } else if replace {
        replaced_file(layout, caller, kind, &dir, &slug)?
    } else {
        format!("{:03}-{slug}.md", next_page_number(&file_names(&dir)))
    };
    let rel = format!("{root}{}/{file}", kind.as_str());
    let target = confine::resolve_durable(layout, &rel)?;
    let similar = similar_titles(
        &dir,
        root,
        target.kind,
        title,
        replace.then_some(rel.as_str()),
    );
    let mut meta = PageMeta::default();
    apply_preference(layout, &mut meta, args, kind, personal)?;
    let content = render(title, meta, args, &body_arg(args))?;
    parse_page(&rel, &content).map_err(|issues| {
        let messages: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
        format!("the page would be invalid: {}", messages.join("; "))
    })?;
    let changed = kind == PageKind::Preference
        && (!replace
            || match std::fs::symlink_metadata(&target.path) {
                Ok(meta) if !meta.is_file() => {
                    return Err(format!("cannot replace `{rel}`: expected a regular file"));
                }
                Ok(meta) if meta.len() != content.len() as u64 => true,
                Ok(_) => crate::store::memory::page_source::read_shared_bytes(layout.root(), &rel)
                    .is_some_and(|previous| previous != content.as_bytes()),
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            });
    publish(&target.path, &rel, &content, replace)?;
    drop(lock);
    page_written(layout, caller, &rel, kind, "written", &hash::text(&content));
    sync_unattended(layout, caller, personal);

    let indexed = reindex::refresh(layout).is_ok();
    let mut result = json!({
        "path": rel,
        "hash": hash::text(&content),
        "indexed": indexed,
        "similar": similar,
    });
    if kind == PageKind::Preference
        && let Some(fields) = result.as_object_mut()
    {
        fields.insert("changed".to_owned(), json!(changed));
    }
    to_text(&result)
}

pub(super) fn patch(
    layout: &Layout,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<String, String> {
    let rel = str_arg(args, "path")?;
    if rel.starts_with(SESSION_PAGES_DIR) {
        return patch_session(layout, rel, args);
    }
    let target = confine::resolve_durable(layout, rel)?;
    if target.kind == PageKind::Update {
        return Err(refuse_update("patched"));
    }
    let old = args.get("old").and_then(Value::as_str);
    if old.is_none() && args.get("new").is_some() {
        return Err("`new` needs `old`: pass both to replace a piece of the body".to_owned());
    }
    let lock = fs::lock_exclusive(&layout.memory_lock()).map_err(|error| error.to_string())?;
    let source = std::fs::read_to_string(&target.path)
        .map_err(|error| format!("could not read `{rel}`: {error}"))?;
    let page = parse_page(rel, &source).map_err(|issues| invalid(rel, &issues))?;

    let mut body = page.body.clone();
    if let Some(old) = old {
        let new = args.get("new").and_then(Value::as_str).unwrap_or("");
        body = replace_once(&body, old, new)?;
    }
    // Null leaves relations and preference fields alone, but clears expiry.
    let metadata_changed = ["tags", "pinned", "expires_at"]
        .iter()
        .any(|key| args.get(key).is_some())
        || ["relations", "repos", "required"]
            .iter()
            .any(|key| args.get(key).is_some_and(|value| !value.is_null()));
    let head = if metadata_changed {
        let mut meta = page.meta.clone();
        apply_metadata(&mut meta, args)?;
        apply_preference(layout, &mut meta, args, target.kind, target.personal)?;
        let mut fields = patched_fields(&source, &meta)?;
        if target.kind == PageKind::Preference {
            set_preference_fields(&mut fields, &meta);
        }
        let rewritten = frontmatter::replace(&source, &fields)
            .map_err(|error| format!("could not rewrite the frontmatter of `{rel}`: {error}"))?;
        rewritten
            .strip_suffix(&page.body)
            .map(str::to_owned)
            .ok_or_else(|| format!("`{rel}` could not be split into frontmatter and body"))?
    } else {
        source
            .len()
            .checked_sub(page.body.len())
            .and_then(|end| source.get(..end))
            .map(str::to_owned)
            .ok_or_else(|| format!("`{rel}` could not be split into frontmatter and body"))?
    };
    let content = format!("{head}{body}");
    parse_page(rel, &content).map_err(|issues| invalid(rel, &issues))?;
    publish(&target.path, rel, &content, true)?;
    drop(lock);
    page_written(
        layout,
        caller,
        rel,
        target.kind,
        "patched",
        &hash::text(&content),
    );
    sync_unattended(layout, caller, target.personal);

    let indexed = reindex::refresh(layout).is_ok();
    let mut result = json!({ "path": rel, "hash": hash::text(&content), "indexed": indexed });
    if target.kind == PageKind::Preference
        && let Some(fields) = result.as_object_mut()
    {
        fields.insert("changed".to_owned(), json!(source != content));
    }
    to_text(&result)
}

fn patch_session(layout: &Layout, rel: &str, args: &Value) -> Result<String, String> {
    let path = confine::resolve_session(layout, rel)?;
    if ["old", "new", "tags", "relations", "repos", "required"]
        .iter()
        .any(|key| args.get(key).is_some())
    {
        return Err(
            "a `session` page takes only `pinned` and `expires_at`; the consolidation owns its body"
                .to_owned(),
        );
    }
    let lock = fs::lock_exclusive(&layout.memory_lock()).map_err(|error| error.to_string())?;
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read `{rel}`: {error}"))?;
    let page = parse_page(rel, &source).map_err(|issues| invalid(rel, &issues))?;
    let mut meta = PageMeta {
        pinned: page.meta.pinned,
        expires_at: page.meta.expires_at.clone(),
        ..PageMeta::default()
    };
    apply_metadata(&mut meta, args)?;
    let content = render_meta(Some(&page.title), &meta, &page.body);
    parse_page(rel, &content).map_err(|issues| invalid(rel, &issues))?;
    let aged_since = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("could not read `{rel}`: {error}"))?;
    publish(&path, rel, &content, true)?;
    // The sweep ages a page without a marker by its mtime; a patch must not restart it.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(aged_since))
        .map_err(|error| format!("could not keep the mtime of `{rel}`: {error}"))?;
    drop(lock);

    let indexed = reindex::refresh(layout).is_ok();
    to_text(&json!({ "path": rel, "hash": hash::text(&content), "indexed": indexed }))
}

pub(super) fn delete(
    layout: &Layout,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<String, String> {
    let rel = str_arg(args, "path")?;
    let target = confine::resolve_durable(layout, rel)?;
    if target.kind == PageKind::Update {
        return Err(refuse_update("deleted"));
    }
    let lock = fs::lock_exclusive(&layout.memory_lock()).map_err(|error| error.to_string())?;
    std::fs::remove_file(&target.path)
        .map_err(|error| format!("could not delete `{rel}`: {error}"))?;
    drop(lock);
    page_written(layout, caller, rel, target.kind, "deleted", "");
    sync_unattended(layout, caller, target.personal);
    let indexed = reindex::refresh(layout).is_ok();
    to_text(&json!({ "path": rel, "indexed": indexed }))
}

fn page_written(
    layout: &Layout,
    caller: &MemoryCaller,
    rel: &str,
    kind: PageKind,
    action: &str,
    sha256: &str,
) {
    report_memory_event(
        layout,
        &MemoryEventScope::from(caller),
        SourceEvent::MemoryPageWritten,
        &json!({"path": rel, "kind": kind.as_str(), "action": action, "sha256": sha256}),
    );
}

/// The preference path targeted by this write, if its naming arguments are valid.
pub(crate) fn written_preference_path(args: &Value) -> Option<String> {
    let kind = PageKind::parse(args.get("kind")?.as_str()?)?;
    if kind != PageKind::Preference {
        return None;
    }
    let title = str_arg(args, "title").ok()?;
    let slug = write_slug(args, title, kind).ok()?;
    let root = if personal_visibility(args, kind).ok()? {
        PERSONAL_ROOT
    } else {
        DURABLE_ROOT
    };
    Some(format!("{root}preference/{slug}.md"))
}

fn write_slug(args: &Value, title: &str, kind: PageKind) -> Result<String, String> {
    let slug = args
        .get("slug")
        .and_then(Value::as_str)
        .map_or_else(|| kebab(title), str::to_owned);
    validate_slug(&slug, kind)?;
    Ok(slug)
}

/// Whether `memory_write_page` files the page in `.ivar/memory-local/`:
/// `visibility` is `personal` or `shared`, and only a `preference` may be
/// personal (the default). Every other kind is shared.
fn personal_visibility(args: &Value, kind: PageKind) -> Result<bool, String> {
    let personal = match args.get("visibility") {
        None | Some(Value::Null) => kind == PageKind::Preference,
        Some(Value::String(value)) if value == "personal" => true,
        Some(Value::String(value)) if value == "shared" => false,
        Some(_) => return Err("`visibility` must be `personal` or `shared`".to_owned()),
    };
    if personal && kind != PageKind::Preference {
        return Err("only a `preference` page can be personal; omit `visibility`".to_owned());
    }
    Ok(personal)
}

/// A shared page changed by a caller with no `ivar` session has no session end
/// to commit it: start `ivar hall sync` in the background. A personal page is
/// never committed, and a session's own end syncs its pages.
fn sync_unattended(layout: &Layout, caller: &MemoryCaller, personal: bool) {
    if !personal && caller.session.is_none() {
        sync_hall_detached(layout);
    }
}

fn refuse_update(action: &str) -> String {
    format!("`update` pages belong to the delivery record and cannot be {action}")
}

/// The file `replace: true` overwrites in a numbered kind: the page of the
/// same slug, whatever its number, else the next number. An `update` is
/// replaceable only while it is the one the caller's feature wrote and that
/// feature has not been delivered. The caller holds `memory.lock`.
fn replaced_file(
    layout: &Layout,
    caller: &MemoryCaller,
    kind: PageKind,
    dir: &Utf8Path,
    slug: &str,
) -> Result<String, String> {
    let names = file_names(dir);
    let mut matches = numbered_matches(&names, slug);
    if kind != PageKind::Update {
        return Ok(matches
            .pop()
            .unwrap_or_else(|| format!("{:03}-{slug}.md", next_page_number(&names))));
    }
    let feature = caller
        .feature
        .as_ref()
        .ok_or_else(|| refuse_update("replaced"))?;
    for file in matches {
        let rel = format!("docs/memory/{}/{file}", kind.as_str());
        let standing = owns_page_locked(layout, feature, &rel)?;
        if standing.owned {
            return if standing.delivered {
                Err(refuse_update("replaced after its feature was delivered"))
            } else {
                Ok(file)
            };
        }
    }
    Err(refuse_update(
        "replaced unless the current feature wrote it and has not been delivered",
    ))
}

fn invalid(rel: &str, issues: &[PageIssue]) -> String {
    let messages: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
    format!("`{rel}` is not a valid page: {}", messages.join("; "))
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{key}` is required"))
}

fn similar_titles(
    dir: &Utf8Path,
    root: &str,
    kind: PageKind,
    title: &str,
    skip: Option<&str>,
) -> Vec<Value> {
    let wanted = words(title);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".md") {
                return None;
            }
            let rel = format!("{root}{}/{name}", kind.as_str());
            if skip == Some(rel.as_str()) {
                return None;
            }
            let page = parse_page(&rel, &std::fs::read_to_string(entry.path()).ok()?).ok()?;
            (overlap(&wanted, &words(&page.title)) >= SIMILAR_TITLE_THRESHOLD)
                .then(|| json!({ "path": rel, "title": page.title }))
        })
        .collect()
}

/// The names of the entries of `dir`; none when it cannot be read.
fn file_names(dir: &Utf8Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_session_pages.rs"]
mod session_tests;
