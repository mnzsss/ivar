#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt;
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::action::skill::add::AddInput;
use crate::domain::skill::ExternalRef;
use crate::error::Failure;
use crate::infra::fs;
use crate::infra::progress::Progress;
use crate::store::layout::GlobalLayout;
use crate::test_support::canonical_temp_dir;

pub(super) const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(super) const NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(super) struct Machine {
    _guard: tempfile::TempDir,
    pub(super) home: Utf8PathBuf,
    pub(super) ctx: Ctx,
}

impl Machine {
    pub(super) fn new() -> Self {
        Self::in_folder("")
    }

    /// A machine whose home is `folder` of a temporary folder.
    pub(super) fn in_folder(folder: &str) -> Self {
        let (guard, root) = canonical_temp_dir();
        let home = if folder.is_empty() {
            root
        } else {
            root.join(folder)
        };
        fs::ensure_dir(&home).unwrap();
        let ctx = Ctx::new(home.clone())
            .with_home(Some(home.clone()))
            .with_commit_resolver(|_, reference| {
                Ok(if reference == NEW || reference == OLD {
                    reference.to_owned()
                } else {
                    OLD.to_owned()
                })
            })
            .with_tarball_fetcher(tarball);
        Self {
            _guard: guard,
            home,
            ctx,
        }
    }

    pub(super) fn layout(&self) -> GlobalLayout {
        GlobalLayout::at(&self.home)
    }

    pub(super) fn link(&self, remote: &camino::Utf8Path) {
        crate::action::global::initialize(
            &self.ctx,
            &crate::action::global::GlobalInitInput {
                origin: Some(remote.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let repo = self.layout().repo();
        for (key, value) in [
            ("user.name", "Test User"),
            ("user.email", "test@example.com"),
        ] {
            std::process::Command::new("git")
                .args(["-C", repo.as_str(), "config", key, value])
                .status()
                .unwrap();
        }
    }

    /// Write a skill of the person's own into the copy on this machine.
    pub(super) fn write(&self, id: &str, text: &str) {
        write_skill(&self.layout(), id, text);
    }

    pub(super) fn repo_git(&self, args: &[&str]) {
        crate::test_support::git(&self.layout().repo(), args);
    }

    pub(super) fn head(&self) -> Option<String> {
        crate::git::linked::commit(&self.layout().repo(), "HEAD").unwrap()
    }

    pub(super) fn reads(&self, id: &str) -> Option<String> {
        fs::read_text(&self.home.join(".claude/skills").join(id).join("SKILL.md"))
            .ok()
            .flatten()
    }

    pub(super) fn keeps(&self, id: &str) -> Option<String> {
        fs::read_text(&self.layout().skill(id).join("SKILL.md"))
            .ok()
            .flatten()
    }
}

pub(super) fn from(repo: &str, path: Option<&str>) -> AddInput {
    AddInput {
        repo: repo.to_owned(),
        path: path.map(str::to_owned),
        ref_: None,
        categories: Vec::new(),
        repos: Vec::new(),
        hall: false,
    }
}

fn tarball(repo: &str, reference: &str) -> Result<Vec<u8>, Failure> {
    let (_guard, root) = canonical_temp_dir();
    let name = "archive-root";
    let base = root.join(name);
    let commit = if reference == NEW { NEW } else { OLD };
    let definitions: &[(&str, &str, Option<&str>)] = match repo {
        "owner/toolkit" => &[
            ("skills/lint", "lint", Some("rules")),
            ("skills/fmt", "fmt", None),
        ],
        "owner/humanizer" => &[("", "humanizer", None)],
        "owner/hostile" => &[
            ("skills/good", "good", None),
            ("skills/evil", "evil", Some("link")),
        ],
        "owner/grouped" => &[("skills/web/css", "css", None)],
        "owner/twins" => &[
            ("skills/one/lint", "lint", Some("one")),
            ("skills/two/lint", "lint", Some("two")),
        ],
        _ => return Err(Failure::failed("github.not_found", "not found")),
    };
    for (path, skill, extra) in definitions {
        let dir = if path.is_empty() {
            base.clone()
        } else {
            base.join(path)
        };
        fs::ensure_dir(&dir).map_err(Failure::from)?;
        fs::write_text(
            &dir.join("SKILL.md"),
            &format!(
                "---\nname: {skill}\ndescription: from upstream\n---\n\n{skill} at {commit}\n"
            ),
        )
        .map_err(Failure::from)?;
        if *extra == Some("link") {
            fs::create_symlink(&Utf8PathBuf::from("/etc/hosts"), &dir.join("hosts.md"))
                .map_err(Failure::from)?;
        } else if *extra == Some("one") || *extra == Some("two") {
            fs::write_text(&dir.join("which.md"), extra.unwrap_or_default())
                .map_err(Failure::from)?;
        } else if let Some(body) = extra {
            fs::write_text(&dir.join("rules.md"), body).map_err(Failure::from)?;
        }
    }
    let result = std::process::Command::new("tar")
        .args(["czf", "-", "-C", root.as_str(), name])
        .output()
        .map_err(|error| Failure::failed("test.tar", error.to_string()))?;
    if !result.status.success() {
        return Err(Failure::failed("test.tar", "could not make test tarball"));
    }
    Ok(result.stdout)
}

#[allow(dead_code)]
pub(super) fn external() -> ExternalRef {
    ExternalRef {
        repo: "owner/toolkit".to_owned(),
        path: "skills/lint".to_owned(),
        git_ref: "HEAD".to_owned(),
        sha: Some(OLD.to_owned()),
        categories: Vec::new(),
    }
}

pub(super) fn write_skill(layout: &GlobalLayout, id: &str, text: &str) {
    fs::ensure_dir(&layout.skill(id)).unwrap();
    fs::write_text(&layout.skill(id).join("SKILL.md"), &skill_text(id, text)).unwrap();
}

/// A bare repository two machines can be linked to.
pub(super) fn bare(root: &Utf8Path) -> Utf8PathBuf {
    let remote = root.join("remote.git");
    crate::test_support::git(
        root,
        &["init", "--bare", "--initial-branch=main", remote.as_str()],
    );
    remote
}

/// Put a commit of exactly `entries` (mode, path, text) on `main` of a bare
/// repository, also one that no disk could check out.
pub(super) fn commit_to(remote: &Utf8Path, entries: &[(&str, &str, &str)]) {
    let (_guard, root) = canonical_temp_dir();
    let index = root.join("index");
    let git = |args: &[&str], input: &str| {
        let text = root.join("input");
        fs::write_text(&text, input).unwrap();
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_DIR", remote.as_str())
            .env("GIT_INDEX_FILE", index.as_str())
            .stdin(std::fs::File::open(&text).unwrap())
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    for (mode, path, text) in entries {
        let blob = git(&["hash-object", "-w", "--stdin"], text);
        let entry = format!("{mode},{blob},{path}");
        git(&["update-index", "--add", "--cacheinfo", &entry], "");
    }
    let tree = git(&["write-tree"], "");
    let parent = git(
        &["for-each-ref", "--format=%(objectname)", "refs/heads/main"],
        "",
    );
    let mut args = vec!["commit-tree", tree.as_str(), "-m", "from elsewhere"];
    if !parent.is_empty() {
        args.extend(["-p", parent.as_str()]);
    }
    let commit = git(&args, "");
    git(&["update-ref", "refs/heads/main", &commit], "");
}

/// Run a command a message suggests, exactly as it is written.
pub(super) fn paste(command: &str) {
    let out = std::process::Command::new("sh")
        .args(["-c", command])
        .output()
        .unwrap();
    assert!(out.status.success(), "{command}: {out:?}");
}

/// A skill's `SKILL.md`, as [`write_skill`] writes it.
pub(super) fn skill_text(id: &str, text: &str) -> String {
    format!("---\nname: {id}\ndescription: {id}\n---\n\n{text}\n")
}

type Step = Box<dyn Fn(&str, usize) + Send + Sync>;

/// A progress line that acts in the middle of a command: `act` gets each
/// step's text, or `clear`, and how many times that text came before, plus one.
pub(super) struct Hook {
    seen: Mutex<Vec<String>>,
    act: Step,
}

impl Hook {
    pub(super) fn ctx(ctx: &Ctx, act: impl Fn(&str, usize) + Send + Sync + 'static) -> Ctx {
        ctx.clone().with_progress(Arc::new(Self {
            seen: Mutex::new(Vec::new()),
            act: Box::new(act),
        }))
    }

    fn record(&self, message: &str) {
        let count = {
            let mut seen = self.seen.lock().unwrap();
            seen.push(message.to_owned());
            seen.iter().filter(|known| *known == message).count()
        };
        (self.act)(message, count);
    }
}

impl fmt::Debug for Hook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hook")
    }
}

impl Progress for Hook {
    fn step(&self, message: &str) {
        self.record(message);
    }

    fn clear(&self) {
        self.record("clear");
    }
}
