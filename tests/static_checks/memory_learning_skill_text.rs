#![allow(clippy::unwrap_used)]

use ivar::domain::agent::spec::{Access, Runtime};
use ivar::harness::skills::{ShippedSkill, catalog};
use ivar::store::agent::{AgentFile, parse};
#[cfg(target_os = "linux")]
use std::process::{Command, Output};

fn skill(id: &str) -> ShippedSkill {
    *catalog().iter().find(|skill| skill.id == id).unwrap()
}

fn reference(name: &str) -> &'static str {
    skill("meditate-memory")
        .files
        .iter()
        .find(|file| file.path == name)
        .unwrap()
        .content
}

#[test]
fn memory_learning_ships_two_skills_and_a_local_weekly_agent() {
    assert!(
        skill("reflect-memory")
            .skill_md()
            .contains("current session")
    );
    assert!(
        skill("meditate-memory")
            .skill_md()
            .contains("across sessions")
    );
    let spec = parse(&AgentFile {
        name: "meditate-memory".into(),
        path: "agents/meditate-memory.md".into(),
        source: reference("references/periodic-agent.md").into(),
    })
    .unwrap();
    assert_eq!(spec.runtime, Runtime::Host);
    assert_eq!(spec.access, Access::Read);
    assert_eq!(spec.schedule().unwrap().on_calendar(), "Sun *-*-* 00:00:00");
    assert!(spec.write.is_empty() && spec.secrets.is_empty() && spec.notify.is_none());
    assert_eq!(spec.env.get("IVAR_MEDITATE_RECEIPT").unwrap(), "status");
    assert!(spec.catchup && !spec.sync_hall);
}

#[test]
#[cfg(target_os = "linux")]
fn shipped_report_state_reuses_evidence_after_expiry_retry_and_tool_change() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let helper = root.join("report-state.sh");
    let ids = root.join("ids");
    let draft = root.join("draft");
    let id = |c: &str| c.repeat(64);
    std::fs::write(&helper, reference("references/report-state.sh")).unwrap();
    std::fs::write(&ids, format!("{}\n{}\n", id("2"), id("1"))).unwrap();
    let command = |op: &str, snapshot: &str, tool: &str| {
        let mut cmd = Command::new("sh");
        cmd.arg(&helper)
            .arg(op)
            .arg(root)
            .arg(id(snapshot))
            .arg(&ids);
        if op == "publish" {
            cmd.arg(tool).arg(&draft);
        }
        cmd
    };
    let status = |output: Output| {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .split(['\t', '\n'])
            .next()
            .unwrap()
            .to_owned()
    };
    let check = |digest| status(command("check", digest, "").output().unwrap());
    assert_eq!(check("a"), "new");
    let dir = root.join(".ivar/agents/state/meditate-memory/codex/meditate-memory");
    assert!(!dir.exists());
    for body in ["", " \n\t\n"] {
        std::fs::write(&draft, body).unwrap();
        let result = command("publish", "a", "codex").output().unwrap();
        assert!(!result.status.success());
        assert!(!dir.exists());
    }
    std::fs::write(&draft, format!("event {}\n", id("3"))).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    assert_invalid_reports(
        &dir,
        &ids,
        || command("check", "a", "").output().unwrap(),
        || command("check", "b", "").output().unwrap(),
    );
    std::fs::write(dir.join(".report.interrupted"), "partial").unwrap();
    assert_eq!(
        status(command("publish", "a", "codex").output().unwrap()),
        "published"
    );
    assert_eq!(
        status(command("publish", "a", "claude").output().unwrap()),
        "existing"
    );
    std::fs::write(&ids, format!("{}\n", id("1"))).unwrap();
    assert_eq!(
        status(command("publish", "b", "codex").output().unwrap()),
        "seen"
    );
    assert!(!dir.join(format!("{}.md", id("b"))).exists());
    std::fs::write(&ids, format!("{}\n{}\n", id("1"), id("3"))).unwrap();
    assert_eq!(check("b"), "new");
    let mut outcomes = std::thread::scope(|scope| {
        let first = scope.spawn(|| status(command("publish", "b", "codex").output().unwrap()));
        let second = scope.spawn(|| status(command("publish", "b", "codex").output().unwrap()));
        [first.join().unwrap(), second.join().unwrap()]
    });
    outcomes.sort();
    assert_eq!(outcomes, ["existing", "published"]);
    // Root can still read mode 100, so exercise the refusal when enforced.
    {
        use std::os::unix::fs::PermissionsExt as _;
        let original = std::fs::metadata(&dir).unwrap().permissions();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o100)).unwrap();
        if std::fs::read_dir(&dir).is_err() {
            assert!(!command("check", "c", "").output().unwrap().status.success());
        }
        std::fs::set_permissions(&dir, original).unwrap();
    }
    let corrupt = dir.join(format!("{}.md", id("c")));
    std::fs::write(&corrupt, "incomplete").unwrap();
    assert!(!command("check", "c", "").output().unwrap().status.success());
    std::fs::remove_file(&corrupt).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&draft, &corrupt).unwrap();
        assert!(!command("check", "c", "").output().unwrap().status.success());
        std::fs::remove_file(&corrupt).unwrap();
        std::fs::remove_file(&ids).unwrap();
        std::os::unix::fs::symlink(&draft, &ids).unwrap();
        assert!(!command("check", "c", "").output().unwrap().status.success());
        std::fs::remove_file(&ids).unwrap();
    }
    std::fs::write(&ids, "invalid\n").unwrap();
    assert!(!command("check", "c", "").output().unwrap().status.success());
}

#[cfg(target_os = "linux")]
fn assert_invalid_reports(
    dir: &std::path::Path,
    ids: &std::path::Path,
    same: impl Fn() -> Output,
    other: impl Fn() -> Output,
) {
    let id = |c: &str| c.repeat(64);
    let incomplete = dir.join(format!("{}.md", id("a")));
    for body in ["", " \n\t\n"] {
        std::fs::write(
            &incomplete,
            format!(
                "# Meditate {}\nevent {}\nevent {}\n---\n{body}",
                id("a"),
                id("1"),
                id("2")
            ),
        )
        .unwrap();
        assert!(!same().status.success());
        std::fs::write(ids, format!("{}\n", id("1"))).unwrap();
        assert!(!other().status.success());
        std::fs::write(ids, format!("{}\n{}\n", id("2"), id("1"))).unwrap();
    }
    std::fs::write(
        &incomplete,
        format!(
            "# Meditate {}\nevent {}\nevent {}\nevent \n---\nbody",
            id("a"),
            id("1"),
            id("2")
        ),
    )
    .unwrap();
    assert!(!same().status.success());
    std::fs::remove_file(&incomplete).unwrap();
}
