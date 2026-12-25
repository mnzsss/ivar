#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt;
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::action::global::Change;
use crate::action::global::sync::{GlobalSync, Moved, sync};
use crate::action::skill::add::AddInput;
use crate::action::skill::create::CreateInput;
use crate::domain::skill::ExternalRef;
use crate::error::Failure;
use crate::infra::fs;
use crate::infra::progress::Progress;
use crate::store::layout::{GlobalLayout, Layout};
use crate::test_support::{canonical_temp_dir, seeded_hall};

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
            ("commit.gpgsign", "false"),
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

    /// Create a skill of the person's own, as `ivar skill create -g` does.
    pub(super) fn author(&self, id: &str) {
        crate::action::global::create(
            &self.ctx,
            &CreateInput {
                id: id.to_owned(),
                description: format!("Does {id}."),
                hall: false,
            },
        )
        .unwrap();
    }

    /// Where Claude Code finds the skill.
    pub(super) fn installed(&self, id: &str) -> Utf8PathBuf {
        self.home.join(".claude/skills").join(id)
    }

    /// Change a file the way an agent reaches it.
    pub(super) fn edit(&self, id: &str, file: &str, text: &str) {
        fs::write_text(&self.installed(id).join(file), text).unwrap();
    }

    /// From now on every ref leads to [`NEW`].
    pub(super) fn upstream_moves(&mut self) {
        self.ctx = self
            .ctx
            .clone()
            .with_commit_resolver(|_, _| Ok(NEW.to_owned()));
    }

    /// A hall that shares this home, with the skill `audit` of its own.
    pub(super) fn hall(&self) -> (tempfile::TempDir, Ctx) {
        let (guard, root) = seeded_hall();
        let audit = Layout::at(root.clone()).hall_skills().join("audit");
        fs::ensure_dir(&audit).unwrap();
        fs::write_text(
            &audit.join("SKILL.md"),
            "---\nname: audit\ndescription: Reviews code.\n---\n",
        )
        .unwrap();
        let ctx = Ctx::new(root)
            .with_home(Some(self.home.clone()))
            .with_commit_resolver(|_, _| Ok(OLD.to_owned()))
            .with_tarball_fetcher(tarball);
        (guard, ctx)
    }

    pub(super) fn reads(&self, id: &str) -> Option<String> {
        fs::read_text(&self.installed(id).join("SKILL.md"))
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
    pack(|base| {
        for (path, skill, extra) in definitions {
            let dir = if path.is_empty() {
                base.to_owned()
            } else {
                base.join(path)
            };
            upstream_skill(&dir, skill, commit);
            if *extra == Some("link") {
                fs::create_symlink(&Utf8PathBuf::from("/etc/hosts"), &dir.join("hosts.md"))
                    .unwrap();
            } else if *extra == Some("one") || *extra == Some("two") {
                fs::write_text(&dir.join("which.md"), extra.unwrap_or_default()).unwrap();
            } else if let Some(body) = extra {
                fs::write_text(&dir.join("rules.md"), body).unwrap();
            }
        }
    })
}

/// Write a skill as a repository holds it at `commit`.
pub(super) fn upstream_skill(dir: &Utf8Path, skill: &str, commit: &str) {
    fs::ensure_dir(dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {skill}\ndescription: from upstream\n---\n\n{skill} at {commit}\n"),
    )
    .unwrap();
}

/// The tarball of a repository that holds what `build` puts in it.
pub(super) fn pack(build: impl FnOnce(&Utf8Path)) -> Result<Vec<u8>, Failure> {
    let (_guard, root) = canonical_temp_dir();
    let name = "archive-root";
    let base = root.join(name);
    fs::ensure_dir(&base).map_err(Failure::from)?;
    build(&base);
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
            // A Mac would change how the accent of a path is written.
            .args(["-c", "core.precomposeunicode=false"])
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

/// Two machines linked to one empty repository.
pub(super) struct Pair {
    pub(super) _guard: tempfile::TempDir,
    pub(super) remote: Utf8PathBuf,
    pub(super) a: Machine,
    pub(super) b: Machine,
}

pub(super) fn pair() -> Pair {
    let (guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let (a, b) = (Machine::new(), Machine::new());
    a.link(&remote);
    b.link(&remote);
    Pair {
        _guard: guard,
        remote,
        a,
        b,
    }
}

pub(super) fn run(machine: &Machine) -> GlobalSync {
    sync(&machine.ctx).unwrap().value
}

pub(super) fn moves(items: &[(&str, Change)]) -> Moved {
    items.iter().map(|(id, c)| ((*id).to_owned(), *c)).collect()
}

/// Whether the disk that holds `dir` takes `a` and `A` for two names.
pub(super) fn separates_case(dir: &Utf8Path) -> bool {
    fs::write_text(&dir.join("case-probe"), "").unwrap();
    let separates = !fs::exists(&dir.join("CASE-PROBE")).unwrap();
    fs::remove_path(&dir.join("case-probe")).unwrap();
    separates
}

/// Whether the disk that holds `dir` takes the two ways to write `é` for two
/// names.
pub(super) fn separates_accents(dir: &Utf8Path) -> bool {
    fs::write_text(&dir.join("accent-\u{e9}"), "").unwrap();
    let separates = !fs::exists(&dir.join("accent-e\u{301}")).unwrap();
    fs::remove_path(&dir.join("accent-\u{e9}")).unwrap();
    separates
}
