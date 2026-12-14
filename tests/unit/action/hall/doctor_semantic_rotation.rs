//! `ivar doctor --semantic` on a hall with more sources than one run sends:
//! what the next run sends first, and what it keeps.

use super::*;

const PAGES: usize = 70;
/// Makes a page big enough that one prompt holds only some of [`PAGES`].
const PADDING: usize = 2_000;

fn page(n: usize) -> String {
    format!("docs/memory/decision/page-{n:02}.md")
}

fn id(n: usize) -> String {
    format!("memory:{}", page(n))
}

fn write_pages(root: &Utf8Path) {
    for n in 0..PAGES {
        let body = format!("# Page {n}\n{}\n", "x".repeat(PADDING));
        std::fs::write(root.join(page(n)), body).unwrap();
    }
}

/// A page of numbered lines, longer than one piece.
fn long_page(lines: usize) -> String {
    (0..lines).map(|n| format!("rule {n:05}.\n")).collect()
}

fn sent(agent: &Agent, n: usize) -> bool {
    agent.prompt().contains(&format!("## {}\n", id(n)))
}

fn stored_proposals(root: &Utf8Path) -> usize {
    crate::store::context_proposals::list(&Layout::at(root.to_path_buf()))
        .unwrap()
        .0
        .len()
}

/// The run happened, and both outputs say what it could not keep.
fn assert_unsaved(outcome: &DoctorOutcome, why: &str) {
    let status = outcome.semantic.as_ref().unwrap();
    let reason = status.reason.clone().unwrap_or_default();
    assert!(status.evaluated() && reason.starts_with(why), "{reason}");
    let text = human(outcome);
    assert!(text.contains(&reason), "{text}");
    assert!(!text.contains("unavailable"), "{text}");
}

#[test]
fn successive_runs_send_what_is_not_covered_first_and_keep_what_earlier_runs_found() {
    let (_guard, root) = hall();
    write_pages(&root);
    // Pages 30 and 31 are in the first batch and not among the covered
    // sources that fill up the second.
    let finding = format!(
        r#"{{"code":"context.conflict","source_ids":["{}","{}"],"confidence":"high","action":""}}"#,
        id(30),
        id(31)
    );
    let proposal = format!(
        r#"{{"schema_version":1,"id":"x","layer":"semantic","origin":{{"path":"{path}","source":"{source}"}},"destination":{{"path":"{path}","source":"{source}","kind":"memory","exists":true}},"reason":"why","evidence":["context.conflict"],"sources":[],"applicable":false,"created_at":"x"}}"#,
        path = page(30),
        source = id(30)
    );
    let agent = Agent::install(&root, &response(&finding, &proposal));

    let first = agent.doctor(&root, &semantic());

    let status = first.semantic.as_ref().unwrap();
    let total = status.total;
    let covered = status.covered;
    assert!((35..60).contains(&covered), "{covered}");
    assert!((PAGES + 2..=80).contains(&total), "{total}");
    let text = human(&first);
    let expected = format!(
        "Covered {covered} of {total} canonical sources; run again to cover the remaining {}.",
        total - covered
    );
    assert!(text.contains(&expected), "{text}");
    let left: Vec<usize> = (0..PAGES).filter(|n| !sent(&agent, *n)).collect();
    assert!(!left.is_empty() && !left.contains(&30) && !left.contains(&31));

    agent.respond(&response("", ""));
    let second = agent.doctor(&root, &semantic());

    assert!(left.iter().all(|n| sent(&agent, *n)), "what was left goes");
    assert!(!sent(&agent, 30) && !sent(&agent, 31));
    let status = second.semantic.as_ref().unwrap();
    assert_eq!((status.covered, status.total), (total, total));
    assert!(!human(&second).contains("run again"));
    assert!(human(&second).contains("Covered all"), "{}", human(&second));
    assert_eq!(semantic_findings(&second).len(), 1);
    assert_eq!(stored_proposals(&root), 1);

    let third = agent.doctor(&root, &semantic());
    assert_eq!(agent.runs(), 2, "everything is covered and unchanged");
    assert!(third.semantic.as_ref().unwrap().cached());
    assert_eq!(semantic_findings(&third).len(), 1);

    std::fs::write(root.join(page(30)), "# Page 30, edited\n").unwrap();
    let fourth = agent.doctor(&root, &semantic());
    assert_eq!(agent.runs(), 3);
    assert!(sent(&agent, 30), "a changed source is uncovered again");
    assert!(semantic_findings(&fourth).is_empty());
    assert_eq!(stored_proposals(&root), 0);
}

#[test]
fn a_new_skill_version_starts_coverage_over() {
    let (_guard, root) = hall();
    write_pages(&root);
    let agent = Agent::install(&root, &response("", ""));
    agent.doctor(&root, &semantic());
    let left: Vec<usize> = (0..PAGES).filter(|n| !sent(&agent, *n)).collect();
    // A finding between two pages only the second run sends.
    let finding = format!(
        r#"{{"code":"context.conflict","source_ids":["{}","{}"],"confidence":"high","action":""}}"#,
        id(left[0]),
        id(left[1])
    );
    agent.respond(&response(&finding, ""));
    let all = agent.doctor(&root, &semantic());
    let status = all.semantic.as_ref().unwrap();
    assert_eq!(status.covered, status.total);
    assert_eq!(semantic_findings(&all).len(), 1);

    // The cache as another version of the skill left it: its key differs too.
    let path = Layout::at(root.clone()).context_semantic_cache();
    let mut cache: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    cache["skill_version"] = "version-a".into();
    cache["key"] = "version-a".into();
    std::fs::write(&path, cache.to_string()).unwrap();
    agent.respond(&response("", ""));

    let first = agent.doctor(&root, &semantic());
    let status = first.semantic.as_ref().unwrap();
    assert!(
        status.covered < status.total,
        "what the old skill read does not count"
    );
    assert!(semantic_findings(&first).is_empty(), "nor what it found");

    let second = agent.doctor(&root, &semantic());
    assert!(left.iter().all(|n| sent(&agent, *n)), "what was left goes");
    let status = second.semantic.as_ref().unwrap();
    assert_eq!(status.covered, status.total);

    let third = agent.doctor(&root, &semantic());
    assert!(third.semantic.as_ref().unwrap().cached());
    assert_eq!(agent.runs(), 4);
}

#[test]
fn a_batch_whose_proposals_were_not_saved_is_sent_again() {
    let (_guard, root) = hall();
    let proposals = Layout::at(root.clone()).context_proposals_dir();
    std::fs::create_dir_all(proposals.parent().unwrap()).unwrap();
    std::fs::write(&proposals, "not a directory").unwrap();
    let agent = Agent::install(&root, &stale_and_conflict());

    let first = agent.doctor(&root, &semantic());

    let status = first.semantic.as_ref().unwrap();
    assert_eq!(status.covered, 0);
    assert!(status.proposals.is_empty());
    assert_eq!(semantic_findings(&first).len(), 2);
    assert_unsaved(&first, "proposals could not be saved: ");

    std::fs::remove_file(&proposals).unwrap();
    let second = agent.doctor(&root, &semantic());

    assert_eq!(agent.runs(), 2);
    let status = second.semantic.as_ref().unwrap();
    assert_eq!(status.covered, status.total);
    assert_eq!(stored_proposals(&root), 1);
}

#[test]
fn a_source_too_long_for_one_prompt_is_read_across_runs() {
    let (_guard, root) = hall();
    std::fs::write(root.join(page(0)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &stale_long_page());

    let first = agent.doctor(&root, &semantic());

    assert!(agent.prompt().contains("rule 00000."));
    assert!(!agent.prompt().contains("rule 07999."));
    let json = serde_json::to_value(&first).unwrap();
    assert_eq!(json["semantic"]["clipped"], 1, "{}", json["semantic"]);
    let status = first.semantic.as_ref().unwrap();
    let (covered, total) = (status.covered, status.total);
    assert_eq!(covered, total - 1, "a source read in part is not covered");
    let expected = format!(
        "Covered {covered} of {total} canonical sources (1 of the rest read in part: too long to send whole); run again to cover the remaining 1."
    );
    assert!(human(&first).contains(&expected), "{}", human(&first));

    agent.respond(&response("", ""));
    let second = agent.doctor(&root, &semantic());

    assert!(!agent.prompt().contains("rule 00000."), "not read twice");
    assert!(agent.prompt().contains("rule 07999."), "the rest is sent");
    let status = second.semantic.as_ref().unwrap();
    assert_eq!((status.covered, status.clipped), (status.total, 0));
    assert_eq!(
        semantic_findings(&second).len(),
        1,
        "what the first piece raised stands"
    );

    let third = agent.doctor(&root, &semantic());
    assert!(third.semantic.as_ref().unwrap().cached());
    assert_eq!(agent.runs(), 2);
}

#[test]
fn a_piece_read_again_keeps_only_what_is_raised_again() {
    let (_guard, root) = hall();
    std::fs::write(root.join(page(0)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &response("", ""));
    agent.doctor(&root, &semantic());
    // Raised, with a proposal, on the last piece.
    let proposal = format!(
        r#"{{"schema_version":1,"id":"x","layer":"semantic","origin":{{"path":"{path}","source":"{source}"}},"destination":{{"path":"{path}","source":"{source}","kind":"memory","exists":true}},"reason":"why","evidence":[],"sources":[],"applicable":false,"created_at":"x"}}"#,
        path = page(0),
        source = id(0)
    );
    let raised = response(
        &format!(
            r#"{{"code":"context.scope_too_broad","source_ids":["{}"],"confidence":"high","action":""}}"#,
            id(0)
        ),
        &proposal,
    );
    let mut runs = 1;
    while !agent.prompt().contains("rule 07999.") {
        agent.respond(&raised);
        agent.doctor(&root, &semantic());
        runs += 1;
        assert!(runs < 6);
    }
    assert_eq!(stored_proposals(&root), 1);

    // Any change to the hall starts another run, and each one reads on.
    agent.respond(&response("", ""));
    for n in 0..runs {
        std::fs::write(root.join(OLD), format!("{OLD_BODY}{n}\n")).unwrap();
        let outcome = agent.doctor(&root, &semantic());
        let status = outcome.semantic.as_ref().unwrap();
        assert_eq!((status.covered, status.clipped), (status.total, 0));
        let stands = !agent.prompt().contains("rule 07999.");
        if !stands {
            assert!(semantic_findings(&outcome).is_empty(), "not raised again");
            assert_eq!(stored_proposals(&root), 0);
            return;
        }
        assert_eq!(semantic_findings(&outcome).len(), 1, "another piece");
        assert_eq!(stored_proposals(&root), 1);
    }
    panic!("the last piece was never read again");
}

#[test]
fn a_later_piece_shares_the_prompt_with_other_sources() {
    let (_guard, root) = hall();
    std::fs::write(root.join(page(0)), long_page(24_000)).unwrap();
    let agent = Agent::install(&root, &response("", ""));
    agent.doctor(&root, &semantic());

    agent.doctor(&root, &semantic());

    let prompt = agent.prompt();
    assert!(!prompt.contains("rule 00000."), "a later piece");
    assert!(prompt.contains(&format!("## {OLD_ID}\n")));
    assert!(prompt.contains(&format!("## {NEW_ID}\n")));
}

/// Run until every source is covered.
fn cover(agent: &Agent, root: &Utf8Path) {
    for _ in 0..8 {
        let status = agent.doctor(root, &semantic()).semantic.unwrap();
        if status.covered == status.total {
            return;
        }
    }
    panic!("never covered");
}

#[test]
fn covered_sources_take_turns_however_big_the_hall() {
    let (_guard, root) = hall();
    write_pages(&root);
    std::fs::write(root.join(page(99)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &response("", ""));
    cover(&agent, &root);

    let mut pages = std::collections::BTreeSet::new();
    let (mut first, mut last) = (false, false);
    // Any change starts another run; this one keeps to one small source.
    for n in 0..16 {
        std::fs::write(root.join(OLD), format!("{OLD_BODY}{n}\n")).unwrap();
        agent.doctor(&root, &semantic());
        pages.extend((0..PAGES).filter(|n| sent(&agent, *n)));
        first |= agent.prompt().contains("rule 00000.");
        last |= agent.prompt().contains("rule 07999.");
    }

    assert!(first && last, "each piece is read again: {first} {last}");
    assert_eq!(pages.len(), PAGES, "and each page");
}

#[test]
fn a_piece_is_read_beside_other_sources_each_time() {
    const COMPANIONS: usize = 30;
    let (_guard, root) = hall();
    for n in 1..=COMPANIONS {
        let body = format!("# Page {n}\n{}\n", "x".repeat(PADDING));
        std::fs::write(root.join(page(n)), body).unwrap();
    }
    std::fs::write(root.join(page(0)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &response("", ""));
    cover(&agent, &root);

    let mut beside = Vec::new();
    // An edit to its end starts the long source over: the same first piece.
    for n in 0..4 {
        std::fs::write(root.join(page(0)), format!("{}{n}\n", long_page(8_000))).unwrap();
        agent.doctor(&root, &semantic());
        assert!(agent.prompt().contains("rule 00000."));
        let pages: std::collections::BTreeSet<usize> =
            (1..=COMPANIONS).filter(|n| sent(&agent, *n)).collect();
        beside.push(pages);
    }

    assert!(beside.windows(2).all(|two| two[0] != two[1]), "{beside:?}");
    let met: std::collections::BTreeSet<usize> = beside.iter().flatten().copied().collect();
    assert_eq!(met.len(), COMPANIONS, "{beside:?}");
}

/// Four sources of which two fit beside a piece: sent least recently first
/// and nothing else, the same two go with it every time.
#[test]
fn every_source_takes_a_turn_beside_each_piece() {
    let (_guard, root) = hall();
    for n in 1..=4 {
        let body = format!("# Page {n}\n{}\n", "x".repeat(20_000));
        std::fs::write(root.join(page(n)), body).unwrap();
    }
    std::fs::write(root.join(page(0)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &response("", ""));
    cover(&agent, &root);

    let mut beside = [vec![], vec![]];
    for n in 0..24 {
        std::fs::write(root.join(OLD), format!("{OLD_BODY}{n}\n")).unwrap();
        agent.doctor(&root, &semantic());
        let pages: Vec<usize> = (1..=4).filter(|n| sent(&agent, *n)).collect();
        for (piece, marker) in ["rule 00000.", "rule 07999."].iter().enumerate() {
            if agent.prompt().contains(marker) {
                beside[piece].push(pages.clone());
            }
        }
    }

    for sends in &beside {
        let met: std::collections::BTreeSet<usize> =
            sends.iter().take(4).flatten().copied().collect();
        assert_eq!(met.len(), 4, "within as many sends as sources: {beside:?}");
    }
}

fn stale_long_page() -> String {
    response(
        &format!(
            r#"{{"code":"context.stale_semantic","source_ids":["{}","{NEW_ID}"],"confidence":"high","action":""}}"#,
            id(0)
        ),
        "",
    )
}

#[test]
fn an_edit_to_a_source_read_in_part_starts_it_over() {
    let (_guard, root) = hall();
    std::fs::write(root.join(page(0)), long_page(8_000)).unwrap();
    let agent = Agent::install(&root, &stale_long_page());
    agent.doctor(&root, &semantic());

    std::fs::write(root.join(page(0)), format!("new\n{}", long_page(8_000))).unwrap();
    agent.respond(&response("", ""));
    let outcome = agent.doctor(&root, &semantic());

    assert!(
        agent.prompt().contains("rule 00000."),
        "read from the start"
    );
    assert!(semantic_findings(&outcome).is_empty());
}

#[test]
fn policy_is_sent_however_many_candidates_wait() {
    let (_guard, root) = hall();
    write_pages(&root);
    std::fs::write(
        root.join("HALL.md"),
        "<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n",
    )
    .unwrap();
    let agent = Agent::install(&root, &response("", ""));

    let outcome = agent.doctor(&root, &semantic());

    let status = outcome.semantic.as_ref().unwrap();
    assert!(
        status.covered < status.total,
        "candidates are still waiting"
    );
    assert!(agent.prompt().contains("Never force-push."));
}

#[test]
fn a_cache_that_cannot_be_written_leaves_the_coverage_as_it_was() {
    let (_guard, root) = hall();
    let cache = Layout::at(root.clone()).context_semantic_cache();
    std::fs::create_dir_all(cache.join("in-the-way")).unwrap();
    let agent = Agent::install(&root, &response("", ""));

    let outcome = agent.doctor(&root, &semantic());

    let status = outcome.semantic.as_ref().unwrap();
    assert!(status.total > 0);
    assert_eq!(status.covered, 0, "nothing was persisted");
    assert_unsaved(&outcome, "coverage could not be saved: ");
}

#[test]
fn a_cut_policy_source_is_not_counted_as_read_in_part() {
    let (_guard, root) = hall();
    let rules = "Never force-push.\n".repeat(10_000);
    std::fs::write(
        root.join("HALL.md"),
        format!("<!-- ivar:policy:start -->\n{rules}<!-- ivar:policy:end -->\n"),
    )
    .unwrap();
    let agent = Agent::install(&root, &response("", ""));

    let outcome = agent.doctor(&root, &semantic());

    assert!(agent.prompt().contains("(cut here"), "the policy was cut");
    assert_eq!(outcome.semantic.as_ref().unwrap().clipped, 0);
}
