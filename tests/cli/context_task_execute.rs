//! The task snapshots `ivar feature execute` saves.

use camino::{Utf8Path, Utf8PathBuf};

use super::{check, ivar_in, json, save, write};
use crate::common::{declare_repos, hall_root, seeded_repo};

/// A hall whose `checkout` promotes `api`, has a session and an approved plan
/// with `packets` (`(name, context section)`), ready for `ivar feature execute start`.
fn approved_hall(packets: &[(&str, &str)]) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let parent = root.parent().unwrap();
    std::fs::create_dir_all(parent.join("home")).unwrap();
    ivar_in(&root, &["init"]).assert().code(0);
    let api = seeded_repo(&parent.join("origins/api"), "main");
    declare_repos(&root, &[("api", &api, "main")]);
    for args in [
        &["sync"][..],
        &["feature", "create", "checkout"],
        &["feature", "promote", "checkout", "api"],
        &["session", "start", "checkout", "--detached"],
        &["plan", "create", "checkout", "requirements", "plan"],
    ] {
        ivar_in(&root, args).assert().code(0);
    }
    let dir = root.join(".ivar/features/checkout");
    write(&dir.join("requirements.md"), "# Requirements\nShip it.\n");
    write(
        &dir.join("plan.md"),
        "# Checkout\n\n### Wave 1 — Checkout\n",
    );
    for (name, context) in packets {
        write_packet(&root, name, context);
    }
    for gate in ["requirements", "plan"] {
        ivar_in(&root, &["plan", "approve", "checkout", gate])
            .assert()
            .code(0);
    }
    write(&root.join("docs/memory/decision/alpha.md"), "# Alpha\n");
    (guard, root)
}

fn write_packet(root: &Utf8Path, name: &str, context: &str) {
    write(
        &root.join(format!(".ivar/features/checkout/tasks/{name}.md")),
        &format!(
            "### Task 1: Thing\n\n**Readers:**\n\n```text\nno readers outside the declared files\n```\n\n{context}- [ ] Verify it\n"
        ),
    );
}

fn including(id: &str) -> String {
    format!("**Context:**\n- profile: none — no profile\n- include: {id} — needed\n\n")
}

const START: [&str; 4] = ["feature", "execute", "start", "checkout"];

#[test]
fn execute_start_saves_the_task_snapshot_of_every_packet() {
    let alpha = including("memory:decision/alpha");
    let (_guard, root) = approved_hall(&[("01-thing", &alpha), ("02-other", "")]);
    assert_eq!(check(&root, "checkout/01-thing")["context"], "unknown");

    let started = json(&root, &START, 0);

    assert!(started.get("warnings").is_none(), "{started}");
    assert_eq!(check(&root, "checkout/01-thing")["context"], "fresh");
    assert_eq!(check(&root, "checkout/02-other")["context"], "fresh");

    write(
        &root.join("docs/memory/decision/alpha.md"),
        "# Alpha, edited\n",
    );
    assert_eq!(check(&root, "checkout/01-thing")["context"], "stale");

    // A resume keeps what an earlier agent received, so the change stays visible.
    let mut resume = START.to_vec();
    resume.push("--resume");
    json(&root, &resume, 0);
    assert_eq!(check(&root, "checkout/01-thing")["context"], "stale");
}

#[test]
fn accept_revision_saves_new_packets_and_new_includes() {
    let alpha = including("memory:decision/alpha");
    let (_guard, root) = approved_hall(&[("01-thing", &alpha), ("02-ran", "")]);
    json(&root, &START, 0);
    ivar_in(&root, &["context", "bind", "checkout/02-ran", "agent-a"])
        .assert()
        .code(0);
    write(
        &root.join("docs/memory/decision/alpha.md"),
        "# Alpha, edited\n",
    );
    write(&root.join("docs/memory/decision/beta.md"), "# Beta\n");
    // The revision adds an include to both packets, and a third packet.
    let beta = including("memory:decision/beta");
    let both = format!(
        "{}\n- include: memory:decision/beta — needed\n\n",
        alpha.trim_end()
    );
    write_packet(&root, "01-thing", &both);
    write_packet(&root, "02-ran", &beta);
    write_packet(&root, "03-later", "");
    // Changed packets diverge the run, which then has to accept the revision.
    json(
        &root,
        &["feature", "execute", "start", "checkout", "--resume"],
        2,
    );
    for args in [
        &["plan", "approve", "checkout", "plan"][..],
        &["feature", "execute", "accept-revision", "checkout"],
    ] {
        ivar_in(&root, args).assert().code(0);
    }

    assert_eq!(check(&root, "checkout/03-later")["context"], "fresh");
    // The new include is recorded; the change the earlier save saw stays.
    let thing = check(&root, "checkout/01-thing");
    assert_eq!(thing["context"], "stale", "{thing}");
    assert_eq!(thing["unknown"], serde_json::json!([]), "{thing}");
    // An agent that already ran never received the new include.
    let ran = check(&root, "checkout/02-ran");
    assert_eq!(ran["context"], "unknown", "{ran}");
}

#[test]
fn a_task_snapshot_records_the_feature_worktrees_wherever_ivar_runs() {
    let (_guard, root) = approved_hall(&[("01-thing", "")]);
    let rules = root.join(".ivar/repos/api/checkout/CLAUDE.md");
    write(&rules, "# v1\n");
    // The hall root sees the default branch, not the feature's worktree.
    json(&root, &START, 0);
    assert_eq!(check(&root, "checkout/01-thing")["context"], "fresh");

    write(&rules, "# v2\n");

    let report = check(&root, "checkout/01-thing");
    assert_eq!(report["context"], "stale", "{report}");
    let default_branch = root.join(".ivar/repos/api/main");
    assert_eq!(
        check(&default_branch, "checkout/01-thing")["context"],
        "stale"
    );
    // A save by hand from the hall root reads the same worktrees.
    save(&root, "agent:checkout/01-thing", &[]);
    assert_eq!(check(&root, "checkout/01-thing")["context"], "fresh");
    write(&rules, "# v3\n");
    assert_eq!(check(&root, "checkout/01-thing")["context"], "stale");
}

#[test]
fn a_resume_warns_and_continues_over_a_store_it_cannot_read() {
    let (_guard, root) = approved_hall(&[("01-thing", "")]);
    json(&root, &START, 0);
    // A schema from a newer ivar, which this one must neither read nor replace.
    let db = rusqlite::Connection::open(root.join(".ivar/memory.db")).unwrap();
    db.execute_batch("UPDATE memory_schema SET version = 999;")
        .unwrap();

    let mut resume = START.to_vec();
    resume.push("--resume");
    let resumed = json(&root, &resume, 1);

    assert_eq!(resumed["receipt"]["status"], "active");
    let warning = &resumed["warnings"][0];
    assert_eq!(warning["code"], "execute.task_snapshot_failed", "{resumed}");
    assert_eq!(warning["subject"], "agent:checkout/01-thing");
    let version: i64 = db
        .query_row("SELECT version FROM memory_schema", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 999);
}

#[test]
fn an_include_that_does_not_resolve_warns_and_the_run_still_starts() {
    let missing = including("memory:decision/missing");
    let (_guard, root) = approved_hall(&[("01-thing", &missing)]);

    let started = json(&root, &START, 1);

    assert_eq!(started["receipt"]["status"], "active");
    let warning = &started["warnings"][0];
    assert_eq!(warning["code"], "execute.task_snapshot_failed", "{started}");
    assert_eq!(warning["subject"], "agent:checkout/01-thing");
}

#[test]
fn a_resume_keeps_the_snapshot_of_a_database_an_upgrade_left_outdated() {
    let alpha = including("memory:decision/alpha");
    let (_guard, root) = approved_hall(&[("01-thing", &alpha)]);
    json(&root, &START, 0);
    write(
        &root.join("docs/memory/decision/alpha.md"),
        "# Alpha, edited\n",
    );
    let db = rusqlite::Connection::open(root.join(".ivar/memory.db")).unwrap();
    let version: i64 = db
        .query_row("SELECT version FROM memory_schema", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        version, 15,
        "the schema moved: undo its new migrations below"
    );
    // Schema 12, before the migration that added the attempts table. The page index
    // rebuild of 14 can run again; 15 is undone by putting its source table back.
    db.execute_batch(
        "DROP TABLE context_task_attempts;
         CREATE TABLE context_snapshot_sources AS
             SELECT l.snapshot_id, s.source_id, s.part, s.class, s.scope, s.hash, s.bytes,
                    s.tokens_min, s.tokens_max, s.basis, s.counted
               FROM context_snapshot_links l
               JOIN context_sources s ON s.id = l.context_source_id;
         DROP TABLE context_snapshot_links;
         DROP TABLE context_sources;
         UPDATE memory_schema SET version = 12;",
    )
    .unwrap();

    let mut resume = START.to_vec();
    resume.push("--resume");
    json(&root, &resume, 0);

    assert_eq!(check(&root, "checkout/01-thing")["context"], "stale");
}

fn agent_dispatch(task: &str) -> String {
    include_str!("../fixtures/claude_code/post_tool_use_agent.json")
        .replace("context-outcomes/T1", task)
}

fn capture(root: &Utf8Path, payload: &str) {
    crate::common::ivar()
        .current_dir(root)
        .env("IVAR_HALL", root)
        .args(["memory", "capture", "--provider", "claude-code"])
        .write_stdin(payload.to_owned())
        .assert()
        .success();
}

#[test]
fn a_dispatch_seen_by_the_hook_binds_the_task_once_even_with_a_manual_bind() {
    let alpha = including("memory:decision/alpha");
    let (_guard, root) = approved_hall(&[("01-thing", &alpha)]);
    json(&root, &START, 0);

    capture(&root, &agent_dispatch("checkout/01-thing"));
    // A hook seen twice, and the coordinator's own bind, keep one attempt.
    capture(&root, &agent_dispatch("checkout/01-thing"));
    let manual = json(
        &root,
        &["context", "bind", "checkout/01-thing", "a2819c629aef6eb0d"],
        0,
    );
    assert_eq!(
        (manual["attempt"].as_u64(), manual["retry"].as_bool()),
        (Some(1), Some(false))
    );
    let next = json(
        &root,
        &["context", "bind", "checkout/01-thing", "agent-b"],
        0,
    );
    assert_eq!(next["attempt"], 2);
}

#[test]
fn a_dispatch_without_marker_or_agent_id_binds_nothing() {
    let (_guard, root) = approved_hall(&[("01-thing", "")]);
    json(&root, &START, 0);
    capture(
        &root,
        &agent_dispatch("checkout/01-thing").replace("agent:checkout", "agentless:checkout"),
    );
    capture(
        &root,
        &agent_dispatch("checkout/01-thing").replace("agentId", "other"),
    );
    let first = json(
        &root,
        &["context", "bind", "checkout/01-thing", "agent-a"],
        0,
    );
    assert_eq!(first["attempt"], 1);
}
