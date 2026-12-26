//! Files that several repos share.

use super::usage::observe;
use super::*;

const IMPORT: &str = "@../../../../shared/rules.md\n";

/// A hall with the repos `api` and `web`.
fn two_repos() -> Fixture {
    let fixture = Fixture::new("claude-code");
    let path = fixture.root.join("ivar.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["repos"] = json!([
        {"name": "api", "url": "https://example.invalid/api.git", "default_branch": "main"},
        {"name": "web", "url": "https://example.invalid/web.git", "default_branch": "main"}
    ]);
    fixture.write(&path, &manifest.to_string());
    fixture
}

fn worktree(fixture: &Fixture, repo: &str) -> Utf8PathBuf {
    fixture.root.join(".ivar/repos").join(repo).join("main")
}

#[test]
fn a_file_two_repos_import_shows_in_both_and_is_not_a_duplicate() {
    let fixture = two_repos();
    fixture.write(&fixture.root.join("shared/rules.md"), "Run tests.\n");
    for repo in ["api", "web"] {
        fixture.write(&worktree(&fixture, repo).join("CLAUDE.md"), IMPORT);
    }
    let first = "instruction:api/CLAUDE.md@../../../../shared/rules.md";
    let second = "instruction:web/CLAUDE.md@../../../../shared/rules.md";

    let human = fixture.run(&["context", "inspect", "--detail"]);
    let text = String::from_utf8_lossy(&human.stdout).into_owned();
    let row = text
        .lines()
        .find(|line| line.contains(second))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        row.trim_end_matches([' ', '|', '│'])
            .ends_with(&format!("same file as {first}")),
        "{row}"
    );

    let inspect = fixture.run(&["--json", "context", "inspect", "--detail"]);
    let inspect: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    let source = inspect["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == second)
        .unwrap_or_else(|| panic!("{inspect}"));
    assert_eq!(source["counted"], false);
    assert_eq!(source["derived_from"], first);
    assert!(source.get("same_file_as").is_none(), "{source}");

    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        findings(&doctor, "context.duplicate").is_empty(),
        "{doctor}"
    );
}

#[test]
fn a_missing_import_of_hall_md_is_an_error() {
    let fixture = two_repos();
    let hall_md = fixture.root.join("HALL.md");
    let text = std::fs::read_to_string(&hall_md).unwrap();
    fixture.write(&hall_md, &format!("{text}\n@rules/hall.md\n"));

    let (status, doctor) = fixture.doctor(&[]);

    let broken = findings(&doctor, "context.reference_broken");
    assert_eq!(broken.len(), 1, "{doctor}");
    assert_eq!(broken[0]["severity"], "error", "{doctor}");
    assert_eq!(status, 1, "{doctor}");

    fixture.write(&fixture.root.join("rules/hall.md"), "Hall rules.\n");
    let (_, doctor) = fixture.doctor(&[]);

    assert!(
        findings(&doctor, "context.reference_broken").is_empty(),
        "{doctor}"
    );
}

#[cfg(unix)]
#[test]
fn using_a_shared_skill_through_one_repo_uses_it_in_all() {
    let fixture = two_repos();
    fixture.write(&fixture.root.join("shared/review/SKILL.md"), SKILL);
    for repo in ["api", "web"] {
        let skills = worktree(&fixture, repo).join(".claude/skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::os::unix::fs::symlink(fixture.root.join("shared/review"), skills.join("review"))
            .unwrap();
    }
    let unused = |doctor: &Value| {
        findings(doctor, "context.unused")
            .iter()
            .filter(|f| f["subject"].as_str().unwrap().contains("/review/"))
            .count()
    };
    observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);
    let (_, doctor) = fixture.doctor(&[]);
    assert_eq!(unused(&doctor), 1, "{doctor}");

    let path = worktree(&fixture, "web").join(".claude/skills/review/SKILL.md");
    observe(
        &fixture,
        10,
        1,
        &json!({"tool": "Read", "path": path}).to_string(),
    );
    let (_, doctor) = fixture.doctor(&[]);
    assert_eq!(unused(&doctor), 0, "{doctor}");
}

#[cfg(unix)]
#[test]
fn a_linked_skill_and_its_copy_are_one_unit_in_either_dir() {
    for (linked, copied) in [(".claude", ".agents"), (".agents", ".claude")] {
        let fixture = two_repos();
        fixture.write(&fixture.root.join("shared/review/SKILL.md"), SKILL);
        for repo in ["api", "web"] {
            let skills = worktree(&fixture, repo).join(linked).join("skills");
            std::fs::create_dir_all(&skills).unwrap();
            std::os::unix::fs::symlink(fixture.root.join("shared/review"), skills.join("review"))
                .unwrap();
        }
        let copy = worktree(&fixture, "web")
            .join(copied)
            .join("skills/review/SKILL.md");
        fixture.write(&copy, SKILL);
        let unused = |doctor: &Value| {
            findings(doctor, "context.unused")
                .iter()
                .filter(|f| f["subject"].as_str().unwrap().contains("/review/"))
                .count()
        };
        observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);
        let (_, doctor) = fixture.doctor(&[]);
        assert_eq!(unused(&doctor), 1, "{linked}: {doctor}");

        observe(
            &fixture,
            10,
            1,
            &json!({"tool": "Read", "path": copy}).to_string(),
        );
        let (_, doctor) = fixture.doctor(&[]);
        assert_eq!(unused(&doctor), 0, "{linked}: {doctor}");
    }
}

#[cfg(unix)]
#[test]
fn a_hook_naming_one_path_of_a_shared_skill_injects_it_in_all() {
    for named in ["api", "web"] {
        let fixture = two_repos();
        fixture.write(&fixture.root.join("shared/review/SKILL.md"), SKILL);
        for repo in ["api", "web"] {
            let skills = worktree(&fixture, repo).join(".claude/skills");
            std::fs::create_dir_all(&skills).unwrap();
            std::os::unix::fs::symlink(fixture.root.join("shared/review"), skills.join("review"))
                .unwrap();
        }
        let command = format!(
            "cat $CLAUDE_PROJECT_DIR/.ivar/repos/{named}/main/.claude/skills/review/SKILL.md"
        );
        fixture.write(
            &fixture.root.join(".claude/settings.json"),
            &json!({"hooks": {"SessionStart": [{"hooks": [{
                "type": "command", "command": command
            }]}]}})
            .to_string(),
        );
        observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);

        let (_, doctor) = fixture.doctor(&[]);

        assert!(
            !findings(&doctor, "context.unused")
                .iter()
                .any(|f| f["subject"].as_str().unwrap().contains("/review/")),
            "{named}: {doctor}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_shared_instruction_file_overlaps_in_every_repo_that_loads_it() {
    let fixture = two_repos();
    fixture.write(&fixture.root.join("shared/AGENTS.md"), "Run tests.\n");
    for repo in ["api", "web"] {
        std::fs::create_dir_all(worktree(&fixture, repo)).unwrap();
        std::os::unix::fs::symlink(
            fixture.root.join("shared/AGENTS.md"),
            worktree(&fixture, repo).join("AGENTS.md"),
        )
        .unwrap();
    }
    fixture.write(&worktree(&fixture, "web").join("CLAUDE.md"), "Use tabs.\n");

    let (_, doctor) = fixture.doctor(&[]);

    let overlaps = findings(&doctor, "context.scope_overlap");
    assert!(
        overlaps
            .iter()
            .any(|f| f["subject"] == "repo:web/instruction"),
        "{doctor}"
    );
}

#[test]
fn each_repo_has_a_row_that_includes_the_files_it_shares() {
    let fixture = two_repos();
    let inspect = |args: &[&str]| {
        let out = fixture.run(&[&["context", "inspect"], args].concat());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let json = || -> Value {
        let out = fixture.run(&["--json", "context", "inspect"]);
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let text = inspect(&[]);
    assert!(!text.contains("REPO"), "{text}");
    let empty = json();
    assert!(empty.get("by_repo").is_none(), "{empty}");

    let shared = "Run the tests\n";
    fixture.write(&fixture.root.join("shared/rules.md"), shared);
    for repo in ["api", "web"] {
        fixture.write(&worktree(&fixture, repo).join("CLAUDE.md"), IMPORT);
    }
    let own = IMPORT.len() as u64;
    let shared = shared.len() as u64;

    let report = json();
    let rows: Vec<_> = report["by_repo"]
        .as_array()
        .unwrap_or_else(|| panic!("{report}"))
        .iter()
        .map(|r| {
            (
                r["repo"].as_str().unwrap(),
                r["sources"].as_u64().unwrap(),
                r["bytes"].as_u64().unwrap(),
                r["on_demand"]["bytes"].as_u64().unwrap(),
                r["shared_bytes"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("api", 2, 0, own + shared, shared),
            ("web", 2, 0, own + shared, shared)
        ]
    );
    let instruction = report["by_class"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["class"] == "instruction")
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(instruction["on_demand"]["bytes"], 2 * own + shared);

    let text = inspect(&[]);
    let header = text
        .lines()
        .map(|line| line.trim_matches([' ', '|', '│']))
        .find(|line| line.starts_with("REPO"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        header.ends_with("SHARED (BYTES)") && header.contains("ON USE (BYTES)"),
        "{header}"
    );
    let filtered = inspect(&["--class", "skill"]);
    assert!(!filtered.contains("REPO"), "{filtered}");
}

#[test]
fn files_that_almost_match_are_one_suppressible_info_finding() {
    let fixture = two_repos();
    let rules: String = (1..=20).map(|n| format!("- Rule {n}.\n")).collect();
    for (repo, extra) in [("api", ""), ("web", "- Only web.\n")] {
        fixture.write(&worktree(&fixture, repo).join("CLAUDE.md"), "@rules.md\n");
        fixture.write(
            &worktree(&fixture, repo).join("rules.md"),
            &format!("{rules}{extra}"),
        );
    }

    let (_, doctor) = fixture.doctor(&[]);

    let found = findings(&doctor, "context.near_duplicate");
    assert_eq!(found.len(), 1, "{doctor}");
    let finding = found[0];
    assert_eq!(finding["severity"], "info");
    assert_eq!(finding["suppressible"], true);
    assert_eq!(
        finding["evidence"]["numbers"],
        json!({"sources": 2, "shared_percent": 95})
    );
    assert!(!finding.to_string().contains("Rule 1"), "{finding}");

    fixture.configure_context(&json!({"suppressions": [{
        "code": "context.near_duplicate",
        "scope": "instruction:api/CLAUDE.md@rules.md",
        "reason": "each repo owns its rules"
    }]}));
    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        findings(&doctor, "context.near_duplicate").is_empty(),
        "{doctor}"
    );
}
