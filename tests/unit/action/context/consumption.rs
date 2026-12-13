//! Consumption by agent, task and retry.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn request(agent: &str, id: &str, input: u64, output: u64) -> Request {
    Request {
        agent_id: agent.to_owned(),
        request_id: id.to_owned(),
        input,
        output,
        cache_read: Some(input / 2),
        ..Request::default()
    }
}

fn attempt(task: &str, n: u64, agent: &str) -> Attempt {
    Attempt {
        task: task.to_owned(),
        attempt: n,
        agent_id: agent.to_owned(),
    }
}

fn json(c: &Consumption) -> serde_json::Value {
    serde_json::to_value(c).unwrap()
}

#[test]
fn claude_usage_splits_into_total_per_agent_retry_and_independent_tasks() {
    let requests = [
        request("", "m1", 100, 10),
        request("a1", "r1", 200, 20),
        request("a2", "r2", 300, 30),
        request("b1", "r3", 400, 40),
        request("loose", "r4", 50, 5),
    ];
    let attempts = [
        attempt("f/one", 1, "a1"),
        attempt("f/one", 2, "a2"),
        attempt("g/one", 1, "b1"),
    ];

    let c = json(&compute(Harness::ClaudeCode, &requests, &attempts));

    assert_eq!(c["total"]["input"], 1050);
    assert_eq!(
        c["retries"]["input"], 300,
        "only the second agent is a retry"
    );
    let tasks = c["independent_tasks"].as_array().unwrap();
    assert_eq!(
        tasks.len(),
        2,
        "the same task name in two features stays apart"
    );
    let f = tasks.iter().find(|t| t["task"] == "f/one").unwrap();
    assert_eq!(
        f["input"], 500,
        "a task sums its bound agents, retries included"
    );
    assert_eq!(c["unattributed"]["usage"]["input"], 50);
    assert_eq!(c["unattributed"]["reason"], "no agent_id at dispatch");
    let roles: Vec<_> = c["per_agent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["agent"].as_str().unwrap(), a["role"].as_str().unwrap()))
        .collect();
    assert!(roles.contains(&("main", "main")));
    assert!(roles.contains(&("a1", "attempt")));
    assert!(roles.contains(&("a2", "retry")));
    assert!(roles.contains(&("loose", "unattributed")));
    assert_eq!(c["request_retries"], "deduplicated by requestId");
}

#[test]
fn codex_tasks_and_retries_are_unknown_and_never_guessed() {
    let requests = [request("", "m1", 100, 10)];
    // Even a binding cannot attribute what the rollout never labelled.
    let attempts = [attempt("f/one", 1, "a1")];

    let c = json(&compute(Harness::Codex, &requests, &attempts));

    assert_eq!(c["total"]["input"], 100);
    assert_eq!(c["retries"], "unknown");
    assert_eq!(c["independent_tasks"], "unknown");
    assert_eq!(c["unattributed"]["reason"], "codex: no agent_id in rollout");
    assert_eq!(c["unattributed"]["usage"], "unknown");
    assert_eq!(c["request_retries"], "unknown");
}

#[test]
fn an_unreported_cache_count_stays_unknown_in_the_sum() {
    let mut r = request("a1", "r1", 10, 1);
    r.cache_read = None;
    let c = json(&compute(Harness::ClaudeCode, &[r], &[]));
    assert_eq!(c["total"]["cached"], "unknown");
}
