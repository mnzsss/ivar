//! The search pattern a hook reads from a Grep, Glob or Bash tool call.

use crate::providers::{self, extract_search_pattern};

#[test]
fn extract_search_pattern_reads_grep_and_glob_pattern_field() {
    let input = serde_json::json!({ "pattern": "fn record_miss" });
    assert_eq!(
        extract_search_pattern("Grep", &input),
        Some("fn record_miss".to_owned())
    );
    assert_eq!(
        extract_search_pattern("Glob", &input),
        Some("fn record_miss".to_owned())
    );
}

#[test]
fn extract_search_pattern_reads_rg_and_grep_bash_commands() {
    let rg = serde_json::json!({ "command": "rg 'TODO' src/" });
    assert_eq!(
        extract_search_pattern("Bash", &rg),
        Some("rg 'TODO' src/".to_owned())
    );

    let grep = serde_json::json!({ "command": "grep -rn foo ." });
    assert_eq!(
        extract_search_pattern("Bash", &grep),
        Some("grep -rn foo .".to_owned())
    );

    let rtk_proxy = serde_json::json!({ "command": "rtk proxy rg 'bar' ." });
    assert_eq!(
        extract_search_pattern("Bash", &rtk_proxy),
        Some("rtk proxy rg 'bar' .".to_owned())
    );
}

#[test]
fn extract_search_pattern_finds_rg_after_double_ampersand_and_semicolon() {
    let after_and = serde_json::json!({ "command": "cd src && rg 'TODO'" });
    assert_eq!(
        extract_search_pattern("Bash", &after_and),
        Some("rg 'TODO'".to_owned())
    );

    let after_semicolon = serde_json::json!({ "command": "ls; rtk rg 'baz'" });
    assert_eq!(
        extract_search_pattern("Bash", &after_semicolon),
        Some("rtk rg 'baz'".to_owned())
    );
}

#[test]
fn extract_search_pattern_takes_only_the_first_command_of_a_pipeline() {
    for (command, expected) in [
        ("rg foo | head", Some("rg foo")),
        ("cat x | rg foo", None),
        ("cargo test 2>&1 | grep -E \"Tests \"", None),
        ("a || grep bar", Some("grep bar")),
        ("rtk grep baz", Some("rtk grep baz")),
    ] {
        let input = serde_json::json!({ "command": command });
        assert_eq!(
            extract_search_pattern("Bash", &input).as_deref(),
            expected,
            "{command}"
        );
    }
}

#[test]
fn extract_search_pattern_keeps_quoted_operators_inside_the_pattern() {
    for command in [
        "rg -n 'export (const|function)' src",
        r#"grep -n "foo\|bar" f.rs"#,
        r#"rg -n "a && b; c" src"#,
    ] {
        let input = serde_json::json!({ "command": command });
        assert_eq!(
            extract_search_pattern("Bash", &input).as_deref(),
            Some(command),
            "{command}"
        );
    }
}

#[test]
fn extract_search_pattern_never_reads_heredoc_bodies() {
    let input = serde_json::json!({
        "command": "cat > f.md <<'EOF'\nrg looks like a search\ngrep too\nEOF"
    });
    assert_eq!(extract_search_pattern("Bash", &input), None);
}

#[test]
fn extract_search_pattern_ignores_searches_over_non_code_targets() {
    for command in [
        r#"grep -E "❌" backend.log"#,
        r#"grep -oE '/assets/[^"]+\.js' dist/index.html"#,
        r#"grep -n "^###" /tmp/claude-1000/ph.txt"#,
        "rg -l foo node_modules/react",
        "rg foo target/debug build/out.txt",
    ] {
        let input = serde_json::json!({ "command": command });
        assert_eq!(extract_search_pattern("Bash", &input), None, "{command}");
    }
    for command in ["rg -n foo", "rg -n foo src dist", "grep -rn foo ."] {
        let input = serde_json::json!({ "command": command });
        assert_eq!(
            extract_search_pattern("Bash", &input).as_deref(),
            Some(command),
            "{command}"
        );
    }
}

#[test]
fn extract_search_pattern_ignores_non_search_bash_and_other_tools() {
    let build = serde_json::json!({ "command": "cargo build --release" });
    assert_eq!(extract_search_pattern("Bash", &build), None);
    assert_eq!(extract_search_pattern("Write", &build), None);
}

#[test]
fn extract_search_pattern_truncates_to_500_chars() {
    let long = "a".repeat(600);
    let input = serde_json::json!({ "pattern": long });
    let extracted = extract_search_pattern("Grep", &input).unwrap();
    assert_eq!(extracted.chars().count(), 500);
    assert!(long.starts_with(&extracted));
}

fn bash_search(command: &str) -> Option<String> {
    extract_search_pattern("Bash", &serde_json::json!({ "command": command }))
}

#[test]
fn herestrings_and_shifts_do_not_open_a_heredoc() {
    assert_eq!(
        bash_search("rg x <<< \"$v\"\nrg y").as_deref(),
        Some("rg x <<< \"$v\"")
    );
    assert_eq!(
        bash_search("cat z <<< \"$v\"\nrg y").as_deref(),
        Some("rg y")
    );
    assert_eq!(bash_search("echo $((1<<2))\nrg y").as_deref(), Some("rg y"));
    assert_eq!(bash_search("cat > f <<'EOF'\nrg a\nEOF"), None);
}

#[test]
fn command_segments_keeps_every_pipeline_segment() {
    assert_eq!(
        providers::search::command_segments("cat a | grep b && cd c; ls 'd|e' 2>&1 | wc"),
        ["cat a ", " grep b ", " cd c", " ls 'd|e' 2>&1 ", " wc"]
    );
    assert_eq!(
        providers::search::command_segments("cat > f <<'EOF'\nrg x\nEOF"),
        ["cat > f <<'EOF'"]
    );
}

#[test]
fn flag_values_are_not_mistaken_for_patterns_or_targets() {
    assert_eq!(bash_search("rg -t log foo build/"), None);
    assert_eq!(bash_search("rg -g '*.rs' foo dist"), None);
    assert_eq!(bash_search("rg -e foo dist"), None);
    assert_eq!(
        bash_search("rg -g '*.rs' foo src").as_deref(),
        Some("rg -g '*.rs' foo src")
    );
}

#[test]
fn ampersand_in_a_redirection_is_not_a_separator() {
    assert_eq!(
        bash_search("rg foo 2>&1 | head").as_deref(),
        Some("rg foo 2>&1")
    );
    assert_eq!(
        bash_search("rg foo &> out.txt").as_deref(),
        Some("rg foo &> out.txt")
    );
}

#[test]
fn comments_are_not_searches() {
    assert_eq!(bash_search("echo hi # rg later"), None);
    assert_eq!(bash_search("# rg old\nls"), None);
    assert_eq!(bash_search("ls # x; rg y"), None);
    assert_eq!(bash_search("rg a#b src").as_deref(), Some("rg a#b src"));
}

#[test]
fn a_non_code_dir_counts_only_as_the_first_path_component() {
    assert_eq!(
        bash_search("rg foo src/build/mod.rs").as_deref(),
        Some("rg foo src/build/mod.rs")
    );
    assert_eq!(bash_search("rg foo build/x"), None);
    assert_eq!(bash_search("rg foo ./build/x"), None);
}

/// `git grep` is the proof a task packet asks for after a graph query, so it
/// must not enter the search misses that `ivar graph misses` reports.
#[test]
fn git_grep_is_recognised_without_becoming_a_recorded_search() {
    for command in [
        "git grep -n foo",
        "git -C repo --no-pager grep foo",
        "cd repo && git grep foo | head",
        "rtk git grep -n foo",
        "rtk proxy git -C repo grep foo",
    ] {
        assert!(providers::search::runs_git_grep(command), "{command}");
        assert_eq!(bash_search(command), None, "{command}");
    }
    for command in [
        "git log --grep=foo",
        "git -C grep status",
        "echo git grep foo",
        "cat x | git grep foo",
    ] {
        assert!(!providers::search::runs_git_grep(command), "{command}");
    }
}

#[test]
fn a_graph_query_through_the_cli_is_recognised_anywhere_in_a_command() {
    for command in [
        "ivar graph explore foo",
        "cd repo && ivar graph affected --base main | head",
    ] {
        assert!(providers::search::runs_ivar_graph(command), "{command}");
    }
    for command in ["ivar memory query graph", "echo ivar graph explore foo"] {
        assert!(!providers::search::runs_ivar_graph(command), "{command}");
    }
}

#[test]
fn a_search_over_files_outside_the_code_is_not_recorded() {
    for command in [
        "grep -n error /private/tmp/x/run.output",
        "grep -c x /var/folders/zz/T/a.json",
        "rg panic .ivar/sessions/s1/.tmp/report.md",
        "grep -n warning build.err",
        r#"grep -n "two words" /tmp/a.txt"#,
        r#"grep -n foo "/tmp/a dir/run.json""#,
        "grep -n foo /tmp/a.json 2>/dev/null",
        "grep -n foo /tmp/a.json 2> errors.rs",
        "grep -n foo /tmp/a.json > found.rs",
        "grep -n foo /tmp/a.json >> found.rs",
        "grep -n foo /tmp/a.json 2>&1",
        "grep -n foo /tmp/a.json &> found.rs",
        "grep -n foo < input.rs /tmp/a.json",
        "grep -e foo 2>/dev/null /tmp/a.json",
        "rg '<error>' /tmp/build.json",
        "rg foo /dev/stdin",
        "grep 2>/dev/null foo /tmp/a.json",
        "grep -n foo /tmp/a.json 2>'errors.rs'",
    ] {
        assert_eq!(bash_search(command), None, "{command}");
    }
}

#[test]
fn a_search_that_reads_any_code_is_recorded() {
    for command in [
        "rg foo src 2>/dev/null",
        "rg foo src > /tmp/found.txt",
        "grep -rn foo /tmp/a.json src/main.rs",
        r#"grep -rn "foo bar" src"#,
        "rg foo tmp/fixtures",
        "rg foo /tmpdir",
        "rg '<Button' src",
        r#"rg "foo bar /tmp/a.json"#,
        r#"grep -n foo "/tmp/a.json"#,
        "rg foo",
        "rg foo 2>/dev/null",
        // A quoted or escaped `<` or `>` is a pattern, wherever it lands.
        "rg --sort path '>' src /tmp/a.json",
        r#"rg -M 200 ">" src /tmp/a.json"#,
        r"rg --context 3 \< src /tmp/a.json",
    ] {
        assert_eq!(bash_search(command).as_deref(), Some(command), "{command}");
    }
}
