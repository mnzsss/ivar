#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use super::*;

struct Tree(BTreeMap<&'static str, u64>);

impl RepoFiles for Tree {
    fn len(&self, path: &str) -> Result<Option<u64>, Failure> {
        Ok(self.0.get(path).copied())
    }
}

fn tree() -> Tree {
    Tree(BTreeMap::from([
        ("src/lib.rs", 1_200),
        ("src/big.rs", 25_000),
        ("tests/big.rs", 20_000),
        ("tests/small.rs", 900),
    ]))
}

/// A packet that passes every rule; each test breaks one thing in it.
fn packet_text(files: &str, extra: &str) -> String {
    format!(
        "### Task 1: Thing\n\
         **Files:**\n\
         {files}\n\
         **Design ref:** none\n\
         **Memory refs:** none\n\
         **Readers:**\n\
         - `git grep -n 'thing'`\n\
         \x20 ```\n\
         \x20 src/lib.rs:12:thing\n\
         \x20 ```\n\
         **Interfaces:**\n\
         - Consumes: none\n\
         - Produces: `fn thing() -> u32`\n\
         - [ ] **Step 1: Write the failing test** — the test's source:\n\
         \x20 ```rust\n\
         \x20 assert_eq!(thing(), 1);\n\
         \x20 ```\n\
         {extra}\n"
    )
}

const FILES: &str = "- Create: `src/new.rs`\n- Modify: `src/lib.rs:10-20`\n- Test: `tests/new.rs`";

fn source(file: &str, text: String) -> PacketSource {
    PacketSource {
        file: file.to_owned(),
        text,
    }
}

fn codes(plan: &str, packets: &[PacketSource]) -> Vec<&'static str> {
    let tree = tree();
    lint(plan, packets, Some(&tree))
        .unwrap()
        .into_iter()
        .map(|finding| finding.code)
        .collect()
}

fn codes_of(text: String) -> Vec<&'static str> {
    codes("", &[source("01-thing.md", text)])
}

#[test]
fn a_valid_packet_has_no_findings() {
    assert_eq!(codes_of(packet_text(FILES, "")), Vec::<&str>::new());
}

#[test]
fn a_todo_is_a_placeholder() {
    let text = packet_text(FILES, "- [ ] **Step 3: Write minimal implementation** TODO");
    assert_eq!(codes_of(text), [PLACEHOLDER]);
}

#[test]
fn deferred_prose_is_a_placeholder() {
    for phrase in [
        "Same signature as in Interfaces",
        "Run: `cargo test` (run at execution)",
        "Check the callers during execution",
    ] {
        let text = packet_text(FILES, &format!("- [ ] **Step 4: Run** {phrase}"));
        assert_eq!(codes_of(text), [PLACEHOLDER], "{phrase}");
    }
}

#[test]
fn a_stub_macro_is_a_placeholder() {
    let text = packet_text(FILES, "  ```rust\n  fn thing() -> u32 { todo!() }\n  ```");
    assert_eq!(codes_of(text), [PLACEHOLDER]);
}

#[test]
fn an_unfilled_number_marker_is_flagged() {
    let text = packet_text(FILES, "- [ ] **Step 2: Run** `cargo test --test t<NNN>`");
    assert_eq!(codes_of(text), [NUMBER_PLACEHOLDER]);
}

#[test]
fn readers_without_a_code_block_are_flagged() {
    let text = packet_text(FILES, "").replace("  ```\n  src/lib.rs:12:thing\n  ```\n", "");
    let findings = lint("", &[source("01-thing.md", text)], Some(&tree())).unwrap();
    let [finding] = findings.as_slice() else {
        panic!("expected one finding, was: {findings:?}");
    };
    assert_eq!(finding.code, READERS_WITHOUT_OUTPUT);
    for tool in ["`graph_explore`", "`git grep -n`"] {
        assert!(finding.message.contains(tool), "{}", finding.message);
    }
}

#[test]
fn a_packet_without_readers_is_flagged() {
    let text = packet_text(FILES, "");
    let (head, rest) = text.split_once("**Readers:**").unwrap();
    let (_, tail) = rest.split_once("**Interfaces:**").unwrap();
    assert_eq!(
        codes_of(format!("{head}**Interfaces:**{tail}")),
        [READERS_MISSING]
    );
}

#[test]
fn a_sketch_needs_a_reason() {
    for marker in ["**Sketch:**", "**Sketch:** boilerplate", "**Sketch:** —"] {
        let text = packet_text(FILES, &format!("- [ ] **Step 3: Implement** {marker}"));
        assert_eq!(codes_of(text), [SKETCH_WITHOUT_REASON], "{marker}");
    }
    let reasoned = packet_text(
        FILES,
        "- [ ] **Step 3: Implement** **Sketch:** forty near-identical match arms follow the one shown",
    );
    assert_eq!(codes_of(reasoned), Vec::<&str>::new());
}

#[test]
fn create_of_an_existing_file_is_flagged() {
    let files = "- Create: `src/lib.rs`\n- Test: `tests/new.rs`";
    assert_eq!(codes_of(packet_text(files, "")), [CREATE_EXISTS]);
}

#[test]
fn modify_of_a_missing_file_is_flagged() {
    let files = "- Modify: `src/ghost.rs:1-9`\n- Test: `tests/new.rs`";
    assert_eq!(codes_of(packet_text(files, "")), [MODIFY_MISSING]);
}

#[test]
fn modify_of_a_file_an_earlier_packet_creates_is_allowed() {
    let first = packet_text("- Create: `src/new.rs`", "");
    let second = packet_text("- Modify: `src/new.rs`", "");
    let found = codes("", &[source("01-a.md", first), source("02-b.md", second)]);
    assert_eq!(found, Vec::<&str>::new());
}

#[test]
fn a_test_in_a_file_above_the_hook_limit_is_flagged() {
    let files = "- Modify: `src/big.rs`\n- Test: `src/big.rs`";
    assert_eq!(codes_of(packet_text(files, "")), [TEST_IN_OVERSIZED_FILE]);
}

#[test]
fn modifying_an_oversized_test_file_is_flagged_even_without_a_test_line() {
    let files = "- Modify: `tests/big.rs:5-9`";
    assert_eq!(codes_of(packet_text(files, "")), [TEST_IN_OVERSIZED_FILE]);
}

#[test]
fn modifying_an_oversized_source_file_without_new_tests_is_allowed() {
    let files = "- Modify: `src/big.rs:5-9`\n- Test: `tests/small.rs`";
    assert_eq!(codes_of(packet_text(files, "")), Vec::<&str>::new());
}

/// A repo where every file is over the hook limit.
struct AllBig;

impl RepoFiles for AllBig {
    fn len(&self, _path: &str) -> Result<Option<u64>, Failure> {
        Ok(Some(HOOK_LIMIT_BYTES))
    }
}

#[test]
fn a_file_is_a_test_by_the_words_of_its_name() {
    let flagged = |path: &str| {
        let packets = [source(
            "01-thing.md",
            packet_text(&format!("- Modify: `{path}`"), ""),
        )];
        let found = lint("", &packets, Some(&AllBig)).unwrap();
        found.iter().any(|f| f.code == TEST_IN_OVERSIZED_FILE)
    };
    for path in [
        "tests/cli/plan.rs",
        "web/__tests__/form.tsx",
        "pkg/store_test.go",
        "test_store.py",
        "src/store.test.ts",
        "src/store.spec.ts",
        "app/StoreTest.kt",
        "src/tests.rs",
    ] {
        assert!(flagged(path), "{path}");
    }
    for path in [
        "src/inspect.rs",
        "src/action/context/inspect_scan.rs",
        "src/latest.rs",
        "src/domain/agent/spec.rs",
        "src/special_case.rs",
        "docs/guides/context-inspect.md",
        ".config/nextest.toml",
    ] {
        assert!(!flagged(path), "{path}");
    }
}

#[test]
fn file_rules_are_skipped_without_a_repo_tree() {
    let files = "- Create: `src/lib.rs`\n- Modify: `src/ghost.rs`";
    let packets = [source("01-thing.md", packet_text(files, ""))];
    assert!(lint("", &packets, None).unwrap().is_empty());
}

const PLAN: &str = "\
# Plan

## Interfaces

| Signature | Produced by | Consumed by |
| --- | --- | --- |
| `fn thing() -> u32` | 1 | 2, 3 |

### Wave 1 — base

| Task | Points | Blocked by | Outcome |
| --- | ---: | --- | --- |
| `tasks/01-thing.md` | 1 | — | thing |

### Wave 2 — users

| Task | Points | Blocked by | Outcome |
| --- | ---: | --- | --- |
| `tasks/02-user.md` | 1 | 1 | uses it |
| `tasks/03-later.md` | 1 | Task 2 | uses it too |
";

fn three_packets() -> Vec<PacketSource> {
    ["01-thing.md", "02-user.md", "03-later.md"]
        .into_iter()
        .map(|file| source(file, packet_text("- Test: `tests/new.rs`", "")))
        .collect()
}

#[test]
fn consumers_that_wait_for_the_producer_pass_even_transitively() {
    assert_eq!(codes(PLAN, &three_packets()), Vec::<&str>::new());
}

#[test]
fn a_consumer_without_the_producer_in_its_dependencies_is_flagged() {
    let plan = PLAN.replace("| 1 | uses it |", "| — | uses it |");
    let tree = tree();
    let findings = lint(&plan, &three_packets(), Some(&tree)).unwrap();
    // Task 2 no longer waits for 1; task 3 waits only for 2, so it is lost too.
    let flagged: Vec<(&str, &str)> = findings
        .iter()
        .map(|finding| (finding.subject.as_str(), finding.code))
        .collect();
    assert_eq!(
        flagged,
        [
            ("02-user.md", MISSING_DEPENDENCY),
            ("03-later.md", MISSING_DEPENDENCY)
        ]
    );
    assert!(
        findings[0].message.contains("task 2"),
        "{}",
        findings[0].message
    );
    assert!(findings[0].message.contains("fn thing() -> u32"));
}

#[test]
fn a_signature_a_packet_consumes_counts_as_a_consumer() {
    let plan = PLAN.replace("| 2, 3 |", "| — |");
    let mut packets = three_packets();
    packets[1].text = packet_text("- Test: `tests/new.rs`", "").replace(
        "- Consumes: none",
        "- Consumes: `fn thing()\n  -> u32` from task 1",
    );
    let plan = plan.replace("| 1 | uses it |", "| — | uses it |");
    assert_eq!(codes(&plan, &packets), [MISSING_DEPENDENCY]);
}

fn context_packet(entries: &str) -> PacketSource {
    PacketSource {
        file: "01-thing.md".to_owned(),
        text: format!("### Task 1: Thing\n**Context:**\n{entries}\n**Readers:**\n"),
    }
}

fn context_catalog() -> ContextCatalog {
    ContextCatalog {
        profiles: ["lean".to_owned()].into(),
        sources: [
            "skill:ivar-plan-feature".to_owned(),
            "memory:a.md#L1-9".to_owned(),
        ]
        .into(),
        resolved: Default::default(),
    }
}

fn context_codes(entries: &str) -> Vec<&'static str> {
    lint_context(&[context_packet(entries)], &context_catalog())
        .iter()
        .map(|f| f.code)
        .collect()
}

#[test]
fn a_context_with_known_ids_and_reasons_is_clean() {
    let entries = "- profile: lean — only reads code\n\
        - include: `skill:ivar-plan-feature` — it plans\n\
        - exclude: `memory:a.md` — unrelated\n\
        - profile: none — whole session context";
    assert!(context_codes(entries).is_empty());
}

#[test]
fn a_context_rejects_an_unknown_id() {
    assert_eq!(
        context_codes("- include: `skill:nope` — needed"),
        [CONTEXT_UNKNOWN_ID]
    );
    assert_eq!(
        context_codes("- profile: ghost — needed"),
        [CONTEXT_UNKNOWN_ID]
    );
}

#[test]
fn a_context_entry_needs_a_why() {
    assert_eq!(
        context_codes("- include: `skill:ivar-plan-feature`"),
        [CONTEXT_WITHOUT_WHY]
    );
    assert_eq!(context_codes("- profile: lean —"), [CONTEXT_WITHOUT_WHY]);
}

#[test]
fn a_context_rejects_an_unknown_kind() {
    assert_eq!(
        context_codes("- grant: `skill:ivar-plan-feature` — x"),
        [CONTEXT_MALFORMED]
    );
}

#[test]
fn a_packet_without_a_context_section_is_not_checked() {
    let packet = PacketSource {
        file: "01-thing.md".to_owned(),
        text: "### Task 1: Thing\n".to_owned(),
    };
    assert!(!declares_context(std::slice::from_ref(&packet)));
    assert!(lint_context(&[packet], &context_catalog()).is_empty());
}
