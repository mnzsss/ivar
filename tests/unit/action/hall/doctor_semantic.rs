//! `ivar doctor --semantic` against a fake agent: hypotheses with a
//! confidence, the cache, the unavailable paths and what is never touched.

use std::time::Duration;

use super::*;
use crate::action::agent::run::{HostDeps, ToolCheck};
use crate::action::hall::doctor::{SemanticEnv, doctor_on};
use crate::domain::finding::{Confidence, Finding, Severity};

#[path = "doctor_semantic_rotation.rs"]
mod rotation;

const OLD: &str = "docs/memory/decision/use-sqlite.md";
const NEW: &str = "docs/memory/decision/use-postgres.md";
const OLD_ID: &str = "memory:docs/memory/decision/use-sqlite.md";
const NEW_ID: &str = "memory:docs/memory/decision/use-postgres.md";
const OLD_BODY: &str = "---\ntitle: Use SQLite\n---\n# Use SQLite\n\nWe store everything in SQLite, purple-elephant.\n";
const NEW_BODY: &str = "---\ntitle: Use Postgres\n---\n# Use Postgres\n\nWe moved to Postgres.\n";

/// A claude that records its prompt and run count and prints `response.json`.
struct Agent {
    bin: Utf8PathBuf,
    home: Utf8PathBuf,
}

impl Agent {
    fn install(root: &Utf8Path, response: &str) -> Self {
        let dir = root.parent().unwrap();
        let bin = dir.join("agent-bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = |name: &str, text: String| {
            crate::test_support::write_executable(&bin.join(name), &text);
        };
        script(
            "sandbox",
            "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n"
                .to_owned(),
        );
        script(
            "claude",
            format!(
                "#!/bin/sh\nfor last; do :; done\nprintf '%s' \"$last\" > '{bin}/prompt.txt'\necho x >> '{bin}/runs.txt'\ncat '{bin}/response.json'\n"
            ),
        );
        let home = dir.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/.credentials.json"), "{\"token\":\"x\"}").unwrap();
        let agent = Self { bin, home };
        agent.respond(response);
        agent
    }

    fn respond(&self, text: &str) {
        std::fs::write(self.bin.join("response.json"), text).unwrap();
    }

    fn host(&self) -> Result<HostDeps, Failure> {
        let path = format!("{}:{}", self.bin, std::env::var("PATH").unwrap());
        Ok(HostDeps {
            launcher: self.bin.join("sandbox"),
            home: self.home.clone(),
            parent_env: vec![
                ("PATH".to_owned(), path),
                ("HOME".to_owned(), self.home.to_string()),
            ],
            landlock: true,
            tool_check: |_, _, _| ToolCheck::Ready,
        })
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.bin.join("runs.txt")).map_or(0, |t| t.lines().count())
    }

    fn prompt(&self) -> String {
        std::fs::read_to_string(self.bin.join("prompt.txt")).unwrap()
    }

    fn doctor(&self, root: &Utf8Path, input: &DoctorInput) -> DoctorOutcome {
        doctor_on(
            &Ctx::new(root.to_path_buf()),
            input,
            &GhLookup,
            &SemanticEnv {
                host: &|| self.host(),
                timeout: Duration::from_secs(30),
            },
        )
        .unwrap()
        .value
    }
}

fn semantic() -> DoctorInput {
    DoctorInput {
        semantic: true,
        ..DoctorInput::default()
    }
}

fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_with_repo();
    for (path, body) in [(OLD, OLD_BODY), (NEW, NEW_BODY)] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), body).unwrap();
    }
    (guard, root)
}

fn response(findings: &str, proposals: &str) -> String {
    format!(r#"{{"schema_version":1,"findings":[{findings}],"proposals":[{proposals}]}}"#)
}

fn stale_and_conflict() -> String {
    response(
        &format!(
            r#"{{"code":"context.stale_semantic","source_ids":["{OLD_ID}","{NEW_ID}"],"confidence":"high","action":"Record the newer decision."}},
               {{"code":"context.conflict","source_ids":["{OLD_ID}","{NEW_ID}"],"confidence":"low","action":"Pick one."}}"#
        ),
        &format!(
            r#"{{"schema_version":1,"id":"x","layer":"deterministic","origin":{{"path":"{OLD}","source":"{OLD_ID}"}},"destination":{{"path":"{OLD}","source":"{OLD_ID}","kind":"memory","exists":true}},"reason":"superseded","evidence":["context.stale_semantic","{OLD_ID}"],"edit":"--- a/{OLD}\n+++ b/{OLD}\n@@ -1 +0,0 @@\n-x\n","sources":[{{"path":"{OLD}","sha256":"ab"}}],"applicable":true,"created_at":"x"}}"#
        ),
    )
}

fn semantic_findings(outcome: &DoctorOutcome) -> Vec<&Finding> {
    outcome
        .findings
        .iter()
        .filter(|f| f.is_hypothesis())
        .collect()
}

fn human(outcome: &DoctorOutcome) -> String {
    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn findings_are_warning_hypotheses_with_a_confidence_and_nothing_is_changed() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());

    let outcome = agent.doctor(&root, &semantic());

    let found = semantic_findings(&outcome);
    let codes: Vec<_> = found.iter().map(|f| f.code).collect();
    assert_eq!(codes, ["context.conflict", "context.stale_semantic"]);
    for finding in &found {
        assert_eq!(finding.severity, Severity::Warning);
        assert!(finding.confidence.is_some());
    }
    assert_eq!(found[0].confidence, Some(Confidence::Low));
    assert_eq!(found[1].confidence, Some(Confidence::High));
    let text = human(&outcome);
    assert!(text.contains("hypothesis: context.conflict"), "{text}");
    assert!(text.contains("(confidence: low)"), "{text}");
    assert!(text.contains("(confidence: high)"), "{text}");
    assert!(text.contains("unresolved"), "{text}");
    assert!(!text.contains("cached"), "{text}");
    // Nothing was edited or deleted, the superseded decision included.
    assert_eq!(std::fs::read_to_string(root.join(OLD)).unwrap(), OLD_BODY);
    assert_eq!(std::fs::read_to_string(root.join(NEW)).unwrap(), NEW_BODY);
    // The exit code follows the existing rules: a warning fails only
    // `--strict`, and an error of the hall fails both with or without them.
    let plain = agent.doctor(&root, &DoctorInput::default());
    assert_eq!(outcome.exit_code(false), plain.exit_code(false));
    assert_eq!(outcome.exit_code(true), 1);
    assert_eq!(outcome.summary.warning, plain.summary.warning + 2);
    assert_eq!(outcome.summary.error, plain.summary.error);
}

#[test]
fn selection_advice_reaches_optimize_without_editing_the_skill() {
    let (_guard, root) = hall();
    let dir = root.join(".ivar/skills/release");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("SKILL.md");
    let body = "---\nname: release\ndescription: Write release notes\n---\n";
    std::fs::write(&path, body).unwrap();
    let raw = r#"{"code":"context.skill_generic","source_ids":["skill:.ivar/skills/release/SKILL.md"],"confidence":"medium","action":"Use write-release-notes."}"#;
    let agent = Agent::install(&root, &response(raw, ""));
    let out = agent.doctor(&root, &semantic());
    assert!(
        semantic_findings(&out)
            .iter()
            .any(|f| f.code == "context.skill_generic")
    );
    let report =
        crate::action::context::optimize::run(&Ctx::new(root), &Default::default()).unwrap();
    let advice = report
        .value
        .proposals
        .iter()
        .find(|p| p.evidence.iter().any(|id| id == "context.skill_generic"))
        .unwrap();
    assert!(!advice.applicable && advice.edit.is_none());
    assert!(advice.reason.contains("write-release-notes"));
    assert!(advice.reason.contains("historical task references"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), body);
}

#[test]
fn a_proposal_for_a_superseded_decision_is_saved_as_a_recommendation() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());

    let outcome = agent.doctor(&root, &semantic());

    let layout = Layout::at(root.clone());
    let (stored, _) = crate::store::context_proposals::list(&layout).unwrap();
    assert_eq!(stored.len(), 1);
    let proposal = &stored[0];
    assert_eq!(
        proposal.layer,
        crate::domain::context::proposal::Layer::Semantic
    );
    assert_eq!(proposal.schema_version, 1);
    assert!(
        !proposal.applicable && proposal.edit.is_none(),
        "{proposal:?}"
    );
    assert_eq!(
        outcome.semantic.as_ref().unwrap().proposals,
        vec![proposal.id.clone()]
    );
}

#[test]
fn a_proposal_that_names_no_source_is_dropped_and_counted() {
    let (_guard, root) = hall();
    let proposal = format!(
        r#"{{"schema_version":1,"id":"x","layer":"semantic","origin":{{"path":"{OLD}"}},"destination":{{"path":"{OLD}","kind":"memory","exists":true}},"reason":"why","evidence":[],"sources":[],"applicable":false,"created_at":"x"}}"#
    );
    let agent = Agent::install(&root, &response("", &proposal));

    let outcome = agent.doctor(&root, &semantic());

    let status = outcome.semantic.as_ref().unwrap();
    assert_eq!((status.proposals.len(), status.dropped), (0, 1));
    let (stored, _) = crate::store::context_proposals::list(&Layout::at(root)).unwrap();
    assert!(stored.is_empty(), "{stored:?}");
}

#[test]
fn the_agent_is_sent_the_skill_and_the_canonical_sources_and_no_derived_copy() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &response("", ""));

    agent.doctor(&root, &semantic());

    let prompt = agent.prompt();
    assert!(
        prompt.contains("# ivar-audit-context-rules"),
        "the skill is in the prompt"
    );
    assert!(prompt.contains(&format!("## {OLD_ID}")));
    assert!(prompt.contains("purple-elephant"));
    assert!(prompt.contains("role: policy"), "policy is read-only input");
    // The generated aliases are copies of HALL.md.
    assert!(!prompt.contains("## instruction:AGENTS.md\n"), "{prompt}");
    assert!(!prompt.contains("## instruction:CLAUDE.md\n"), "{prompt}");
}

#[test]
fn an_unchanged_set_of_sources_is_not_sent_again_and_is_marked_cached() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());

    let first = agent.doctor(&root, &semantic());
    assert_eq!(agent.runs(), 1);
    let second = agent.doctor(&root, &semantic());

    assert_eq!(agent.runs(), 1, "the agent ran again on unchanged sources");
    let status = second.semantic.as_ref().unwrap();
    assert!(status.cached());
    assert_eq!(semantic_findings(&second).len(), 2);
    assert!(human(&second).contains("confidence: high, cached"));
    // Same findings as the run that made them.
    let ids = |o: &DoctorOutcome| {
        semantic_findings(o)
            .iter()
            .map(|f| (f.code, f.subject.clone(), f.confidence))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ids(&second));

    // One changed byte is a new key.
    std::fs::write(root.join(NEW), format!("{NEW_BODY}more\n")).unwrap();
    let third = agent.doctor(&root, &semantic());
    assert_eq!(agent.runs(), 2);
    assert!(!third.semantic.as_ref().unwrap().cached());
}

#[test]
fn the_cache_keeps_codes_ids_severity_and_confidence_and_no_text() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());
    agent.doctor(&root, &semantic());

    let cache = std::fs::read_to_string(root.join(".ivar/context/semantic-cache.json")).unwrap();
    for needle in ["context.conflict", OLD_ID, "warning", "high"] {
        assert!(cache.contains(needle), "{needle}: {cache}");
    }
    for leaked in ["purple-elephant", "Record the newer decision", "Pick one"] {
        assert!(!cache.contains(leaked), "{leaked}: {cache}");
    }
    // `ivar context forget` with no flag deletes it.
    let report = crate::action::context::forget::run(
        &Ctx::new(root.clone()),
        &crate::action::context::forget::ForgetInput::default(),
    )
    .unwrap()
    .value;
    assert!(report.semantic_cache);
    assert!(!root.join(".ivar/context/semantic-cache.json").exists());
}

#[test]
fn a_response_that_is_not_valid_is_unavailable_never_clean_and_keeps_the_exit_code() {
    let (_guard, root) = hall();
    let plain = Agent::install(&root, "").doctor(&root, &DoctorInput::default());
    for bad in [
        "not json",
        r#"{"schema_version":2,"findings":[]}"#,
        r#"{"findings":[]}"#,
    ] {
        let agent = Agent::install(&root, bad);
        let outcome = agent.doctor(&root, &semantic());

        let status = outcome.semantic.as_ref().unwrap();
        assert!(!status.evaluated(), "{bad}");
        assert!(semantic_findings(&outcome).is_empty());
        let text = human(&outcome);
        assert!(text.contains("semantic analysis unavailable: "), "{text}");
        assert!(!text.contains("No problems found in") || text.contains("deterministic checks"));
        for strict in [false, true] {
            assert_eq!(outcome.exit_code(strict), plain.exit_code(strict), "{bad}");
        }
        assert!(!root.join(".ivar/context/semantic-cache.json").exists());
    }
}

#[test]
fn an_agent_that_fails_is_unavailable() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, "");
    std::fs::write(agent.bin.join("claude"), "#!/bin/sh\nexit 3\n").unwrap();

    let outcome = agent.doctor(&root, &semantic());

    let reason = outcome.semantic.as_ref().unwrap().reason.clone().unwrap();
    assert!(reason.starts_with("ivar-audit-context-rules "), "{reason}");
    assert!(semantic_findings(&outcome).is_empty());
}

#[test]
fn without_an_agent_tool_nothing_is_read_or_sent() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(layout.manifest()).unwrap()).unwrap();
    drop(manifest);
    value["providers"] = serde_json::json!({"available": ["codex"], "default": "codex"});
    std::fs::write(layout.manifest(), serde_json::to_string(&value).unwrap()).unwrap();

    let outcome = agent.doctor(&root, &semantic());

    assert_eq!(agent.runs(), 0);
    assert!(
        human(&outcome).contains("semantic analysis unavailable: none of the hall's providers"),
        "{}",
        human(&outcome)
    );
}

#[test]
fn plain_doctor_never_runs_the_agent_and_its_output_does_not_change() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());

    let outcome = agent.doctor(&root, &DoctorInput::default());

    assert_eq!(agent.runs(), 0);
    assert!(outcome.semantic.is_none());
    let json = serde_json::to_value(&outcome).unwrap();
    assert!(json.get("semantic").is_none());
    assert!(
        outcome
            .findings
            .iter()
            .all(|f| serde_json::to_value(f).unwrap().get("confidence").is_none())
    );
    assert!(!human(&outcome).contains("hypothesis"));
}

#[test]
fn a_finding_citing_a_made_up_source_is_dropped_and_counted() {
    let (_guard, root) = hall();
    let ghost = format!(
        r#"{{"code":"context.conflict","source_ids":["{OLD_ID}","instruction:ghost.md"],"confidence":"high","action":""}}"#
    );
    let agent = Agent::install(&root, &response(&ghost, ""));

    let outcome = agent.doctor(&root, &semantic());

    assert!(semantic_findings(&outcome).is_empty());
    assert_eq!(outcome.semantic.as_ref().unwrap().dropped, 1);
}

#[test]
fn a_hall_can_suppress_a_semantic_finding_and_an_idle_suppression_is_not_unused() {
    let (_guard, root) = hall();
    let layout = Layout::at(root.clone());
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(layout.manifest()).unwrap()).unwrap();
    let subject = format!("{NEW_ID},{OLD_ID}");
    value["context"] = serde_json::json!({"suppressions": [
        {"code": "context.conflict", "scope": subject, "reason": "known, tracked elsewhere"}
    ]});
    std::fs::write(layout.manifest(), serde_json::to_string(&value).unwrap()).unwrap();
    let agent = Agent::install(&root, &stale_and_conflict());

    // A plain run never evaluates the code, so the entry is not unused.
    let plain = agent.doctor(&root, &DoctorInput::default());
    assert!(
        plain
            .findings
            .iter()
            .all(|f| f.code != "context.suppression_unused"),
        "{:?}",
        plain.findings
    );

    let outcome = agent.doctor(&root, &semantic());
    let codes: Vec<_> = semantic_findings(&outcome).iter().map(|f| f.code).collect();
    assert_eq!(codes, ["context.stale_semantic"]);
    assert_eq!(outcome.suppressed.len(), 1);
}

#[test]
fn semantic_findings_enter_the_history_as_ids_and_a_plain_run_cannot_call_them_resolved() {
    let (_guard, root) = hall();
    let agent = Agent::install(&root, &stale_and_conflict());
    let layout = Layout::at(root.clone());
    crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    agent.doctor(&root, &semantic());

    let since = DoctorInput {
        since: Some("last".to_owned()),
        ..DoctorInput::default()
    };
    let outcome = agent.doctor(&root, &since);

    let report = outcome
        .since
        .as_ref()
        .filter(|s| s.baseline.is_some())
        .unwrap();
    assert!(
        report
            .resolved
            .iter()
            .all(|k| !k.code.starts_with("context.conflict"))
    );
    assert!(
        report
            .not_evaluable
            .iter()
            .any(|k| k.code == "context.conflict")
    );
}

#[cfg(unix)]
#[test]
fn a_repo_file_linked_from_above_the_hall_is_sent_once() {
    let (_guard, root) = hall();
    let text = "Deploy on Fridays, orange-giraffe.\n";
    let file = root.join(".ivar/repos/api/main/CLAUDE.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    std::os::unix::fs::symlink(&file, root.parent().unwrap().join("CLAUDE.md")).unwrap();
    let agent = Agent::install(&root, &response("", ""));

    agent.doctor(&root, &semantic());

    let prompt = agent.prompt();
    assert!(
        prompt.contains("## instruction:api/CLAUDE.md\n"),
        "{prompt}"
    );
    assert_eq!(prompt.matches(text).count(), 1, "{prompt}");
}
