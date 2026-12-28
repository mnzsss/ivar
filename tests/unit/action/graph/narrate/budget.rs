use super::*;

#[test]
fn an_intent_answer_never_exceeds_the_character_cap() {
    let query = (0..600)
        .map(|n| format!("services/api/src/file{n}.ts"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut res = result(&query);
    for n in 0..20 {
        let file = format!("src/module{n}.ts");
        res.primary_symbols
            .push(snippet(&format!("handler{n}"), "api", &file, 1));
        res.sources.push(source("api", &file, 400));
    }
    res.not_shown = (0..15)
        .map(|n| FileMention {
            repo: "api".into(),
            file_path: format!("services/api/src/deeply/nested/directory/not_shown_{n}.ts"),
            symbols: (0..8)
                .map(|s| MentionedSymbol {
                    name: format!("aLongDescriptiveSymbolName{s}"),
                    line: s,
                })
                .collect(),
        })
        .collect();

    let out = narrate_explore(&res);

    assert!(out.len() <= 24_000, "answer has {} chars", out.len());
}
fn file_match(path: String, excerpt: &str) -> FileMatch {
    FileMatch {
        weak: false,
        repo: "api".into(),
        file_path: path,
        match_kind: FileMatchKind::Content,
        start_line: 1,
        excerpt: excerpt.into(),
        content_truncated: false,
    }
}

fn source_for_match(fm: &FileMatch) -> SourceFile {
    SourceFile {
        headings: Vec::new(),
        repo: fm.repo.clone(),
        file_path: fm.file_path.clone(),
        line_count: 50,
        excerpts: vec![SourceExcerpt {
            start_line: 1,
            end_line: 50,
            code: format!("1\t{}\n", fm.excerpt),
        }],
        changed_since_index: false,
    }
}

fn oversized_ranked_result() -> ExploreResult {
    let query = "explore oversized ranked symbols";
    let mut res = result(query);
    for n in 0..25 {
        let file = format!("src/module_{n}.ts");
        res.primary_symbols
            .push(snippet(&format!("handlerFunction{n}"), "api", &file, 10));
        res.sources.push(source("api", &file, 300));
    }
    res.not_shown = (0..20)
        .map(|n| FileMention {
            repo: "api".into(),
            file_path: format!("services/api/src/deep/nested/extra_file_{n}.ts"),
            symbols: (0..5)
                .map(|s| MentionedSymbol {
                    name: format!("symbol{s}"),
                    line: s * 10 + 1,
                })
                .collect(),
        })
        .collect();
    res
}

#[test]
fn importer_list_uses_paths_without_source_bodies() {
    let mut res = result("session.service importers test files");
    res.file_matches = (0..30)
        .map(|n| {
            file_match(
                format!("tests/session/importer-{n}.test.ts"),
                "large source body",
            )
        })
        .collect();
    res.sources = res.file_matches.iter().map(source_for_match).collect();

    let out = narrate_explore(&res);

    assert!(
        out.contains("tests/session/importer-0.test.ts"),
        "got: {out}"
    );
    assert!(!out.contains("large source body"), "got: {out}");
    assert!(out.contains("Next: call `graph_explore`"), "got: {out}");
    assert!(out.len() <= MAX_OUTPUT_CHARS, "len: {}", out.len());
}

#[test]
fn truncated_output_names_omissions_and_exact_follow_up() {
    let res = oversized_ranked_result();

    let out = narrate_explore(&res);

    assert!(out.len() <= MAX_OUTPUT_CHARS, "len: {}", out.len());
    assert!(out.contains("Not shown"), "got: {out}");
    assert!(out.contains("{\"paths\":["), "got: {out}");
    assert!(out.contains("graph_explore"), "got: {out}");
}

#[test]
fn a_partial_answer_shows_source_for_strong_files_and_lists_weak_ones_last() {
    let mut res = result("changeset policy");
    res.confidence = crate::domain::graph::ExploreConfidence::Partial;
    res.primary_symbols
        .push(snippet("checkChangeset", "api", "src/changeset.ts", 10));
    let mut weak = snippet("loadRoute", "api", "src/route.ts", 3);
    weak.weak = true;
    weak.code.clear();
    res.primary_symbols.push(weak);
    res.sources.push(source("api", "src/changeset.ts", 20));

    let out = narrate_explore(&res);

    assert!(out.contains("Found 1 symbol across 1 file."), "{out}");
    assert!(out.contains("Confidence: partial"), "{out}");
    assert!(out.contains("line 1 of src/changeset.ts"), "{out}");
    let weak_at = out.find("**Weak matches").expect("weak list");
    assert!(weak_at > out.find("**Source**").expect("source section"));
    assert!(out.contains("- src/route.ts:3 `loadRoute`"), "{out}");
    assert!(!out.contains("line 1 of src/route.ts"));
}

#[test]
fn split_graph_output_files_stay_under_the_commit_size_limit() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "src/action/graph/narrate/mod.rs",
        "src/action/graph/narrate/explore.rs",
        "src/action/graph/narrate/source.rs",
        "tests/unit/action/graph/narrate/explore.rs",
        "tests/unit/action/graph/mcp/explore_output/fanout.rs",
    ] {
        let size = std::fs::metadata(root.join(rel)).expect(rel).len();
        assert!(size < 20_000, "{rel} is {size} bytes");
    }
}

/// A file asked for by path, with one section of `body` lines per heading.
fn sectioned(path: &str, sections: usize, body: usize) -> ExploreResult {
    let lines: Vec<String> = (0..sections)
        .flat_map(|n| {
            std::iter::once(format!("## Section {n} {}", "long title ".repeat(8)))
                .chain((0..body).map(|_| "text of the section".to_owned()))
        })
        .collect();
    let code = lines
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}\t{line}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let mut res = result(path);
    let mut matched = file_match(path.to_owned(), "text");
    matched.match_kind = FileMatchKind::ExactPath;
    res.file_matches.push(matched);
    res.sources.push(SourceFile {
        headings: crate::domain::markdown::headings(&lines.join("\n")),
        repo: "api".into(),
        file_path: path.into(),
        line_count: lines.len(),
        excerpts: vec![SourceExcerpt {
            start_line: 1,
            end_line: lines.len(),
            code,
        }],
        changed_since_index: false,
    });
    res
}

fn cut_line(out: &str) -> usize {
    let after = out.split("…truncated after line ").nth(1).expect("a cut");
    after.split('.').next().unwrap().parse().unwrap()
}

#[test]
fn a_cut_markdown_file_lists_the_sections_after_the_cut() {
    let res = sectioned("docs/long.md", 400, 4);

    for (out, cap) in [
        (narrate_explore(&res), 18_000),
        (narrate_requested_files(&res), 24_000),
    ] {
        assert!(out.len() <= cap, "{} chars", out.len());
        let list = out.split("Sections after the cut:\n").nth(1).expect("list");
        let first: usize = list
            .trim_start_matches("- ")
            .split('-')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(first > cut_line(&out), "{list}");
        assert!(first <= cut_line(&out) + 5, "{list}");
        assert!(list.contains(" ## Section "), "{list}");
        assert!(list.contains("- …and "), "{list}");
    }
}

#[test]
fn a_cut_lists_at_most_forty_sections() {
    let mut res = sectioned("docs/long.md", 400, 4);
    for excerpt in res.sources.iter_mut().flat_map(|s| &mut s.excerpts) {
        excerpt.code = excerpt.code.replace(&"long title ".repeat(8), "");
    }
    for heading in res.sources.iter_mut().flat_map(|s| &mut s.headings) {
        heading.title = heading.title.replace(&" long title".repeat(8), "");
    }

    let out = narrate_requested_files(&res);

    let list = out.split("Sections after the cut:\n").nth(1).expect("list");
    let listed = list.lines().filter(|l| l.contains(" ## Section ")).count();
    assert_eq!(listed, MAX_LIST_ITEMS, "{list}");
    assert!(list.contains("- …and "), "{list}");
}

#[test]
fn a_cut_range_keeps_its_line_numbers() {
    let mut res = sectioned("docs/long.md", 400, 4);
    let excerpt = res
        .sources
        .iter_mut()
        .flat_map(|s| &mut s.excerpts)
        .next()
        .unwrap();
    excerpt.start_line = 501;
    let code: Vec<&str> = excerpt.code.lines().skip(500).collect();
    excerpt.code = code.join("\n");

    let out = narrate_requested_files(&res);

    let list = out.split("Sections after the cut:\n").nth(1).expect("list");
    let (first, _) = list.trim_start_matches("- ").split_once('-').unwrap();
    assert_eq!(first.parse::<usize>().unwrap() % 5, 1, "{list}");
    assert!(first.parse::<usize>().unwrap() > cut_line(&out), "{list}");
}

#[test]
fn a_cut_with_no_later_section_keeps_the_whole_budget() {
    let with_title = sectioned("docs/long.md", 1, 2_000);
    let mut without = with_title.clone();
    without.sources.iter_mut().for_each(|s| s.headings.clear());

    let out = narrate_requested_files(&with_title);

    assert!(!out.contains("Sections after the cut"), "{out}");
    assert_eq!(cut_line(&out), cut_line(&narrate_requested_files(&without)));
}

#[test]
fn a_cut_file_without_headings_lists_no_sections() {
    let mut res = sectioned("docs/long.txt", 400, 4);
    res.sources.iter_mut().for_each(|s| s.headings.clear());
    let out = narrate_requested_files(&res);

    assert!(out.contains("…truncated after line "), "{out}");
    assert!(!out.contains("Sections after the cut"), "{out}");
}
