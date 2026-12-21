//! Text checks over the shipped `ivar-execute-approved-plan` skill.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::shipped::shipped;

pub(crate) const ROUTING: &str = "skills/ivar-execute-approved-plan/references/model-routing.md";
const CODEX_CLI: &str = "skills/ivar-execute-approved-plan/references/codex-cli-review.md";
const WRITER_RECOVERY: &str = "skills/ivar-execute-approved-plan/references/writer-recovery.md";

/// The routing reference together with the runner and recovery references it links to.
pub(crate) fn routing_text() -> String {
    format!(
        "{}\n{}\n{}",
        shipped(ROUTING),
        shipped(CODEX_CLI),
        shipped(WRITER_RECOVERY)
    )
}

/// Shipped skill `ivar-execute-approved-plan` aligns with the execution run receipt lifecycle
/// and completion branching: starting the run in preparation, finishing before
/// completion, and branching to integrate for subfeatures or deliver for root features.
#[test]
fn ivar_execute_skill_contains_execute_start_and_finish_commands() {
    let skill_path = format!(
        "{}/src/harness/skills/ivar-execute-approved-plan/SKILL.md",
        env!("CARGO_MANIFEST_DIR")
    );
    let content = std::fs::read_to_string(skill_path).unwrap();

    assert!(
        content.contains("ivar feature execute start"),
        "skill must document starting the run receipt during preparation"
    );
    assert!(
        content.contains("ivar feature execute finish"),
        "skill must document finishing the run receipt before integration/delivery"
    );
    assert!(
        content.contains("ivar feature integrate"),
        "skill must document integrating subfeatures upon completion"
    );
    assert!(
        content.contains("ivar feature deliver"),
        "skill must document delivering root features upon completion"
    );
    assert!(
        content.contains("is_subfeature"),
        "skill must document branching on subfeature status"
    );
}

#[test]
fn ivar_execute_skill_finishes_the_run_with_a_report_and_outcome() {
    let skill_path = format!(
        "{}/src/harness/skills/ivar-execute-approved-plan/SKILL.md",
        env!("CARGO_MANIFEST_DIR")
    );
    let content = std::fs::read_to_string(skill_path).unwrap();

    assert!(
        content.contains("ivar feature execute finish <feature> --report-json <path> --outcome"),
        "skill must show the flags finish requires"
    );
    assert!(
        content.contains("ivar feature execute finish --print-schema"),
        "skill must point at the report schema"
    );
}

#[test]
fn ivar_execute_skill_delivers_root_features_through_the_deliver_skill() {
    let skill_path = format!(
        "{}/src/harness/skills/ivar-execute-approved-plan/SKILL.md",
        env!("CARGO_MANIFEST_DIR")
    );
    let content = std::fs::read_to_string(skill_path).unwrap();

    assert!(
        content.contains("Load the `ivar-deliver-feature` skill"),
        "root feature delivery must hand off to the ivar-deliver-feature skill"
    );
}

/// Wave progress goes into the run receipt; editing `plan.md` mid-run moves
/// its fingerprint and diverges the run.
#[test]
fn ivar_execute_skill_records_progress_through_execute_checkpoint_only() {
    let base = env!("CARGO_MANIFEST_DIR");
    let execute = std::fs::read_to_string(format!(
        "{base}/src/harness/skills/ivar-execute-approved-plan/SKILL.md"
    ))
    .unwrap();
    let plan = std::fs::read_to_string(format!(
        "{base}/src/harness/skills/ivar-plan-feature/SKILL.md"
    ))
    .unwrap();

    assert!(execute.contains("ivar feature execute checkpoint"));
    assert!(execute.contains("Never edit `plan.md` during a run"));
    for stale in [
        "records progress and deferred validation failures in `plan.md`",
        "record in plan.md",
        "record completed wave in plan.md",
        "for this wave in `plan.md`",
        "update `plan.md`",
    ] {
        assert!(
            !execute.contains(stale),
            "ivar-execute-approved-plan still says: {stale}"
        );
    }
    assert!(!plan.contains("marks each wave complete in"));
}

#[test]
fn execute_and_deliver_skills_forbid_ai_attribution() {
    for skill in ["ivar-execute-approved-plan", "ivar-deliver-feature"] {
        let source = format!(
            "{}/src/harness/skills/{skill}/SKILL.md",
            env!("CARGO_MANIFEST_DIR")
        );
        let body = std::fs::read_to_string(source).unwrap();
        assert!(
            body.contains("Never add AI attribution"),
            "{skill} should forbid AI attribution"
        );
    }
    let deliver = std::fs::read_to_string(format!(
        "{}/src/harness/skills/ivar-deliver-feature/SKILL.md",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    assert!(
        deliver.contains("deliver.ai_attribution"),
        "deliver should name the refusal code"
    );
}

#[test]
fn every_review_loop_in_execute_has_a_round_cap() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    assert!(
        !execute.contains("until 0 findings"),
        "goal mode must not demand zero smells"
    );
    assert!(
        execute.matches("at most").count() >= 2,
        "default and goal review loops both need a cap"
    );
    assert!(!execute.contains('┌'), "the diagram duplicates Phases 1-4");
    assert!(
        execute.contains("## Recovery"),
        "execute must document recovery"
    );
    for case in ["usage limit", "subagent", "CI fails after deliver"] {
        assert!(execute.contains(case), "recovery must cover: {case}");
    }
    assert!(
        shipped("skills/ivar-execute-approved-plan/references/subagent.md").contains("Design ref")
    );
}

#[test]
fn execute_recovery_covers_two_live_sessions() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    assert!(execute.contains("**Two live sessions on the feature:**"));
    assert!(execute.contains("`$IVAR_SESSION_ID`"));
}

#[test]
fn ivar_execute_skill_supports_explicit_feature_and_orchestrator_handoff() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");

    // Frontmatter argument-hint must take optional feature
    assert!(
        execute.contains("argument-hint: [feature] [plan-path] [--mode goal|default]"),
        "ivar-execute-approved-plan must declare [feature] in argument-hint"
    );

    // Phase 1.1 feature resolution & plan default
    assert!(
        execute.contains("Resolve the target feature from `$ARGUMENTS`"),
        "Phase 1.1 must resolve target feature from arguments with fallback"
    );
    assert!(
        execute.contains("`.ivar/features/<feature>/plan.md`"),
        "Phase 1.1 default plan must be relative to hall root"
    );

    // Phase 4.2 report path
    assert!(
        execute.contains(".tmp/<feature>-run-report.json"),
        "Phase 4.2 report filename must include feature name"
    );

    // Phase 4.4 hand-off branching for child-session vs parent orchestrator
    assert!(
        execute.contains("If this session belongs to the parent"),
        "Phase 4.4 must handle orchestrator returning control to ivar-coordinate-subfeatures"
    );
    assert!(
        execute.contains("Stop this session, then integrate from the parent session"),
        "Phase 4.4 must retain stop instruction when session belongs to child"
    );

    // Recovery detached session startup
    assert!(
        execute.contains("Root feature driven by `ivar-coordinate-subfeatures`"),
        "Phase 4.4 must return a parent Wave 0 run to the orchestrator"
    );
    assert!(
        execute.contains("ivar session start <feature> --detached"),
        "Recovery must instruct orchestrator to start detached child session"
    );
}

#[test]
fn execute_delegates_only_to_the_claude_provider_and_never_isolates_in_a_t3_worktree() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    assert!(execute.contains("`delegate_task`"));
    assert!(execute.contains("`claudeAgent`"));
    assert!(execute.contains("never set `isolation`"));
}

#[test]
fn workflow_routes_shipped_skills_through_the_same_dispatch_contract() {
    let planner = shipped("skills/ivar-plan-feature/SKILL.md");
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    assert!(planner.contains("model-routing.md") && planner.contains("`plan`"));
    assert!(execute.contains("model-routing.md") && execute.contains("`implementation`"));
    assert!(execute.contains("`code_review`"));
    for contract in [
        "ivar workflow resolve",
        "ivar workflow select",
        "ivar workflow record",
        "`delegate_task`",
        "`orchestrator_capabilities`",
        "`--terminal-json`",
        "`reasoningEffort`",
        "`effort`",
        "`cooling_down`",
        "`writer_busy`",
        "`task_failed`",
        "`providerInstanceId`",
        "`codex-cli`",
        "-s read-only",
        "model_reasoning_effort",
        "review_model",
        "parent_thread_id",
        "`stderr_errors`",
    ] {
        assert!(
            routing.contains(contract),
            "missing routing contract: {contract}"
        );
    }
    assert!(routing.contains("| `claude-code` | `claudeAgent` | `effort` |"));
    assert!(routing.contains("| `codex` | `codex` | `reasoningEffort` |"));
    assert!(routing.contains("| `opencode` | `opencode` | unsupported |"));
}

#[test]
fn routing_keeps_the_inherited_default_and_the_writer_and_review_gates() {
    let planner = shipped("skills/ivar-plan-feature/SKILL.md");
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    // The inherited branch keeps today's behavior in both entry points.
    assert!(execute.contains("`inherit`") && planner.contains("`inherit`"));
    assert!(execute.contains("never set `isolation`"));
    assert!(planner.contains("independently of its author"));
    // The configured plan author returns text; the planner writes the artifacts.
    assert!(routing.contains("`role: \"design\"`"));
    assert!(routing.contains("`role: \"implementation\"`"));
    assert!(routing.contains("`role: \"review\"`"));
    // A writer is only dispatched after its guard preflight and reservation.
    assert!(routing.contains("ivar guard"));
    assert!(routing.contains("not promoted"));
    assert!(routing.contains("no ivar session resolves from the cwd or the target path"));
    // Unverified and unguarded writers are refused, never dispatched.
    assert!(routing.contains("pair is refused"));
    assert!(routing.contains("dispatch it as a writer"));
    assert!(routing.contains("| refused |") && routing.contains("| unverified |"));
    assert!(routing.contains("`writer`") && routing.contains("`run_id`"));
    // The codex-cli reviewer pins the model on both axes and checks the rollout.
    assert!(routing.contains("-c review_model=<model>"));
    assert!(routing.contains("`source == {\"subagent\": \"review\"}`"));
    assert!(routing.contains("`sandbox_policy.type`"));
    assert!(routing.contains("`ERROR:`"));
}

#[test]
fn the_plan_skill_ships_its_own_copy_of_the_routing_reference() {
    let shipped_by = |id: &str, path: &str| {
        ivar::harness::skills::catalog()
            .iter()
            .find(|skill| skill.id == id)
            .and_then(|skill| skill.files.iter().find(|file| file.path == path))
            .map(|file| file.content)
    };
    for (path, source) in [
        ("references/model-routing.md", ROUTING),
        ("references/codex-cli-review.md", CODEX_CLI),
        ("references/writer-recovery.md", WRITER_RECOVERY),
    ] {
        let text = shipped(source);
        assert_eq!(shipped_by("plan-feature", path), Some(text.as_str()));
        assert_eq!(
            shipped_by("execute-approved-plan", path),
            Some(text.as_str())
        );
    }
    let planner = shipped("skills/ivar-plan-feature/SKILL.md");
    assert!(
        !planner.contains("../ivar-execute-approved-plan"),
        "a skill must work from its own bundled references"
    );
}

#[test]
fn routing_states_what_the_binary_enforces_and_how_an_attempt_closes() {
    let routing = routing_text();
    // The writer matrix is enforced by `select`, not left to the coordinator.
    assert!(routing.contains("`writer_unguarded`"));
    assert!(routing.contains("never selects a target whose"));
    // A codex-cli attempt is closed before the next candidate is selected, and
    // `succeeded` waits for the rollout.
    let evidence = routing
        .split("**Evidence, before `succeeded`.**")
        .nth(1)
        .expect("the codex-cli evidence section");
    let record = evidence
        .find("--outcome task_failed")
        .expect("closes the attempt");
    let attempted = evidence
        .find("add its index to `attempted`")
        .expect("reselects");
    assert!(record < attempted);
    assert!(routing.contains("codex-cli 0.179.0"));
    assert!(routing.contains("makes the candidate incompatible"));
    // Typed outcomes need an explicit scope from the harness.
    assert!(routing.contains("only when the harness"));
    // The resume file's shape is documented.
    for key in [
        "\"task\"",
        "\"attempt_token\"",
        "\"child_run_id\"",
        "\"child_thread_id\"",
    ] {
        assert!(routing.contains(key), "workflow-writers.json lacks {key}");
    }
}

#[test]
fn routing_recovers_a_writer_reservation_and_guards_the_codex_cli_preflight() {
    let routing = routing_text();
    // The reservation is persisted before dispatch and released by a recorded
    // cancel, never by deleting the state file.
    assert!(routing.contains("before any dispatch"));
    assert!(routing.contains("holder_attempt_token"));
    assert!(routing.contains("--outcome cancelled"));
    assert!(routing.contains("Never delete `state.json`"));
    // Landlock in an ivar session makes the rollout directory unwritable; the
    // preflight creates and removes a real file, never `test -w`.
    assert!(routing.contains("Landlock"));
    assert!(
        routing.contains("probe=\"$dir/.ivar-probe-$$\" && : > \"$probe\" && rm -f \"$probe\"")
    );
    assert!(routing.contains(
        "A coordinator launched by T3 is not under Landlock, so eligibility follows the probe, not the launch mode."
    ));
    assert!(!routing.contains("`test -w \"${CODEX_HOME"));
    // A writer is released only with evidence of its real outcome.
    for phrase in [
        "The first line of the `delegate_task` task text carries `attempt:<attempt_token>`.",
        "The `clientRequestId` is the attempt token.",
        "A reservation is released only with positive evidence that its writer is not running.",
        "Reconciliation runs at every run start (a new run, a resumed run and a `--restart`ed run), whatever the resolved policy says, by the coordinator recorded on the Run Receipt.",
        "Never reconcile while a dispatch may be in flight, and never from a second coordinator.",
        "When `child_thread_id` is null, the dispatch may have died before it was saved, and the child",
        "marker there first: the child threads of the previous coordinator (the session in `coordinators`",
        "`titleContains: \"attempt:<token>\"`, and `t3_thread_search` with the marker as the query (it skips",
        "subagent threads, so it complements the list). Ask the human only when none of these finds a child.",
        "- A child is found and still running or waiting: keep the reservation and wait for it.",
        "- A child is found and terminal: record its real terminal evidence with",
        "taken from its T3 activity, so a rate limit still starts its cooldown.",
        "Use `--outcome cancelled` only when that child was cancelled.",
        "- No child is found and the dispatch never returned: stop and ask the human. Do not auto-cancel.",
    ] {
        assert!(routing.contains(phrase), "routing lacks: {phrase}");
    }
    // `attempted` is per chain; a run resumed after `retry_at` starts empty.
    for phrase in [
        "`attempted` belongs to one dispatch attempt chain, the calls to `select` that follow one failed",
        "`retry_at`, start a new chain with an empty `attempted` list, so the cooled candidate is",
        "selectable again and `select` returns it with `probe: true`.",
    ] {
        assert!(routing.contains(phrase), "routing lacks: {phrase}");
    }
    // Reviewers diff against each repo's effective base.
    assert!(routing.contains("repos[].base"));
    assert!(!routing.contains("git diff <default branch>"));
}

#[test]
fn the_plan_policy_is_resolved_before_the_first_draft() {
    let planner = shipped("skills/ivar-plan-feature/SKILL.md");
    let resolve = planner
        .find("ivar workflow resolve --json")
        .expect("the planner resolves the policy");
    let phase_one = planner.find("## Phase 1").expect("phase 1");
    assert!(
        resolve < phase_one,
        "the policy is resolved in the prerequisites"
    );
    assert_eq!(planner.matches("configured `plan` author").count(), 3);
}

#[test]
fn routing_keeps_the_run_override_and_limits_the_fallback_promise() {
    let routing = routing_text();
    assert!(routing.contains("ivar workflow resolve --feature <feature> --json"));
    assert!(routing.contains("`override_run_id`"));
    assert!(routing.contains("A new run does not"));
    assert!(routing.contains("Only two failures are recognized as the provider's"));
    assert!(routing.contains("a Codex rate limit included, is"));
    assert!(routing.contains("blocks every model on that instance"));
    assert!(routing.contains("blocks only that model"));
}

/// The review criteria belong to every reviewer: only the dispatch varies with
/// the stage, so the Standards and Spec axes sit outside the `inherit` branch
/// and every non-inherit prompt is told to carry them.
#[test]
fn the_review_criteria_apply_to_every_reviewer_and_not_only_the_inherited_one() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    let codex = shipped(CODEX_CLI);
    let inherit = execute
        .find("A `code_review` stage that is `inherit`")
        .expect("the inherit branch");
    for criteria in [
        "- **Standards review:** repository standards, architecture and baseline smells, per repo.",
        "- **Spec review:** the implementation against `requirements.md` and `plan.md` across touched repos.",
        "Give both reviewers the same `Memory refs`.",
        "These criteria, the memory refs, the 3-round cap and the blocking rules below hold for every reviewer",
    ] {
        let at = execute
            .find(criteria)
            .unwrap_or_else(|| panic!("the skill lacks: {criteria}"));
        assert!(at < inherit, "`{criteria}` sits in the inherit-only branch");
    }
    assert!(
        execute.contains("each prompt carries its axis's criteria and the `Memory refs` above")
    );
    assert!(routing.contains("each prompt carries the\nskill's own Phase 3 criteria for its axis"));
    assert!(codex.contains("The axis prompt carries the same criteria as any other reviewer's"));
}

/// A plan authored or revised for a feature that has a run resolves with
/// `--feature`, so the run's override applies.
#[test]
fn a_plan_revision_resolves_the_policy_with_the_run_override() {
    let planner = shipped("skills/ivar-plan-feature/SKILL.md");
    assert!(planner.contains("`ivar workflow resolve --feature <feature> --json` instead, so"));
    assert!(
        planner.contains("resolving without `--feature` is only\n  for a feature without a run")
    );
}
