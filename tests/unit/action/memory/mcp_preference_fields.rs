//! The two fields only a `preference` page takes.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{Value, json};

use super::page_tests::call_json;
use crate::action::memory::mcp::call;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

/// A hall whose `ivar.json` declares `api` and `web`.
fn hall() -> (tempfile::TempDir, Layout) {
    let (guard, root) = seeded_hall();
    let path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["repos"] = json!([
        {"name": "api", "url": "https://example.invalid/api", "default_branch": "main"},
        {"name": "web", "url": "https://example.invalid/web", "default_branch": "main"},
    ]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    (guard, Layout::at(root))
}

fn args(extra: Value) -> Value {
    let mut args = json!({"kind": "preference", "title": "Plan first", "visibility": "shared", "body": "Rule.\n"});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    args
}

fn read(layout: &Layout, path: &str) -> Value {
    call_json(layout, "memory_read_page", json!({"path": path}))
}

const PAGE: &str = "docs/memory/preference/plan-first.md";

#[test]
fn replacing_a_preference_preserves_a_socket_at_the_target() {
    let (_guard, layout) = hall();
    let path = layout.root().join(PAGE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Bind under a short name to fit the Unix socket path limit on macOS.
    let socket = layout.root().join("s");
    let _socket = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::fs::rename(socket, &path).unwrap();
    let error = call(
        &layout,
        "memory_write_page",
        &args(json!({"replace": true})),
    )
    .unwrap_err();
    assert!(error.contains("regular file"), "{error}");
    assert!(path.exists() && !path.is_file());
}

#[test]
fn the_fields_are_written_read_changed_and_removed() {
    let (_guard, layout) = hall();
    call(
        &layout,
        "memory_write_page",
        &args(json!({"repos": ["web", "api", "web"], "required": true})),
    )
    .unwrap();
    let page = read(&layout, PAGE);
    assert_eq!(page["repos"], json!(["web", "api"]));
    assert_eq!(page["required"], true);

    // A null changes nothing.
    call(
        &layout,
        "memory_patch_page",
        &json!({"path": PAGE, "repos": null, "required": null, "pinned": true}),
    )
    .unwrap();
    let page = read(&layout, PAGE);
    assert_eq!(page["repos"], json!(["web", "api"]));
    assert_eq!(page["required"], true);

    call(
        &layout,
        "memory_patch_page",
        &json!({"path": PAGE, "repos": ["api"]}),
    )
    .unwrap();
    assert_eq!(read(&layout, PAGE)["repos"], json!(["api"]));

    let error = call(
        &layout,
        "memory_patch_page",
        &json!({"path": PAGE, "repos": ["mobile"], "required": false}),
    )
    .unwrap_err();
    assert!(error.contains("`ivar.json` has no repo `mobile`; available: api, web"));
    let page = read(&layout, PAGE);
    assert_eq!(page["repos"], json!(["api"]));
    assert_eq!(page["required"], true);

    call(
        &layout,
        "memory_patch_page",
        &json!({"path": PAGE, "repos": [], "required": false}),
    )
    .unwrap();
    let source = std::fs::read_to_string(layout.root().join(PAGE)).unwrap();
    assert!(
        !source.contains("repos") && !source.contains("required"),
        "{source}"
    );
}

#[test]
fn what_the_fields_refuse_writes_nothing() {
    let (_guard, layout) = hall();
    for (extra, wanted) in [
        (
            json!({"repos": ["api", "mobile"]}),
            "`ivar.json` has no repo `mobile`; available: api, web",
        ),
        (
            json!({"repos": "api"}),
            "`repos` must be a list of repo names",
        ),
        (
            json!({"repos": [1]}),
            "`repos` must be a list of repo names",
        ),
        (
            json!({"required": "yes"}),
            "`required` must be true or false",
        ),
        (
            json!({"required": true, "visibility": "personal"}),
            "only a shared `preference` page can be required",
        ),
        (
            json!({"kind": "decision", "visibility": null, "repos": ["api"]}),
            "only a `preference` page takes `repos` and `required`",
        ),
    ] {
        let error = call(&layout, "memory_write_page", &args(extra.clone())).unwrap_err();
        assert!(error.contains(wanted), "{extra}: {error}");
    }
    assert!(!layout.root().join("docs/memory/preference").exists());
    assert!(!layout.root().join("docs/memory/decision").exists());
}

#[test]
fn patching_another_kind_keeps_a_field_it_does_not_know() {
    let (_guard, layout) = hall();
    let rel = "docs/memory/decision/pick.md";
    let path = layout.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "---\ntitle: Pick\nrepos: api\n---\nBody.\n").unwrap();

    call(
        &layout,
        "memory_patch_page",
        &json!({"path": rel, "pinned": true}),
    )
    .unwrap();

    let source = std::fs::read_to_string(&path).unwrap();
    assert!(source.contains("repos: api"), "{source}");
}
