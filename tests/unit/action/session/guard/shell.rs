//! Shell commands that would change a repo's default-branch checkout.

use super::*;

fn decision_for(command: &str, cwd: &Utf8Path) -> GuardDecision {
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": cwd,
    });
    evaluate(Provider::ClaudeCode, &payload.to_string(), None)
        .unwrap()
        .decision
}

fn denied(decision: &GuardDecision) -> bool {
    matches!(decision, GuardDecision::Deny { .. })
}

#[test]
fn a_write_from_inside_the_default_checkout_is_denied_and_names_the_repo() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    let decision = decision_for("sed -i 's/a/b/' src/index.js", &main);
    let GuardDecision::Deny { reason } = decision else {
        panic!("expected a denial");
    };
    assert!(reason.contains("`api`"), "{reason}");
    assert!(reason.contains("ivar feature promote api"), "{reason}");
}

#[test]
fn a_write_reaching_the_default_checkout_from_the_hall_root_is_denied() {
    let (_guard, root) = hall_with_promoted_feature();
    for command in [
        "cd .ivar/repos/api/main && echo x > notes.txt",
        "git -C .ivar/repos/api/main checkout -b wip",
        "cp a.txt .ivar/repos/api/main/a.txt",
        "rm .ivar/repos/api/main/README.md",
        "cd .ivar/repos/api/main && cargo fmt",
        "echo $(touch .ivar/repos/api/main/x)",
        "echo `touch .ivar/repos/api/main/x`",
    ] {
        assert!(denied(&decision_for(command, &root)), "{command}");
    }
}

#[test]
fn read_only_commands_in_the_default_checkout_are_allowed() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "git status --short",
        "git log --oneline -5 && git diff HEAD~1",
        "rg -n 'fn guard' src | head -20",
        "sed -n 1,40p src/index.js",
        "cat README.md 2>/dev/null; ls -la",
        "cargo test --all-features 2>&1 | tail -5",
        "find . -name '*.rs' | wc -l",
    ] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
    let from_root = "cd .ivar/repos/api/main && git log -1 && rg -l guard src";
    assert!(!denied(&decision_for(from_root, &root)), "{from_root}");
}

#[test]
fn shell_writes_outside_the_default_checkout_are_left_alone() {
    let (_guard, root) = hall_with_promoted_feature();
    let feature_worktree = root.join(".ivar/repos/api/checkout");
    for (command, cwd) in [
        ("sed -i 's/a/b/' src/index.js", &feature_worktree),
        ("git commit -am wip", &feature_worktree),
        ("echo x > docs/notes.md", &root),
    ] {
        assert!(!denied(&decision_for(command, cwd)), "{command}");
    }
}

#[test]
fn read_only_filters_in_a_pipeline_are_allowed() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    let command = "rg -o 'fn [a-z_]+' src | sort | uniq -c | cut -c1-40 | tr a-z A-Z | nl";
    assert!(!denied(&decision_for(command, &main)), "{command}");
}

#[test]
fn only_the_parts_that_reach_the_default_checkout_must_be_read_only() {
    let (_guard, root) = hall_with_promoted_feature();
    for command in [
        "ln -sfn /opt/ivar/bin/ivar /tmp/ivar && git -C .ivar/repos/api/main status --short",
        "git -C .ivar/repos/api/main log -1; touch docs/smoke.md",
    ] {
        assert!(!denied(&decision_for(command, &root)), "{command}");
    }
    let mixed = "touch docs/smoke.md && rm .ivar/repos/api/main/README.md";
    assert!(denied(&decision_for(mixed, &root)), "{mixed}");
}

#[test]
fn a_hidden_or_unknown_command_in_the_default_checkout_is_denied() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "echo $(touch x)",
        r#"printf '%s\n' "${v#$(touch x)}""#,
        r#"printf '%s\n' "${outer:-${v#$(touch x)}}""#,
        r#"printf '%s\n' "${outer:-${v#'$(text)'}$(touch x)}""#,
        r#"printf '%s\n' "${outer:-'$(touch x)'}""#,
        "echo `touch x`",
        r#"echo "$(touch x)""#,
        r#"echo "`touch x`""#,
        "echo x >notes.txt",
        "echo x &>>notes.txt",
        "python3 script.py",
        "find . -name '*.tmp' -delete",
        "git branch -D old",
    ] {
        assert!(denied(&decision_for(command, &main)), "{command}");
    }
}

#[test]
fn checkout_paths_survive_shell_quote_removal() {
    let (_guard, root) = hall_with_promoted_feature();
    for command in [
        r#"tee .ivar/repos/"api"/main/x"#,
        r"tee .ivar/repos/api/ma\in/x",
        r#"echo é; echo x >".ivar/repos/api/main/x y""#,
    ] {
        assert!(denied(&decision_for(command, &root)), "{command}");
    }
}

#[test]
fn quoted_and_escaped_separators_are_allowed_in_read_only_commands() {
    let (_guard, root) = hall_with_promoted_feature();
    for command in [
        r#"rg -n "a|b" .ivar/repos/api/main"#,
        "grep -E 'x&y' .ivar/repos/api/main",
        r#"rg "a|b" .ivar/repos/api/main|head"#,
        r"rg a\|b .ivar/repos/api/main",
        "rg 'a|b>c' .ivar/repos/api/main",
        r"rg a\>b .ivar/repos/api/main",
        "rg '$(text) `text`' .ivar/repos/api/main",
        r#"rg "\$(text) \`text\`" .ivar/repos/api/main"#,
        "rg 'a\nb' .ivar/repos/api/main",
    ] {
        assert!(!denied(&decision_for(command, &root)), "{command}");
    }
    let main = root.join(".ivar/repos/api/main");
    assert!(!denied(&decision_for(r#"echo "a;b" "#, &main)));
    for command in [
        r#"printf '%s\n' "${v#'$(text)'}""#,
        r#"printf '%s\n' "${outer:-${v#'$(text)'}}""#,
        r#"printf '%s\n' "${outer:+${middle:=${inner:?${v%'$(text)'}}}}""#,
    ] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
}

#[test]
fn shell_operators_still_separate_writes_from_reads() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = ".ivar/repos/api/main";
    for separator in ["|", "&&", ";", "\n", "||", "&", "|&"] {
        let command = format!("cat {main}{separator}tee {main}/x");
        assert!(denied(&decision_for(&command, &root)), "{command}");
    }
}

#[test]
fn malformed_shell_quoting_fails_open() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in ["echo 'unfinished", "tee \"unfinished"] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
}
