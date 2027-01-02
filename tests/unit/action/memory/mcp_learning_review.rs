#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::test_support::seeded_hall;

const TOOL: &str = "memory_learning_review";

fn args(operation: &str, target: &str) -> Value {
    json!({"operation": operation, "snapshot_id": "a".repeat(64), "review_scope": "hall", "target": target})
}

#[test]
fn a_fresh_mcp_caller_reuses_pending_and_rejected_learning_proposals() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let first = "docs/memory/gotcha/first.md";
    let second = "docs/memory/gotcha/second.md";
    let run = |arguments: &Value, session: &str| -> Result<Value, String> {
        let caller = MemoryCaller {
            session: Some(session.into()),
            ..MemoryCaller::default()
        };
        Ok(serde_json::from_str(&call_as(&layout, TOOL, arguments, &caller)?).unwrap())
    };
    let lookup = args("lookup", first);
    assert_eq!(run(&lookup, "original").unwrap()["status"], "missing");
    assert!(!layout.memory_local_dir().exists());
    let stage = |target, draft| {
        let mut args = args("stage", target);
        args["draft"] = json!(draft);
        args
    };
    let pending = run(&stage(first, "first draft"), "original").unwrap();
    assert_eq!(pending["status"], "pending");
    assert_eq!(
        pending["proposal_id"],
        "faa5a4bd9012198c4d55921154d6a0f14116d782fde9ffd6efb9af03403ddd84"
    );
    let other = run(&stage(second, "other draft"), "original").unwrap();
    assert_eq!(run(&lookup, "fresh").unwrap(), pending);
    let mut decide = args("decide", first);
    decide["verdict"] = json!("rejected");
    let rejected = run(&decide, "fresh").unwrap();
    assert_eq!(rejected["status"], "rejected");
    assert_eq!(rejected["proposal_id"], pending["proposal_id"]);
    assert_eq!(rejected["draft"], pending["draft"]);
    assert_eq!(run(&decide, "fresh").unwrap(), rejected);
    assert_eq!(
        run(&stage(first, "replacement"), "fresh").unwrap(),
        rejected
    );
    assert_eq!(run(&args("lookup", second), "fresh").unwrap(), other);
    decide["verdict"] = json!("accepted");
    assert!(run(&decide, "fresh").is_err());
    for target in [
        "../escape",
        "/absolute",
        "docs//page",
        "docs/./page",
        "docs\\page",
        "docs/line\n",
    ] {
        assert!(run(&stage(target, "draft"), "fresh").is_err(), "{target:?}");
    }
    let mut invalid = lookup.clone();
    invalid["draft"] = json!(null);
    assert!(run(&invalid, "fresh").is_err());
    invalid = stage(first, "draft");
    invalid["review_scope"] = json!("repo:unknown");
    assert!(run(&invalid, "fresh").is_err());
    decide["target"] = json!("absent.md");
    assert!(run(&decide, "fresh").is_err());
    assert!(!layout.root().join(first).exists() && !layout.root().join(second).exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let dir = layout.memory_local_dir().join("learning-review");
        let path = dir.join(format!(
            "{}.json",
            rejected["proposal_id"].as_str().unwrap()
        ));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut corrupt: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        corrupt["target"] = json!(second);
        std::fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
        assert!(run(&lookup, "fresh").is_err());
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(layout.root(), &path).unwrap();
        assert!(run(&lookup, "fresh").is_err());
        let moved = layout.root().join("moved-review");
        std::fs::rename(&dir, &moved).unwrap();
        std::os::unix::fs::symlink(moved, &dir).unwrap();
        assert!(run(&stage(first, "draft"), "fresh").is_err());
    }
}

#[test]
fn learning_review_is_a_write_tool_and_skips_observation_capture() {
    use crate::action::graph::mcp::{ToolSurface, list_tools_in};
    use crate::action::mcp::groups::ToolGroup;
    use crate::action::memory::capture::{CaptureEnv, capture};
    use crate::domain::provider::Provider;

    let listed = |group| list_tools_in(ToolSurface::All, Some(&[group]));
    let write = listed(ToolGroup::MemoryWrite);
    let tool = write
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == TOOL)
        .unwrap();
    assert!(tool["annotations"].get("readOnlyHint").is_none());
    let read = listed(ToolGroup::MemoryRead);
    assert!(
        read.as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["name"] != TOOL)
    );

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let mut payload = json!({
        "hook_event_name": "PostToolUse",
        "session_id": "native-1",
        "tool_name": "mcp__acme-ivar__memory_learning_review",
        "tool_input": {"operation": "stage", "draft": "private draft"},
        "tool_response": "private draft",
    });
    let env = CaptureEnv {
        hall: Some(root),
        session_id: Some("sess-1".into()),
        ..CaptureEnv::default()
    };
    let spool = layout.memory_spool_dir().join("sess-1.jsonl");
    capture(Provider::ClaudeCode, &payload.to_string(), &env);
    assert!(!spool.exists());

    payload["tool_name"] = json!("mcp__acme-ivar__memory_query");
    capture(Provider::ClaudeCode, &payload.to_string(), &env);
    assert!(spool.exists());
}
