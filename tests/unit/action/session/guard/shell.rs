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

fn warning_for(command: &str) -> Option<String> {
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    let (request, _) =
        crate::providers::parse_tool_request(Provider::ClaudeCode, &payload.to_string()).unwrap();
    super::super::shell::destructive_warning(&request)
}

#[test]
fn every_destructive_command_gets_a_warning() {
    for command in [
        "rm -rf build",
        "rm -fr build",
        "rm -r -f build",
        "rm -Rf build",
        "rm --recursive --force build",
        "git push --force",
        "git push -f origin main",
        "git push --force-with-lease",
        "git -C x push --force",
        "git reset --hard HEAD~1",
        "git clean -f",
        "git clean -fd",
        "git clean -fdx",
        "git branch -D old",
        "git checkout -- .",
        "git restore .",
        "sudo apt install x",
        "ls && sudo rm x",
        "FOO=1 rm -rf x",
        "git --git-dir x push --force",
        "git restore --staged --worktree .",
    ] {
        let warning = warning_for(command).unwrap_or_default();
        assert!(warning.contains("destructive"), "{command}: {warning}");
    }
}

#[test]
fn harmless_and_quoted_commands_get_no_warning() {
    for command in [
        "echo \"rm -rf /\"",
        "echo 'git push --force'",
        "rm file",
        "rm -r dir",
        "git push origin main",
        "git reset --soft HEAD~1",
        "git branch -d old",
        "git checkout main",
        "ls -la",
        "git restore --staged .",
        "git clean -nf",
        "git clean --dry-run -f",
        "./a=b rm",
    ] {
        assert_eq!(warning_for(command), None, "{command}");
    }
}

#[test]
fn an_allowed_call_carries_the_warning_and_a_denied_call_does_not() {
    let (_guard, root) = hall_with_promoted_feature();
    let run = |command: &str, cwd: &Utf8Path| {
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "cwd": cwd,
        });
        guard_with_session(Provider::ClaudeCode, &payload.to_string(), None, None, None)
            .unwrap()
            .body
    };
    let allowed = run("git reset --hard", &root);
    let allowed: serde_json::Value = serde_json::from_str(&allowed).unwrap();
    assert_eq!(
        allowed["hookSpecificOutput"]["permissionDecision"], "allow",
        "{allowed}"
    );
    let context = allowed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("`git reset --hard`"), "{context}");
    let main = root.join(".ivar/repos/api/main");
    let denied = run("rm -rf src", &main);
    assert!(denied.contains("deny"), "{denied}");
    assert!(!denied.contains("destructive command"), "{denied}");
}

#[test]
fn a_repeated_destructive_command_is_listed_once() {
    let warning = warning_for("rm -rf a; ls; rm -rf b").unwrap();
    assert_eq!(warning.matches("`rm -rf`").count(), 1, "{warning}");
}

#[test]
fn comparison_remote_and_clone_reads_in_the_default_checkout_are_allowed() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    let outside = std::env::temp_dir().join("ivar-clone-out");
    for command in [
        "cmp a b",
        "cmp a b; echo \"rc=$?\"",
        "diff a b",
        "diff a b && echo SAME",
        "comm a b",
        "md5sum a",
        "sha1sum a",
        "sha256sum a",
        "od a",
        "git remote",
        "git remote -v",
        "git remote --verbose",
        "git remote get-url origin",
        "git remote show origin",
        &format!("git clone -q . {}", outside.display()),
    ] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
    assert!(!denied(&decision_for(
        "git clone .ivar/repos/api/main /tmp/x",
        &root
    )));
}

#[test]
fn remote_writes_and_clones_into_the_default_checkout_are_denied() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "git remote add x url",
        "git remote set-url origin url",
        "git remote -v update",
        "git remote remove origin",
        "git remote prune origin",
        "git clone url",
        "git -C .ivar/repos/api/main clone url sub",
        "git clone url .ivar/repos/api/main/sub",
        "git clone --separate-git-dir=.ivar/repos/api/main/g url /tmp/x",
        "git clone --unknown url /tmp/x",
        "diff a b > file",
        "xxd a b",
    ] {
        assert!(
            denied(&decision_for(command, &root)) || denied(&decision_for(command, &main)),
            "{command}"
        );
    }
    assert!(denied(&decision_for(
        "git clone url .ivar/repos/api/main/sub",
        &root
    )));
    assert!(denied(&decision_for("git clone url", &main)));
    assert!(denied(&decision_for(
        "git -C .ivar/repos/api/main clone url sub",
        &root
    )));
    assert!(denied(&decision_for(
        "git clone --separate-git-dir=.ivar/repos/api/main/g url /tmp/x",
        &root
    )));
    assert!(denied(&decision_for("diff a b > file", &main)));
    assert!(denied(&decision_for("xxd a b", &main)));
    assert!(denied(&decision_for("git remote add x url", &main)));
    assert!(denied(&decision_for("git remote -v update", &main)));
}

#[test]
fn commands_that_only_read_by_nature_are_allowed_in_the_default_checkout() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "du -sh src",
        "node --help",
        "cargo fmt --help",
        "make --version",
        "git config user.name",
        "git config --global user.name",
        "git config get user.name",
        "git config --get-regexp '^remote'",
        "git worktree list",
        "git stash list",
        "git ls-remote --symref origin HEAD",
        "git rev-list --count HEAD",
        "gh pr view 12 --json title",
        "gh run list",
        "gh auth status",
        r"find . -name '*.rs' -exec wc -l {} \;",
        "find . -name '*.rs' -exec wc -l {} +",
        r"find . -type f -exec grep -l x {} \; -exec cat {} \;",
        "g++-14 --version",
        "git log --output-indicator-new=x",
        "git log -S --output -- src",
        "git ls-remote --exit-code origin",
        "git grep -e --open-files-in-pager",
        "sort -k2,2 -t o a",
        "sort -to a",
        "sort -- -o",
        "uniq -f 1 a",
        "uniq -cw 8 a",
        "sed -n -e '/i/p' a",
        "sed -n -e/i/p a",
        "rg --pre-glob '*.x' y",
        "rg -e --pre src",
    ] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
}

#[test]
fn a_command_that_may_write_stays_denied_whatever_it_looks_like() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "./build.sh --help",
        "python3 build.py --help",
        "touch a --version",
        "git config user.name me",
        "git config set user.name me",
        "git config --unset user.name",
        "git config --edit",
        "git worktree add ../x",
        "git stash",
        "git stash drop",
        "gh pr checkout 12",
        "gh repo sync",
        r"find . -exec rm {} \;",
        r"find . -exec wc {} \; -exec rm {} \;",
        r"find . -exec sh -c 'rm x' \;",
        "find . -execdir touch x +",
        "find . -exec",
        "find . -fprintf out '%p'",
        "for f in *.rs; do wc -l \"$f\"; done",
        "wc -l $(ls)",
        r"find . -name build.sh -exec {} --help \;",
        "$X --version",
        "git log --output=x",
        "git diff --output x",
        "git rev-list --output=x HEAD",
        "git stash show --output=x",
        "git ls-remote --upload-pack=./x .",
        "git ls-remote --upload ./x .",
        "git ls-remote --exec=./x .",
        "git grep -Oless x",
        "git grep -nO x",
        "git grep --open-files-in-pager=less x",
        "git config edit",
        "sort -o x a",
        "sort -ox a",
        "sort -uo x a",
        "sort --output=x a",
        "sort --out x a",
        "sort --compress-program=./x a",
        "sort -t , -o x a",
        "uniq a x",
        "uniq -f 1 a x",
        "uniq - x",
        "tree -o x",
        "tree -R -H . -L 1",
        "rg --pre ./x y",
        "rg --pre=./x y",
        "rg --hostname-bin ./x y",
        "file -C -m x",
        "file --compile -m x",
        "sed -n --in-place p a",
        "sed -n -i.bak p a",
        "sed -n -I '' p a",
        "sed -n -Ei p a",
        "sed -n -ni p a",
    ] {
        assert!(denied(&decision_for(command, &main)), "{command}");
    }
}

#[test]
fn a_program_run_by_its_path_reads_only_where_no_repository_can_have_put_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let main = root.join(".ivar/repos/api/main");
    for command in [
        "/usr/bin/git log",
        "~/.local/bin/ivar status",
        "$HOME/.cargo/bin/cargo test",
    ] {
        assert!(!denied(&decision_for(command, &main)), "{command}");
    }
    let by_full_path = format!("{main}/bin/echo x");
    for command in [
        "./ls",
        "script/test",
        &by_full_path,
        "~/hall/.ivar/repos/api/main/bin/echo x",
        r"find . -exec ./wc {} \;",
        "script/git clone . /tmp/x",
    ] {
        assert!(denied(&decision_for(command, &main)), "{command}");
    }
}

#[test]
fn a_program_that_lives_in_the_default_checkout_is_denied_wherever_it_is_run_from() {
    let (_guard, root) = hall_with_promoted_feature();
    let (session, _) = crate::test_support::open_session(&root, None);
    for (command, cwd) in [
        (".ivar/repos/api/main/script/build.sh", &root),
        ("api/script/build.sh", &session),
    ] {
        assert!(denied(&decision_for(command, cwd)), "{command}");
    }
    for command in ["/bin/ls .", "./script.sh"] {
        assert!(!denied(&decision_for(command, &root)), "{command}");
    }
}
