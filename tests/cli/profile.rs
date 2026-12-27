#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};

use camino::Utf8Path;
use git2::{Repository, Signature};
use ivar::store::harness_profile::{ProfileAsset, read_revision};
use serde_json::{Value, json};

use super::skill_global::Machine;

struct Fixture {
    machine: Machine,
    repo: Repository,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let machine = Machine::new();
        let path = machine.home.join(".ivar/global/repo");
        fs::create_dir_all(&path).unwrap();
        let repo = Repository::init(&path).unwrap();
        repo.remote("origin", "private.git").unwrap();
        let fixture = Self {
            machine,
            repo,
            path,
        };
        fixture.save(&[]);
        fixture
    }

    fn write(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn native(&self, path: &str, bytes: impl AsRef<[u8]>) {
        Self::write(&self.machine.home, path, bytes);
    }

    fn tracked(&self, path: &str, bytes: impl AsRef<[u8]>) {
        Self::write(&self.path, path, bytes);
    }

    fn save(&self, paths: &[&str]) {
        let mut index = self.repo.index().unwrap();
        index.read(true).unwrap();
        for path in paths {
            index.add_path(Path::new(path)).unwrap();
        }
        index.write().unwrap();
        let tree = self.repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sign = Signature::now("Ivar fixture", "fixture@example.org").unwrap();
        let parent = self
            .repo
            .head()
            .ok()
            .map(|head| head.peel_to_commit().unwrap());
        let parents: Vec<_> = parent.iter().collect();
        self.repo
            .commit(Some("HEAD"), &sign, &sign, "test fixture", &tree, &parents)
            .unwrap();
    }

    fn head(&self) -> String {
        self.repo.head().unwrap().target().unwrap().to_string()
    }

    fn import(&self, args: &[&str], code: i32) -> Value {
        let mut command = self.machine.ivar(&["profile", "import", "--json"]);
        let result = command
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .args(args)
            .assert()
            .code(code);
        serde_json::from_slice(&result.get_output().stdout).unwrap()
    }

    fn read(&self) -> Result<ivar::store::harness_profile::ProfileRevision, ivar::error::Failure> {
        read_revision(Utf8Path::from_path(&self.path).unwrap(), "HEAD")
    }

    fn committed(&self, path: &str) -> Vec<u8> {
        let tree = self.repo.head().unwrap().peel_to_tree().unwrap();
        let entry = tree.get_path(Path::new(path)).unwrap();
        self.repo.find_blob(entry.id()).unwrap().content().to_vec()
    }
}

#[test]
fn profile_import_previews_then_commits_only_selected_paths() {
    let f = Fixture::new();
    f.native(
        ".claude/settings.json",
        r#"{"model":"sonnet","api_key":"never-export","hooks":{"other":"native"}}"#,
    );
    f.native(
        ".codex/config.toml",
        "model = 'provider/model'\n[other]\nvalue=7",
    );
    f.native(".claude/CLAUDE.md", "Common text\n");
    f.native(".codex/AGENTS.md", "Common text\n");
    f.tracked("unrelated", "keep this file untracked");
    let head = f.head();
    let args = ["--include", "models", "--include", "instructions"];
    let preview = f.import(&args, 0);
    assert_eq!(f.head(), head);
    assert!(!f.path.join("profile").exists());
    assert!(!f.machine.home.join(".ivar/global/lock").exists());
    assert_eq!(
        preview["manifest"]["settings"]["claude"],
        json!({"model":"sonnet"})
    );
    assert_eq!(preview["manifest"]["instructions"], json!(["common"]));
    assert!(!preview.to_string().contains("never-export"));
    let fingerprint = preview["fingerprint"].as_str().unwrap();
    let result = f.import(&[&args[..], &["--expect", fingerprint]].concat(), 0);
    assert_eq!(result["commit"], f.head());
    let rev = f.read().unwrap();
    assert_eq!(rev.assets.len(), 1);
    assert_eq!(f.committed("profile/common.md"), b"Common text\n");
    assert!(
        f.repo
            .head()
            .unwrap()
            .peel_to_tree()
            .unwrap()
            .get_name("unrelated")
            .is_none()
    );
    assert_eq!(
        fs::read(f.path.join("unrelated")).unwrap(),
        b"keep this file untracked"
    );
    assert!(
        f.repo
            .statuses(None)
            .unwrap()
            .iter()
            .all(|entry| entry.path().is_ok_and(|path| path == "unrelated"))
    );
}

#[test]
fn profile_import_refuses_changed_sources_head_and_pending_recovery() {
    let f = Fixture::new();
    let args = ["--include", "instructions"];
    f.native(".claude/CLAUDE.md", "Initial");
    let initial = f.import(&args, 0);
    let confirmation = [
        &args[..],
        &["--expect", initial["fingerprint"].as_str().unwrap()],
    ]
    .concat();
    f.native(".claude/CLAUDE.md", "Changed");
    assert_eq!(f.import(&confirmation, 2)["code"], "profile.stale_preview");
    f.native(".claude/CLAUDE.md", "Initial");
    f.tracked("other", "new head");
    f.save(&["other"]);
    assert_eq!(f.import(&confirmation, 2)["code"], "profile.stale_preview");
    f.native(".ivar/global/profile/journal/current.json", "opaque");
    assert_eq!(
        f.import(&args, 0)["warnings"][0]["code"],
        "profile.recovery_pending"
    );
    let refused = f.import(&confirmation, 2);
    assert_eq!(refused["code"], "profile.recovery_pending");
    assert!(refused.to_string().contains("ivar profile recover"));
    let recovery = f
        .machine
        .ivar(&["profile", "recover", "--json"])
        .assert()
        .code(2);
    let error: Value = serde_json::from_slice(&recovery.get_output().stdout).unwrap();
    assert_eq!(error["code"], "profile.invalid_journal");

    assert!(!f.path.join("profile").exists());
}

#[test]
fn profile_recover_reclaims_the_lock_after_confirmation_is_killed() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    f.tracked("profile/codex.md", "Previous instructions");
    f.save(&["profile/codex.md"]);
    f.native(".codex/AGENTS.md", "Reviewed instructions");
    let old = f.head();
    let preview = f.import(&["--include", "instructions"], 0);
    f.native(
        "bin/git",
        r#"#!/bin/sh
for arg in "$@"; do
    case "$arg" in
        --prefix=*)
            # Leave a truncated checkout file before Git returns.
            destination=${arg#--prefix=}
            mkdir -p "${destination}profile" || exit 1
            printf '%s' 'Reviewed' > "${destination}profile/codex.md" || exit 1
            exec 0<&-
            kill -KILL "$PPID"
            exit 0
            ;;
    esac
done
PATH=${PATH#*:}
exec git "$@"
"#,
    );
    fs::set_permissions(
        f.machine.home.join("bin/git"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    f.machine
        .ivar(&[
            "profile",
            "import",
            "--include",
            "instructions",
            "--expect",
            preview["fingerprint"].as_str().unwrap(),
        ])
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env(
            "PATH",
            format!(
                "{}:{}",
                f.machine.home.join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .assert()
        .interrupted();
    let lock = f.repo.path().join("index.lock");
    assert!(lock.exists());
    assert_eq!(f.head(), old);
    assert_eq!(
        fs::read(f.path.join("profile/codex.md")).unwrap(),
        b"Previous instructions"
    );
    assert!(!f.path.join("profile/manifest.json").exists());

    f.machine.ivar(&["profile", "recover"]).assert().success();
    assert!(!lock.exists());
    assert_ne!(f.head(), old);
    assert_eq!(f.committed("profile/codex.md"), b"Reviewed instructions");
    assert!(f.path.join("profile/manifest.json").is_file());
    assert!(f.repo.statuses(None).unwrap().is_empty());
    assert!(
        !f.machine
            .home
            .join(".ivar/global/profile/journal/current.json")
            .exists()
    );
}

#[test]
fn profile_recover_finishes_interrupted_confirmation() {
    for staged in [false, true] {
        let f = Fixture::new();
        f.native(".codex/AGENTS.md", "Reviewed instructions");
        let old = f.head();
        let branch = f.repo.head().unwrap().name().unwrap().to_owned();
        let args = ["--include", "instructions"];
        let preview = f.import(&args, 0);
        f.import(
            &[
                &args[..],
                &["--expect", preview["fingerprint"].as_str().unwrap()],
            ]
            .concat(),
            0,
        );
        let new = f.head();
        // Leave the checkout either fully staged or partly written with the old index.
        let base = f
            .repo
            .find_object(git2::Oid::from_str(&old).unwrap(), None)
            .unwrap();
        f.repo
            .reset(
                &base,
                if staged {
                    git2::ResetType::Soft
                } else {
                    git2::ResetType::Mixed
                },
                None,
            )
            .unwrap();
        if !staged {
            fs::remove_file(f.path.join("profile/manifest.json")).unwrap();
        }
        let journal = ".ivar/global/profile/journal/current.json";
        f.native(
            journal,
            json!({"branch": branch, "old": old, "new": new}).to_string(),
        );

        f.tracked("profile/codex.md", "Unreviewed local edit");
        f.machine
            .ivar(&["profile", "recover", "--json"])
            .assert()
            .code(2);
        assert_eq!(f.head(), old);
        assert!(f.machine.home.join(journal).is_file());
        assert_eq!(
            fs::read(f.path.join("profile/codex.md")).unwrap(),
            b"Unreviewed local edit"
        );

        f.tracked("profile/codex.md", "Reviewed instructions");
        f.tracked("unrelated", "Keep this file");
        let lock = f.repo.path().join("index.lock");
        if !staged {
            fs::write(&lock, "another Git writer").unwrap();
            f.machine
                .ivar(&["profile", "recover", "--json"])
                .assert()
                .code(2);
            assert_eq!(fs::read(&lock).unwrap(), b"another Git writer");
            assert_eq!(f.head(), old);
            fs::remove_file(&lock).unwrap();

            let marker = f.repo.path().join("ivar-profile-index");
            let owner = fs::File::open(&marker).unwrap();
            owner.lock().unwrap();
            fs::hard_link(marker, &lock).unwrap();
            f.machine
                .ivar(&["profile", "recover", "--json"])
                .assert()
                .code(2);
            assert!(lock.exists());
            assert_eq!(f.head(), old);
            drop(owner);
        }
        f.machine
            .ivar(&["profile", "recover", "--json"])
            .assert()
            .code(0);
        assert_eq!(f.head(), new);
        assert!(!lock.exists());
        assert_eq!(f.committed("profile/codex.md"), b"Reviewed instructions");
        assert!(f.path.join("profile/manifest.json").is_file());
        assert!(f.path.join("unrelated").is_file());
        assert!(!f.machine.home.join(journal).exists());
        f.native(
            journal,
            json!({"branch": branch, "old": old, "new": new}).to_string(),
        );

        f.machine
            .ivar(&["profile", "recover", "--json"])
            .assert()
            .code(0);
        assert!(!f.machine.home.join(journal).exists());
        assert_eq!(f.import(&args, 0)["diff"], json!([]));
    }
}

#[test]
fn profile_import_skills_come_from_head_and_omitting_preserves_selection() {
    let f = Fixture::new();
    let header = "---\nname: Notes\ndescription: Example\n---\n";
    assert_eq!(
        f.import(&["--include", "skills"], 0)["manifest"]["skills"],
        json!([])
    );
    f.tracked("skills/z/SKILL.md", header);
    f.tracked("skills/a/SKILL.md", header);
    f.save(&["skills/z/SKILL.md", "skills/a/SKILL.md"]);
    f.tracked("skills/a/SKILL.md", "local uncommitted invalid header");
    f.tracked("skills/untracked/SKILL.md", header);
    f.native(".claude/skills/native/SKILL.md", header);
    let preview = f.import(&["--include", "skills"], 0);
    assert_eq!(preview["manifest"]["skills"], json!(["a", "z"]));
    f.import(
        &[
            "--include",
            "skills",
            "--expect",
            preview["fingerprint"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(f.committed("skills/a/SKILL.md"), header.as_bytes());
    assert_eq!(
        f.import(&["--include", "models"], 0)["manifest"]["skills"],
        json!(["a", "z"])
    );
    f.tracked("skills/bad/SKILL.md", "invalid candidate");
    f.save(&["skills/bad/SKILL.md"]);
    assert!(
        f.import(&["--include", "skills"], 2)["what"]
            .as_str()
            .unwrap()
            .contains("skills/bad")
    );
}

#[test]
fn profile_import_selected_hooks_are_independent_of_native_registration() {
    for (provider, root, document, handler, blob) in [
        (
            "claude-code",
            ".claude",
            "settings.json",
            r#"{"hooks":{"SessionStart":[{"matcher":"startup","hooks":[{"type":"command","command":"existing-claude"}]}]}}"#,
            "claude",
        ),
        (
            "codex",
            ".codex",
            "hooks.json",
            r#"{"hooks":{"SessionStart":[{"matcher":"startup","hooks":[{"type":"command","command":"existing-codex"}]}]}}"#,
            "codex",
        ),
    ] {
        for registered in [false, true] {
            let f = Fixture::new();
            let script = "#! /usr/bin/env sh\nprintf '%s\\n' 'source'\n";
            f.native(&format!("{root}/start.sh"), script);
            let doc = format!("{root}/{document}");
            if registered {
                f.native(&doc, handler);
            }
            let flag = format!("{provider}={root}/start.sh");
            let args = [
                "--include",
                "session-start",
                "--session-start-script",
                &flag,
            ];
            let preview = f.import(&args, 0);
            assert_eq!(preview["manifest"]["session_start"], json!([blob]));
            f.import(
                &[
                    &args[..],
                    &["--expect", preview["fingerprint"].as_str().unwrap()],
                ]
                .concat(),
                0,
            );
            let rev = f.read().unwrap();
            assert_eq!(
                rev.assets,
                std::collections::BTreeMap::from([(
                    format!("profile/hooks/{blob}-session-start.sh"),
                    ProfileAsset::File {
                        bytes: script.as_bytes().to_vec(),
                        executable: false
                    },
                )])
            );
            if registered {
                assert_eq!(
                    fs::read(f.machine.home.join(&doc)).unwrap(),
                    handler.as_bytes()
                );
            } else {
                assert!(!f.machine.home.join(&doc).exists());
            }
            assert_eq!(
                fs::read(f.machine.home.join(format!("{root}/start.sh"))).unwrap(),
                script.as_bytes()
            );
        }
    }
}

#[test]
fn profile_import_requires_unambiguous_explicit_hook_selection() {
    let f = Fixture::new();
    for args in [
        vec!["--session-start-script", "codex=.codex/start.sh"],
        vec!["--include", "session-start"],
        vec![
            "--include",
            "session-start",
            "--session-start-script",
            "other=x",
        ],
        vec![
            "--include",
            "session-start",
            "--session-start-script",
            "codex=",
        ],
        vec![
            "--include",
            "session-start",
            "--session-start-script",
            "codex=a",
            "--session-start-script",
            "codex=b",
        ],
    ] {
        assert_eq!(
            f.import(&args, 2)["code"],
            "profile.session_start_selection"
        );
    }
    f.native(".codex/start.sh", "echo codex");
    f.native("outside.sh", "echo outside");
    let outside = f.import(
        &[
            "--include",
            "session-start",
            "--session-start-script",
            "codex=outside.sh",
        ],
        2,
    );
    assert!(
        outside["what"]
            .as_str()
            .unwrap()
            .contains("outside provider root")
    );
    f.native(".claude/start.sh", "echo claude");
    assert_eq!(
        f.import(
            &[
                "--include",
                "session-start",
                "--session-start-script",
                "claude-code=.claude/start.sh",
                "--session-start-script",
                "codex=.codex/start.sh",
            ],
            0
        )["manifest"]["session_start"],
        json!(["claude", "codex"])
    );
}

#[test]
fn profile_import_and_revision_share_session_start_validation() {
    let f = Fixture::new();
    let path = "profile/hooks/codex-session-start.sh";
    let args = [
        "--include",
        "session-start",
        "--session-start-script",
        "codex=.codex/start.sh",
    ];
    for (script, accepted) in [
        ("printf '%s\\n' 'source'\n", true),
        ("printf '%s\\n' \"$HOME\"\n", true),
        ("cat <<'END'\n$(. ./other.sh)\nEND\n", true),
        ("cat <<END\n$(. ./other.sh)\nEND\n", false),
        (". ./other.sh\n", false),
        ("f() { 'source' ./other.sh; }\n", false),
        ("f() { \\. ./other.sh; }\n", false),
        ("command eval true\n", false),
        ("exec env NAME=literal python3.12 ./other.py\n", false),
        ("/bin/sh ./other.sh\n", false),
        ("printf '%s' \"$(. ./other.sh)\"\n", false),
        ("\"$COMMAND\" value\n", false),
        ("if true; then\n", false),
        ("#!/bin/bash\necho hello\n", false),
        (
            "echo sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789\n",
            false,
        ),
    ] {
        f.native(".codex/start.sh", script);
        let status = if accepted { 0 } else { 2 };
        if !accepted {
            let out = f.import(&args, status);
            assert_eq!(out["code"], "profile.invalid_asset", "{script}");
            assert!(!out.to_string().contains("other.sh"));
            assert!(!out.to_string().contains("sk-ant-api03-"));
        } else {
            f.import(&args, status);
        }
        f.tracked(
            "profile/manifest.json",
            r#"{"version":1,"session_start":["codex"]}"#,
        );
        f.tracked(path, script);
        f.save(&["profile/manifest.json", path]);
        let head = f.head();
        assert_eq!(f.read().is_ok(), accepted, "{script}");
        assert_eq!(f.head(), head);
        assert_eq!(
            fs::read(f.machine.home.join(".codex/start.sh")).unwrap(),
            script.as_bytes()
        );
    }
}

#[test]
fn profile_import_and_revision_share_literal_validation() {
    let f = Fixture::new();
    let literal = "user@example.org [guide](docs/guide.md) @\"path\" `@inline.md`\n```md\n@fenced.md\n```\n~~~\n@tilde.md\n~~~\n";
    for (kind, source) in [
        ("common", ".claude/CLAUDE.md"),
        ("claude", ".claude/CLAUDE.md"),
        ("codex", ".codex/AGENTS.md"),
    ] {
        for (text, accepted) in [
            (literal, true),
            ("Veja @docs/guia.md", kind == "codex"),
            (r"@Design\ Docs/regras.md", kind == "codex"),
            ("@docs/guia.md", false),
            ("@[notes].md", kind != "codex"),
            ("> ~~~\n@notes.md", kind != "codex"),
        ] {
            f.native(
                ".claude/CLAUDE.md",
                if kind == "common" { text } else { "Claude" },
            );
            f.native(
                ".codex/AGENTS.md",
                if kind == "common" { text } else { "Codex" },
            );
            f.native(source, text);
            f.import(&["--include", "instructions"], if accepted { 0 } else { 2 });
            let path = format!("profile/{kind}.md");
            f.tracked(&path, text);
            f.tracked(
                "profile/manifest.json",
                json!({"version": 1, "instructions": [kind]}).to_string(),
            );
            f.save(&["profile/manifest.json", &path]);
            let revision = f.read();
            assert_eq!(revision.is_ok(), accepted, "{kind} {text:?}");
            if let Ok(revision) = revision {
                assert_eq!(
                    revision.assets[&path],
                    ProfileAsset::File {
                        bytes: text.as_bytes().to_vec(),
                        executable: false
                    }
                );
            }
        }
    }
    for model in ["provider/model", "$MODEL", "${MODEL}", "$(printf foo)"] {
        let accepted = model == "provider/model";
        f.native(".claude/settings.json", json!({"model": model}).to_string());
        f.native(".codex/config.toml", format!("model = {model:?}"));
        // Clear the old instruction choice in this fixture.
        f.tracked("profile/manifest.json", r#"{"version":1}"#);
        f.save(&["profile/manifest.json"]);
        f.import(&["--include", "models"], if accepted { 0 } else { 2 });
        for provider in ["claude", "codex"] {
            f.tracked(
                "profile/manifest.json",
                json!({"version":1,"settings":{(provider):{"model":model}}}).to_string(),
            );
            f.save(&["profile/manifest.json"]);
            assert_eq!(f.read().is_ok(), accepted, "{model}");
        }
    }
}

#[test]
fn profile_import_revision_reads_typed_confined_skill_tree() {
    let f = Fixture::new();
    let manifest = f.repo.blob(br#"{"version":1,"skills":["one"]}"#).unwrap();
    let header = f
        .repo
        .blob(b"---\nname: One\ndescription: Skill\n---\n")
        .unwrap();
    let data = f.repo.blob(b"exact contents\n").unwrap();
    let script = f.repo.blob(b"#!/bin/sh\necho hello\n").unwrap();
    let link = f.repo.blob(b"dir/data").unwrap();
    let through_link = f.repo.blob(b"folder-link/data").unwrap();
    let folder_link = f.repo.blob(b"dir").unwrap();
    let dir = f.tree(&[("data", data, 0o100644)]);
    let profile = f.tree(&[("manifest.json", manifest, 0o100644)]);
    let entries = [
        ("SKILL.md", header, 0o100644),
        ("dir", dir, 0o040000),
        ("run", script, 0o100755),
        ("link", link, 0o120000),
        ("through", through_link, 0o120000),
        ("folder-link", folder_link, 0o120000),
    ];
    f.save_skill_tree(profile, f.tree(&entries));
    let rev = f.read().unwrap();
    assert_eq!(rev.oid, f.head());
    assert_eq!(rev.assets["skills/one"], ProfileAsset::Directory);
    assert_eq!(rev.assets["skills/one/dir"], ProfileAsset::Directory);
    assert_eq!(
        rev.assets["skills/one/dir/data"],
        ProfileAsset::File {
            bytes: b"exact contents\n".to_vec(),
            executable: false,
        }
    );
    assert_eq!(
        rev.assets["skills/one/run"],
        ProfileAsset::File {
            bytes: b"#!/bin/sh\necho hello\n".to_vec(),
            executable: true,
        }
    );
    assert_eq!(
        rev.assets["skills/one/link"],
        ProfileAsset::Symlink {
            target: "dir/data".to_owned()
        }
    );
    assert_eq!(
        rev.assets["skills/one/through"],
        ProfileAsset::Symlink {
            target: "folder-link/data".to_owned()
        }
    );

    for target in [
        "/absolute/private",
        "../other/file",
        "../one/dir/data",
        "missing-file",
        "bad",
        ".",
    ] {
        let link = f.repo.blob(target.as_bytes()).unwrap();
        let mut invalid = entries.to_vec();
        invalid.push(("bad", link, 0o120000));
        f.save_skill_tree(profile, f.tree(&invalid));
        let error = f.read().unwrap_err();
        assert!(error.what.contains("skills/one/bad"));
        if target != "bad" && target != "." {
            assert!(!error.what.contains(target));
        }
        assert!(!f.path.join("skills").exists());
        assert!(!f.machine.home.join(".ivar/global/profile").exists());
    }
    let mut invalid = entries.to_vec();
    invalid.push((
        "submodule",
        git2::Oid::from_str(&f.head()).unwrap(),
        0o160000,
    ));
    f.save_skill_tree(profile, f.tree(&invalid));
    assert!(f.read().unwrap_err().what.contains("skills/one/submodule"));
    assert!(!f.path.join("skills").exists());
}

impl Fixture {
    fn tree(&self, entries: &[(&str, git2::Oid, i32)]) -> git2::Oid {
        let mut tree = self.repo.treebuilder(None).unwrap();
        for &(name, oid, mode) in entries {
            tree.insert(name, oid, mode).unwrap();
        }
        tree.write().unwrap()
    }

    fn save_skill_tree(&self, profile: git2::Oid, skill: git2::Oid) {
        let skills = self.tree(&[("one", skill, 0o040000)]);
        let root = self.tree(&[("profile", profile, 0o040000), ("skills", skills, 0o040000)]);
        let tree = self.repo.find_tree(root).unwrap();
        let sign = Signature::now("Ivar fixture", "fixture@example.org").unwrap();
        let parent = self.repo.head().unwrap().peel_to_commit().unwrap();
        self.repo
            .commit(
                Some("HEAD"),
                &sign,
                &sign,
                "test skill tree",
                &tree,
                &[&parent],
            )
            .unwrap();
    }
}
