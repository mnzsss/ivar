#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::git::{Git, IncomingFile, IncomingFilter, System, Upstream};
use crate::test_support::{empty_repo, git as sh, utf8_temp_dir};

const MAX_BLOB_BYTES: u64 = 1024;
const DIR: &str = "docs/memory/preference";

struct Fixture {
    _guard: tempfile::TempDir,
    hall: Utf8PathBuf,
    other: Utf8PathBuf,
    objects: Utf8PathBuf,
}

fn fixture() -> Fixture {
    let (guard, dir) = utf8_temp_dir();
    let remote = dir.join("remote.git");
    sh(
        &dir,
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );
    let hall = empty_repo(&dir.join("hall"), "main");
    // Setup commits can leave a transient objects/maintenance.lock. Run their
    // maintenance in the foreground so it finishes before the snapshot.
    sh(&hall, &["config", "maintenance.autoDetach", "false"]);
    write(&hall, "a.md", "A\n");
    write(&hall, "b.md", "B\n");
    commit(&hall, "pages");
    sh(&hall, &["remote", "add", "origin", remote.as_str()]);
    sh(&hall, &["push", "-u", "origin", "main"]);
    let other = dir.join("other");
    sh(&dir, &["clone", "-q", remote.as_str(), other.as_str()]);
    Fixture {
        _guard: guard,
        objects: dir.join("state/objects"),
        hall,
        other,
    }
}

fn write(repo: &Utf8Path, name: &str, content: &str) {
    let path = repo.join(DIR).join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn commit(repo: &Utf8Path, message: &str) {
    sh(repo, &["add", "-A"]);
    sh(repo, &["commit", "-qm", message]);
}

fn incoming(f: &Fixture) -> Vec<IncomingFile> {
    let mut files = Vec::new();
    System
        .visit_incoming_files(
            &f.hall,
            &Upstream {
                remote: "origin".to_owned(),
                branch_ref: "refs/heads/main".to_owned(),
                name: "origin/main".to_owned(),
            },
            &f.objects,
            &System.head_commit(&f.hall).unwrap(),
            &IncomingFilter {
                under: Utf8Path::new(DIR),
                accepts: |path| {
                    path.strip_prefix("docs/memory/preference/")
                        .is_some_and(|name| name.ends_with(".md") && !name.contains('/'))
                },
                max_blob_bytes: MAX_BLOB_BYTES,
            },
            &mut |file| files.push(file),
        )
        .unwrap();
    files
}

fn files(dir: &Utf8Path) -> BTreeMap<Utf8PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in dir.read_dir_utf8().unwrap() {
        let path = entry.unwrap().into_path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let bytes = std::fs::read(&path)
                .map_err(|error| format!("cannot snapshot {path}: {error}"))
                .unwrap();
            found.insert(path, bytes);
        }
    }
    found
}

#[test]
fn remote_changes_are_read_without_touching_the_repository() {
    let f = fixture();
    write(&f.other, "a.md", "A two\n");
    std::fs::remove_file(f.other.join(DIR).join("b.md")).unwrap();
    write(&f.other, "c.md", "C\n");
    write(&f.other, "notes.txt", "not a page");
    write(&f.other, "nested/page.md", "not a preference path");
    write(
        &f.other,
        "oversized.md",
        &"x".repeat(usize::try_from(MAX_BLOB_BYTES).unwrap() + 1),
    );
    std::fs::write(f.other.join("elsewhere.txt"), "not a page").unwrap();
    commit(&f.other, "remote work");
    sh(&f.other, &["push", "-q", "origin", "main"]);
    // Local work the remote does not have must not show as a change.
    write(&f.hall, "mine.md", "Mine\n");
    commit(&f.hall, "local work");
    let before = files(&f.hall);
    let file = |name: &str, content: Option<&str>| IncomingFile {
        path: Utf8Path::new(DIR).join(name),
        content: content.map(|text| text.as_bytes().to_vec()),
    };
    assert_eq!(
        incoming(&f),
        [
            file("a.md", Some("A two\n")),
            file("b.md", None),
            file("c.md", Some("C\n")),
        ]
    );
    let marker = f.objects.join("keep");
    std::fs::write(&marker, "").unwrap();
    assert_eq!(incoming(&f).len(), 3);
    assert!(
        marker.is_file(),
        "the same tip should reuse its object cache"
    );
    assert_eq!(
        files(&f.hall),
        before,
        "the hall and its .git stay as they were"
    );
}

#[test]
fn a_remote_with_nothing_new_downloads_nothing() {
    let f = fixture();
    assert_eq!(incoming(&f), []);
    assert!(!f.objects.exists());
}

#[test]
fn a_configured_bundle_does_not_write_extra_refs() {
    let f = fixture();
    write(&f.other, "a.md", "A two\n");
    commit(&f.other, "remote work");
    sh(&f.other, &["push", "-q", "origin", "main"]);

    let bundle = f.other.join("main.bundle");
    sh(&f.other, &["bundle", "create", bundle.as_str(), "main"]);
    sh(&f.hall, &["config", "fetch.bundleURI", bundle.as_str()]);
    let before = files(&f.hall);

    assert_eq!(incoming(&f).len(), 1);
    assert_eq!(files(&f.hall), before);
}
