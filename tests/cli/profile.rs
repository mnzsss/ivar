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

const HOOK: &str = "#!/bin/sh\nprintf 'hello\\n'\n";

/// A revision selecting every kind of asset.
fn portable() -> Fixture {
    let f = Fixture::new();
    f.tracked(
        "profile/manifest.json",
        r#"{"version":1,"instructions":["common","claude","codex"],"skills":["one"],"settings":{"claude":{"model":"opus"},"codex":{"model":"gpt"}},"session_start":["claude","codex"]}"#,
    );
    f.tracked("profile/common.md", "Common rules\n");
    f.tracked("profile/claude.md", "Claude rules\n");
    f.tracked("profile/codex.md", "Codex rules\n");
    f.tracked("profile/hooks/claude-session-start.sh", HOOK);
    f.tracked("profile/hooks/codex-session-start.sh", HOOK);
    f.tracked(
        "skills/one/SKILL.md",
        "---\nname: one\ndescription: A skill\n---\n",
    );
    f.save(&[
        "profile/manifest.json",
        "profile/common.md",
        "profile/claude.md",
        "profile/codex.md",
        "profile/hooks/claude-session-start.sh",
        "profile/hooks/codex-session-start.sh",
        "skills/one/SKILL.md",
    ]);
    f
}

impl Fixture {
    fn profile(&self, args: &[&str], code: i32) -> Value {
        let result = self
            .machine
            .ivar(&["profile"])
            .args(args)
            .arg("--json")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .assert()
            .code(code);
        serde_json::from_slice(&result.get_output().stdout).unwrap()
    }

    /// Every file and link of the home, apart from the preview records.
    fn home_contents(&self) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, found: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.ends_with(".ivar/global/profile/previews") {
                    continue;
                }
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    walk(&path, found);
                    found.insert(path, Vec::new());
                } else if meta.is_symlink() {
                    let target = fs::read_link(&path).unwrap();
                    found.insert(path, target.into_os_string().into_encoded_bytes());
                } else {
                    let bytes = fs::read(&path).unwrap();
                    found.insert(path, bytes);
                }
            }
        }
        let mut found = Default::default();
        walk(&self.machine.home, &mut found);
        // The `.ivar/global/profile` folder itself appears with the records.
        found.retain(|path, _| !path.ends_with(".ivar/global/profile"));
        found
    }

    fn record(&self, fingerprint: &str) -> PathBuf {
        self.machine
            .home
            .join(format!(".ivar/global/profile/previews/{fingerprint}.json"))
    }
}

fn elements<'a>(plan: &'a Value, action: &str) -> Vec<(&'a str, &'a str)> {
    plan["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|element| element["action"] == action)
        .map(|element| {
            (
                element["provider"].as_str().unwrap(),
                element["kind"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn profile_preview_plans_both_harnesses_without_writing_them() {
    use std::os::unix::fs::PermissionsExt;

    let first = portable();
    let second = Fixture::new();
    fs::remove_dir_all(&second.path).unwrap();
    assert!(
        std::process::Command::new("cp")
            .arg("-R")
            .arg(&first.path)
            .arg(&second.path)
            .status()
            .unwrap()
            .success()
    );
    first.native(".claude/settings.json", r#"{"api_key":"never-shown"}"#);
    let rev = first.head();
    for f in [&first, &second] {
        let before = f.home_contents();
        let plan = f.profile(&["preview", &rev], 0);
        assert_eq!(f.home_contents(), before);
        assert_eq!(plan["revision"], rev);
        assert_eq!(plan["active_revision"], Value::Null);
        assert_eq!(plan["conflicts"], json!([]));
        assert_eq!(elements(&plan, "create").len(), 8);
        assert!(!plan.to_string().contains("never-shown"));
        assert!(!plan.to_string().contains("private.git"));
        let targets = plan["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 7);
        for target in targets {
            let path = Path::new(target["path"].as_str().unwrap());
            assert!(path.starts_with(&f.machine.home));
        }
        let approvals = targets
            .iter()
            .filter(|target| target["requires_approval"] == true)
            .count();
        // Both SessionStart scripts and both skill links.
        assert_eq!(approvals, 4);

        let fingerprint = plan["fingerprint"].as_str().unwrap();
        assert_eq!(f.profile(&["preview", &rev], 0)["fingerprint"], fingerprint);
        let record = f.record(fingerprint);
        assert_eq!(
            fs::metadata(&record).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
        assert_eq!(
            record,
            json!({"schema":1,"fingerprint":fingerprint,"operation":"apply","request":{"revision":rev}})
        );
    }
}

#[test]
fn profile_preview_keeps_unadopted_values_and_refuses_unsafe_destinations() {
    let f = portable();
    let local = r#"{"model":"opus","hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo local"}]}]}}"#;
    f.native(".claude/settings.json", local);
    let adopted = f.profile(&["preview", "HEAD"], 0);
    assert_eq!(elements(&adopted, "unchanged"), [("claude", "model")]);
    let fingerprint = adopted["fingerprint"].clone();

    f.native(".claude/CLAUDE.md", "Local notes\n@local.md\n");
    let changed = f.profile(&["preview", "HEAD"], 0);
    assert_ne!(changed["fingerprint"], fingerprint);

    f.native(".claude/CLAUDE.md", "```\nstill open\n");
    f.native(".codex/config.toml", "model = 'mine'\n");
    f.native(".agents/skills/one/SKILL.md", "mine");
    let script = f.machine.home.join(format!(
        ".ivar/global/profile/snapshots/{}/profile/hooks/codex-session-start.sh",
        f.head()
    ));
    f.native(
        ".codex/hooks.json",
        json!({"hooks":{"SessionStart":[{"hooks":[{"type":"command","command": script}]}]}})
            .to_string(),
    );
    let before = f.home_contents();
    fs::remove_dir_all(f.machine.home.join(".ivar/global/profile/previews")).unwrap();
    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(f.home_contents(), before);
    assert_eq!(plan["fingerprint"], Value::Null);
    assert_eq!(plan["conflicts"].as_array().unwrap().len(), 4);
    assert_eq!(
        elements(&plan, "conflict"),
        [
            ("codex", "skill"),
            ("claude", "instructions"),
            ("codex", "model"),
            ("codex", "session_start"),
        ]
    );
    assert!(
        !f.machine
            .home
            .join(".ivar/global/profile/previews")
            .exists()
    );
}

#[test]
fn profile_preview_does_not_follow_links_out_of_a_harness_folder() {
    let f = portable();
    f.native("elsewhere/CLAUDE.md", "Elsewhere\n");
    fs::create_dir_all(f.machine.home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(
        f.machine.home.join("elsewhere/CLAUDE.md"),
        f.machine.home.join(".claude/CLAUDE.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        f.machine.home.join("elsewhere"),
        f.machine.home.join(".claude/skills"),
    )
    .unwrap();
    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(plan["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(plan["unsupported"].as_array().unwrap().len(), 1);
    assert_eq!(plan["fingerprint"], Value::Null);
}

#[test]
fn profile_preview_accepts_a_shared_skills_folder_behind_a_linked_harness_folder() {
    use std::os::unix::fs::symlink;

    let f = portable();
    let home = &f.machine.home;
    fs::create_dir_all(home.join("dotfiles/agents/skills")).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    symlink(home.join("dotfiles/agents"), home.join(".agents")).unwrap();
    symlink(home.join(".agents/skills"), home.join(".claude/skills")).unwrap();

    let plan = f.profile(&["preview", "HEAD"], 0);
    assert_eq!(plan["unsupported"], json!([]));
    assert!(plan["fingerprint"].is_string());

    // Sharing does not let both folders lead out of their harness folders.
    fs::create_dir_all(home.join("elsewhere")).unwrap();
    fs::remove_dir(home.join("dotfiles/agents/skills")).unwrap();
    symlink(home.join("elsewhere"), home.join("dotfiles/agents/skills")).unwrap();
    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(plan["unsupported"].as_array().unwrap().len(), 2);
}

#[test]
fn profile_preview_adopts_only_matching_global_skill_links() {
    let f = portable();
    let entry = f.machine.home.join(".claude/skills/one");
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(f.path.join("skills/one"), &entry).unwrap();
    let plan = f.profile(&["preview", "HEAD"], 0);
    assert!(elements(&plan, "update").contains(&("claude", "skill")));

    f.tracked("skills/one/extra", "unreviewed");
    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(elements(&plan, "conflict"), [("claude", "skill")]);
}

#[test]
fn profile_preview_blocks_on_a_journal_and_an_unusable_origin() {
    let f = portable();
    f.native(".ivar/global/profile/journal/current.json", "opaque");
    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(plan["fingerprint"], Value::Null);
    assert_eq!(plan["warnings"][0]["code"], "profile.recovery_pending");
    fs::remove_dir_all(f.machine.home.join(".ivar/global/profile")).unwrap();

    let identity = |url: &str| {
        f.repo.remote_set_url("origin", url).unwrap();
        f.profile(&["preview", "HEAD"], 0)["repo_identity"].clone()
    };
    let plain = identity("https://example.org/me/profile.git");
    assert_eq!(
        identity("https://user:secret@example.org/me/profile.git"),
        plain
    );
    assert_ne!(identity("https://example.org/me/profile"), plain);

    let mut config = f.repo.config().unwrap();
    config
        .set_multivar("remote.origin.url", "^$", "second.git")
        .unwrap();
    assert_eq!(
        f.profile(&["preview", "HEAD"], 2)["code"],
        "profile.origin_unavailable"
    );
    f.repo.remote_delete("origin").unwrap();
    assert_eq!(
        f.profile(&["preview", "HEAD"], 2)["code"],
        "profile.origin_unavailable"
    );
}

/// Write the version 1 state an activation of `portable` leaves for the model
/// and one instruction block of Claude Code.
fn activate_claude(f: &Fixture, identity: &Value) {
    use std::os::unix::fs::PermissionsExt;

    let id = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
    let block =
        "<!-- ivar:profile:start -->\nCommon rules\n\nClaude rules\n<!-- ivar:profile:end -->";
    let document = format!("Local\n\n{block}\n");
    let settings = "{\n  \"model\": \"opus\"\n}\n";
    f.native(".claude/CLAUDE.md", &document);
    f.native(".claude/settings.json", settings);
    let receipt = format!(".ivar/global/profile/receipts/{id}");
    let mut targets = Vec::new();
    for (index, (kind, file, images)) in [
        (
            "instructions",
            ".claude/CLAUDE.md",
            [None, Some(block), Some("Local\n"), Some(document.as_str())],
        ),
        (
            "model",
            ".claude/settings.json",
            [None, Some("opus"), None, Some(settings)],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut target = json!({
            "provider": "claude",
            "kind": kind,
            "skill_id": null,
            "path": f.machine.home.join(file),
        });
        for (field, image) in ["before", "after", "file_before", "file_after"]
            .into_iter()
            .zip(images)
        {
            target[field] = match image {
                None => json!({"kind":"missing"}),
                Some(text) => {
                    let path = format!("{receipt}/images/{index}/{field}");
                    f.native(&path, text);
                    fs::set_permissions(
                        f.machine.home.join(&path),
                        fs::Permissions::from_mode(0o600),
                    )
                    .unwrap();
                    json!({"kind":"file","sha256": ivar::infra::hash::text(text)})
                }
            };
        }
        targets.push(target);
    }
    f.native(
        &format!("{receipt}/receipt.json"),
        json!({"schema":1,"receipt_id":id,"repo_identity":identity,"oid":f.head(),
            "prior_receipt_id":null,"operation":"apply","targets":targets})
        .to_string(),
    );
    f.native(
        ".ivar/global/profile/active.json",
        json!({"schema":1,"transaction_id":"t1",
            "active":{"repo_identity":identity,"oid":f.head(),"receipt_id":id}})
        .to_string(),
    );
}

#[test]
fn profile_preview_and_rollback_read_the_active_receipt() {
    let f = portable();
    assert_eq!(
        f.profile(&["rollback"], 2)["code"],
        "profile.no_active_receipt"
    );
    assert!(!f.machine.home.join(".ivar/global/profile").exists());

    let identity = f.profile(&["preview", "HEAD"], 0)["repo_identity"].clone();
    activate_claude(&f, &identity);
    let before = f.home_contents();

    let plan = f.profile(&["preview", "HEAD"], 0);
    assert_eq!(plan["active_revision"], f.head());
    assert_eq!(
        elements(&plan, "unchanged"),
        [("claude", "instructions"), ("claude", "model")]
    );

    let plan = f.profile(&["rollback"], 0);
    assert_eq!(plan["operation"], "rollback");
    assert_eq!(
        elements(&plan, "remove"),
        [("claude", "instructions"), ("claude", "model")]
    );
    assert!(f.record(plan["fingerprint"].as_str().unwrap()).is_file());
    assert_eq!(f.home_contents(), before);

    // A newer selection without the values removes them.
    f.tracked("profile/manifest.json", r#"{"version":1}"#);
    f.save(&["profile/manifest.json"]);
    let plan = f.profile(&["preview", "HEAD"], 0);
    assert_eq!(elements(&plan, "remove").len(), 2);

    f.native(".claude/settings.json", r#"{"model":"mine"}"#);
    let plan = f.profile(&["rollback"], 1);
    assert_eq!(elements(&plan, "conflict"), [("claude", "model")]);
    assert_eq!(plan["fingerprint"], Value::Null);

    f.repo.remote_set_url("origin", "other.git").unwrap();
    assert_eq!(f.profile(&["rollback"], 2)["code"], "profile.repo_mismatch");
}

#[test]
fn profile_preview_of_a_fetched_commit_installs_nothing() {
    let source = portable();
    let f = Fixture::new();
    fs::remove_dir_all(f.machine.home.join(".ivar")).unwrap();
    let origin = source.path.to_str().unwrap();
    f.machine
        .ivar(&["init", "-g", "--origin", origin])
        .assert()
        .success();
    let branch = source.repo.head().unwrap().shorthand().unwrap().to_owned();
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&f.path)
            .args(["fetch", "--quiet", "origin", &branch])
            .status()
            .unwrap()
            .success()
    );
    let plan = f.profile(&["preview", "FETCH_HEAD"], 0);
    assert_eq!(plan["revision"], source.head());
    assert_eq!(elements(&plan, "create").len(), 8);
    assert!(!f.path.join("skills/one").exists());
    assert!(!f.machine.home.join(".claude/skills/one").exists());
}

fn profile_model_fixture() -> Fixture {
    let f = Fixture::new();
    f.tracked(
        "profile/manifest.json",
        r#"{"version":1,"settings":{"claude":{"model":"opus"}}}"#,
    );
    f.save(&["profile/manifest.json"]);
    f
}

fn fingerprint(plan: &Value) -> &str {
    plan["fingerprint"].as_str().unwrap()
}

#[test]
fn profile_apply_round_trip_and_null_pointer_invalidates_old_preview() {
    let f = profile_model_fixture();
    f.native(".claude/settings.json", r#"{"unrelated":true}"#);
    let old = f.profile(&["preview", "HEAD"], 0);
    let first = f.profile(&["apply", fingerprint(&old)], 0);
    assert_eq!(first["revision"], f.head());
    assert_eq!(first["targets"].as_array().unwrap().len(), 1);
    let repeat = f.profile(&["preview", "HEAD"], 0);
    let repeated = f.profile(&["apply", fingerprint(&repeat)], 0);
    assert_eq!(repeated["receipt_id"], first["receipt_id"]);
    assert_eq!(repeated["targets"], json!([]));

    f.tracked(
        "profile/manifest.json",
        r#"{"version":1,"settings":{"claude":{"model":"sonnet"}}}"#,
    );
    f.save(&["profile/manifest.json"]);
    let next = f.profile(&["preview", "HEAD"], 0);
    let second = f.profile(&["apply", fingerprint(&next)], 0);
    assert_ne!(second["receipt_id"], first["receipt_id"]);

    let rollback = f.profile(&["rollback"], 0);
    let reverted = f.profile(&["rollback", fingerprint(&rollback)], 0);
    assert_eq!(reverted["receipt_id"], first["receipt_id"]);
    let rollback = f.profile(&["rollback"], 0);
    let reverted = f.profile(&["rollback", fingerprint(&rollback)], 0);
    assert_eq!(reverted["receipt_id"], Value::Null);
    assert_eq!(reverted["revision"], Value::Null);
    assert_eq!(
        fs::read_to_string(f.machine.home.join(".claude/settings.json")).unwrap(),
        r#"{"unrelated":true}"#
    );
    let before = f.home_contents();
    assert_eq!(
        f.profile(&["apply", fingerprint(&old)], 2)["code"],
        "profile.stale_preview"
    );
    assert_eq!(f.home_contents(), before);
}

#[test]
fn profile_apply_stale_native_hook_config_and_noninteractive_approval() {
    let f = portable();
    let native = ".claude/settings.json";
    f.native(native, r#"{"hooks":{"SessionStart":[{"matcher":"startup","hooks":[{"type":"command","command":"echo independent"}]}]}}"#);
    let preview = f.profile(&["preview", "HEAD"], 0);
    let path = f.machine.home.join(native);
    f.native(native, r#"{"hooks":{"SessionStart":[{"matcher":"resume","hooks":[{"type":"command","command":"echo changed"}]}]}}"#);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        f.profile(&["apply", fingerprint(&preview)], 2)["code"],
        "profile.stale_preview"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let current = f.profile(&["preview", "HEAD"], 0);
    let before = f.home_contents();
    assert_eq!(
        f.profile(&["apply", fingerprint(&current)], 2)["code"],
        "profile.approval_required"
    );
    // Acquiring the lock can create its file on first use.
    let mut after = f.home_contents();
    after.retain(|path, _| before.contains_key(path) || !path.ends_with(".ivar/global/lock"));
    assert_eq!(after, before);
}

#[test]
fn profile_rollback_preserves_later_unmanaged_edits_and_global_skills() {
    let f = profile_model_fixture();
    let native = ".claude/settings.json";
    f.native(native, r#"{"unrelated":"before"}"#);
    f.activate();
    let path = f.machine.home.join(native);
    let installed = fs::read(&path).unwrap();
    f.machine.create("notes").assert().success();
    assert_eq!(fs::read(&path).unwrap(), installed);

    f.repo.remote_set_url("origin", "foreign.git").unwrap();
    assert_eq!(
        f.profile(&["preview", "HEAD"], 2)["code"],
        "profile.repo_mismatch"
    );
    f.repo.remote_set_url("origin", "private.git").unwrap();

    f.native(native, r#"{"unrelated":"after","model":"opus"}"#);
    f.roll_back();
    let after: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(after, json!({"unrelated": "after"}));
    assert!(f.path.join("skills/notes/SKILL.md").is_file());
}

#[test]
fn profile_instruction_installation_survives_global_sync_and_skill_changes() {
    let source = Fixture::new();
    let documents = [".claude/CLAUDE.md", ".codex/AGENTS.md"];
    for document in documents {
        source.native(document, "Shared rules\n");
    }
    let revision = source.export("instructions");
    let f = Fixture::new();
    fs::remove_dir_all(f.machine.home.join(".ivar")).unwrap();
    let origin = source.path.to_str().unwrap();
    f.machine
        .ivar(&["init", "-g", "--origin", origin])
        .assert()
        .success();
    let sync = ["skill", "sync", "-g"];
    f.machine.ivar(&sync).assert().success();
    f.activate();

    let paths = documents.map(|path| f.machine.home.join(path));
    let installed = paths.each_ref().map(|path| fs::read(path).unwrap());
    let pointer = f.machine.home.join(".ivar/global/profile/active.json");
    let active_bytes = fs::read(&pointer).unwrap();
    let active: Value = serde_json::from_slice(&active_bytes).unwrap();
    assert_eq!(active["active"]["oid"], revision);

    source.tracked("profile/manifest.json", r#"{"version":1,"skills":["one"]}"#);
    source.tracked(
        "skills/one/SKILL.md",
        "---\nname: one\ndescription: A skill\n---\n",
    );
    source.save(&["profile/manifest.json", "skills/one/SKILL.md"]);
    f.machine.ivar(&sync).assert().success();
    assert!(f.path.join("skills/one/SKILL.md").is_file());
    assert_eq!(
        fs::read(f.path.join("profile/manifest.json")).unwrap(),
        source.committed("profile/manifest.json")
    );
    assert_eq!(fs::read(&pointer).unwrap(), active_bytes);

    f.machine.create("notes").assert().success();
    for args in [
        &["skill", "disable", "-g", "notes"][..],
        &["skill", "enable", "-g", "notes"],
        &["skill", "update", "-g"],
        &["skill", "detach", "-g", "notes"],
        &["skill", "remove", "-g", "notes"],
        &["init", "-g", "--provider", "codex"],
    ] {
        f.machine.ivar(args).assert().success();
    }
    assert_eq!(
        paths.each_ref().map(|path| fs::read(path).unwrap()),
        installed
    );
    f.roll_back();
    assert!(paths.iter().all(|path| !path.exists()));
}

#[test]
fn profile_skill_targets_pause_global_writes_and_recovery_takes_priority() {
    let f = Fixture::new();
    f.tracked(
        "profile/manifest.json",
        r#"{"version":1,"skills":["alpha","zebra"]}"#,
    );
    for id in ["alpha", "zebra"] {
        f.tracked(
            &format!("skills/{id}/SKILL.md"),
            format!("---\nname: {id}\ndescription: A skill\n---\n"),
        );
    }
    f.save(&[
        "profile/manifest.json",
        "skills/alpha/SKILL.md",
        "skills/zebra/SKILL.md",
    ]);
    let plan = f.profile(&["preview", "HEAD"], 0);
    let id = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
    let identity = &plan["repo_identity"];
    let missing = json!({"kind":"missing"});
    // Record installed links without requiring interactive executable approval.
    let mut targets = Vec::new();
    for (provider, folder) in [("codex", ".agents/skills"), ("claude", ".claude/skills")] {
        for skill in ["alpha", "zebra"] {
            let path = f.machine.home.join(folder).join(skill);
            let target = f.path.join("skills").join(skill);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            targets.push(json!({
                "kind":"skill", "provider":provider, "skill_id":skill, "path":path,
                "before":missing, "after":{"kind":"link","target":target},
                "file_before":missing, "file_after":missing
            }));
        }
    }
    f.native(
        &format!(".ivar/global/profile/receipts/{id}/receipt.json"),
        json!({"schema":1,"receipt_id":id,"repo_identity":identity,"oid":f.head(),
            "prior_receipt_id":null,"operation":"apply","targets":targets})
        .to_string(),
    );
    f.native(
        ".ivar/global/profile/active.json",
        json!({"schema":1,"transaction_id":"t1",
            "active":{"repo_identity":identity,"oid":f.head(),"receipt_id":id}})
        .to_string(),
    );

    for args in [
        &[
            "skill",
            "create",
            "-g",
            "notes",
            "--description",
            "Take notes",
        ][..],
        &["skill", "disable", "-g", "alpha"],
        &["skill", "enable", "-g", "alpha"],
        &["skill", "update", "-g"],
        &["skill", "detach", "-g", "alpha"],
        &["skill", "remove", "-g", "alpha"],
        &["skill", "sync", "-g"],
        &["init", "-g", "--provider", "codex"],
    ] {
        let refusal = global_profile_refusal(&f, args);
        assert_eq!(refusal["code"], "skill.global.profile_active");
        assert_eq!(
            refusal["what"],
            "a harness profile manages these global skills: alpha, zebra"
        );
        assert!(refusal.to_string().contains("ivar profile rollback"));
    }

    f.native(".ivar/global/profile/journal/current.json", "pending");
    let refusal = global_profile_refusal(&f, &["skill", "sync", "-g"]);
    assert_eq!(refusal["code"], "profile.recovery_pending");
    assert!(refusal.to_string().contains("ivar profile recover"));
}

#[test]
fn profile_unverified_state_pauses_global_writes() {
    let f = profile_model_fixture();
    f.activate();
    let pointer = ".ivar/global/profile/active.json";
    let active: Value =
        serde_json::from_slice(&fs::read(f.machine.home.join(pointer)).unwrap()).unwrap();
    let id = active["active"]["receipt_id"].as_str().unwrap();
    let receipt = format!(".ivar/global/profile/receipts/{id}/receipt.json");
    let assert_paused = || {
        let refusal = global_profile_refusal(&f, &["skill", "sync", "-g"]);
        assert_eq!(refusal["code"], "skill.global.profile_active");
        assert_eq!(
            refusal["what"],
            "the active harness profile could not be verified"
        );
        assert!(refusal.to_string().contains("ivar profile rollback"));
    };

    // Unverifiable state pauses writes, even when it cannot identify a skill.
    f.native(&receipt, "{");
    assert_paused();
    fs::remove_file(f.machine.home.join(receipt)).unwrap();
    assert_paused();
    f.native(pointer, "{");
    assert_paused();
}

fn global_profile_refusal(f: &Fixture, args: &[&str]) -> Value {
    let result = f.machine.ivar(args).arg("--json").assert().code(2);
    serde_json::from_slice(&result.get_output().stdout).unwrap()
}

#[test]
fn profile_apply_first_adoption_without_a_physical_write() {
    let f = profile_model_fixture();
    let native = r#"{"model":"opus","local":true}"#;
    f.native(".claude/settings.json", native);
    let plan = f.profile(&["preview", "HEAD"], 0);
    let applied = f.profile(&["apply", fingerprint(&plan)], 0);
    assert!(applied["receipt_id"].is_string());
    assert_eq!(applied["targets"], json!([]));
    let plan = f.profile(&["rollback"], 0);
    let rolled_back = f.profile(&["rollback", fingerprint(&plan)], 0);
    assert_eq!(rolled_back["receipt_id"], Value::Null);
    assert_eq!(
        fs::read_to_string(f.machine.home.join(".claude/settings.json")).unwrap(),
        native
    );
}

impl Fixture {
    /// Preview an import and confirm it.
    fn export(&self, include: &str) -> String {
        let args = ["--include", include];
        let preview = self.import(&args, 0);
        let result = self.import(
            &[&args[..], &["--expect", fingerprint(&preview)]].concat(),
            0,
        );
        result["commit"].as_str().unwrap().to_owned()
    }

    fn activate(&self) {
        let plan = self.profile(&["preview", "HEAD"], 0);
        self.profile(&["apply", fingerprint(&plan)], 0);
    }

    fn roll_back(&self) {
        let plan = self.profile(&["rollback"], 0);
        self.profile(&["rollback", fingerprint(&plan)], 0);
    }
}

#[test]
fn profile_import_exports_a_file_again_after_each_edit() {
    let f = Fixture::new();
    for text in ["First rule\n", "Second rule\n", "Third rule\n"] {
        f.native(".claude/CLAUDE.md", text);
        // Nothing may run `git status` in between: it hides a stale index.
        assert_eq!(f.export("instructions"), f.head());
        assert_eq!(f.committed("profile/claude.md"), text.as_bytes());
        assert_eq!(
            fs::read_to_string(f.path.join("profile/claude.md")).unwrap(),
            text
        );
    }
    assert!(f.repo.statuses(None).unwrap().is_empty());
}

const PROMPTS: [&str; 2] = [".claude/CLAUDE.md", ".codex/AGENTS.md"];

impl Fixture {
    fn prompts(&self) -> [String; 2] {
        PROMPTS.map(|path| fs::read_to_string(self.machine.home.join(path)).unwrap())
    }
}

fn block_of(text: &str) -> String {
    format!("<!-- ivar:profile:start -->\n{text}\n<!-- ivar:profile:end -->\n")
}

#[test]
fn profile_apply_keeps_one_copy_of_the_imported_instructions() {
    for (texts, versioned) in [
        (["Same rule\n", "Same rule\n"], &["common"][..]),
        (["Claude rule", "Codex rule\r\n"], &["claude", "codex"][..]),
    ] {
        let f = Fixture::new();
        for (path, text) in PROMPTS.into_iter().zip(texts) {
            f.native(path, text);
        }
        f.export("instructions");
        for name in versioned {
            f.committed(&format!("profile/{name}.md"));
        }
        f.activate();
        let installed = texts.map(|text| block_of(text.trim_end()));
        assert_eq!(f.prompts(), installed);

        f.roll_back();
        assert_eq!(f.prompts(), texts);

        for (path, text) in PROMPTS.into_iter().zip(texts) {
            f.native(path, format!("New rule\n{text}"));
        }
        f.export("instructions");
        f.activate();
        let installed = texts.map(|text| block_of(&format!("New rule\n{}", text.trim_end())));
        assert_eq!(f.prompts(), installed);
    }
}

#[test]
fn profile_apply_keeps_instructions_that_differ_from_the_profile() {
    let f = Fixture::new();
    f.native(".claude/CLAUDE.md", "Rule\n");
    f.export("instructions");
    for text in ["Other\n", "Rule\nExtra\n"] {
        f.native(".claude/CLAUDE.md", text);
        let plan = f.profile(&["preview", "HEAD"], 0);
        let element = &plan["elements"][0];
        assert_eq!(element["action"], "create");
        assert_eq!(element.get("before"), None);
        f.profile(&["apply", fingerprint(&plan)], 0);
        assert_eq!(
            fs::read_to_string(f.machine.home.join(".claude/CLAUDE.md")).unwrap(),
            format!("{text}\n{}", block_of("Rule"))
        );
        f.roll_back();
    }
}

#[test]
fn profile_preview_shows_the_instructions_the_block_replaces() {
    let f = Fixture::new();
    f.native(".claude/CLAUDE.md", "Rule\n");
    f.export("instructions");

    let plan = f.profile(&["preview", "HEAD"], 0);
    assert_eq!(plan["targets"][0]["action"], "update");
    let element = &plan["elements"][0];
    assert_eq!(element["action"], "update");
    assert_eq!(element["before"]["sanitized"], "Rule\n");
    assert_eq!(element["before"]["size"], 5);
    assert_eq!(
        element["after"]["sanitized"],
        block_of("Rule").trim_end_matches('\n')
    );

    let shown = f
        .machine
        .ivar(&["profile", "preview", "HEAD"])
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .assert()
        .success();
    let shown = String::from_utf8(shown.get_output().stdout.clone()).unwrap();
    assert!(shown.contains("update claude instructions"), "{shown}");
    assert!(shown.contains("- Rule\n"), "{shown}");
    assert!(
        shown.contains("+ <!-- ivar:profile:start -->\n+ Rule\n"),
        "{shown}"
    );

    f.activate();
    f.native(
        ".claude/CLAUDE.md",
        format!("Intro\n{}More\n", block_of("Rule")),
    );
    let restores = |plan: Value| {
        assert_eq!(plan["targets"][0]["action"], "update");
        let element = &plan["elements"][0];
        assert_eq!(element["action"], "update");
        assert_eq!(element["after"]["sanitized"], "Intro\nRule\nMore\n");
        assert_eq!(element["after"]["size"], 16);
    };
    restores(f.profile(&["rollback"], 0));
    f.tracked("profile/manifest.json", r#"{"version":1}"#);
    f.save(&["profile/manifest.json"]);
    restores(f.profile(&["preview", "HEAD"], 0));
}

#[test]
fn profile_import_refuses_instructions_that_hold_the_installed_block() {
    let f = Fixture::new();
    f.native(".claude/CLAUDE.md", "First rule\n");
    let exported = f.export("instructions");
    f.activate();

    let native = f.machine.home.join(".claude/CLAUDE.md");
    let installed = fs::read_to_string(&native).unwrap();
    f.native(".claude/CLAUDE.md", format!("New rule\n{installed}"));
    let refused = f.import(&["--include", "instructions"], 2);
    assert_eq!(refused["code"], "profile.instructions_installed");
    assert!(refused.to_string().contains("ivar profile rollback"));
    assert_eq!(f.head(), exported);
    // The other categories do not read the instructions.
    f.import(&["--include", "models"], 0);

    // The way out the refusal names keeps the edit and leads to a usable revision.
    f.roll_back();
    f.export("instructions");
    assert_eq!(f.committed("profile/claude.md"), b"New rule\nFirst rule\n");
    f.activate();
}

#[test]
fn profile_preview_and_import_explain_the_link_to_the_global_instructions() {
    let f = Fixture::new();
    for path in PROMPTS {
        f.native(path, "Profile rule\n");
    }
    f.export("instructions");
    for path in PROMPTS {
        fs::remove_file(f.machine.home.join(path)).unwrap();
    }
    super::skill_global_instructions::write_source(&f.machine, "Global rule\n");
    f.machine
        .ivar(&[
            "init",
            "-g",
            "--provider",
            "claude-code",
            "--provider",
            "codex",
        ])
        .assert()
        .success();
    let source = f
        .machine
        .home
        .join(".ivar/global/repo/instructions/AGENTS.md");

    let plan = f.profile(&["preview", "HEAD"], 1);
    assert_eq!(plan["fingerprint"], Value::Null);
    assert_eq!(plan["conflicts"].as_array().unwrap().len(), 2);
    f.machine
        .ivar(&["profile", "preview", "HEAD"])
        .assert()
        .code(1)
        .stderr(predicates::str::contains(
            "ivar's link to the global instructions",
        ));

    let refused = f.import(&["--include", "instructions"], 2);
    assert_eq!(refused["code"], "profile.instructions_linked");
    for path in PROMPTS {
        assert_eq!(fs::read_link(f.machine.home.join(path)).unwrap(), source);
    }
    assert_eq!(fs::read_to_string(&source).unwrap(), "Global rule\n");

    // The way out both name. `init -g` links as a sync does, and this origin
    // cannot be fetched.
    fs::remove_file(&source).unwrap();
    f.machine.ivar(&["init", "-g"]).assert().success();
    f.activate();
    assert_eq!(f.prompts(), [0, 1].map(|_| block_of("Profile rule")));
}
