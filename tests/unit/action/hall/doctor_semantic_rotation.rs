//! `ivar doctor --semantic` on a hall with more sources than one run sends:
//! what the next run sends first, and what it keeps.

use super::*;

const PAGES: usize = 70;

fn page(n: usize) -> String {
    format!("docs/memory/decision/page-{n:02}.md")
}

fn id(n: usize) -> String {
    format!("memory:{}", page(n))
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

#[test]
fn successive_runs_send_what_is_not_covered_first_and_keep_what_earlier_runs_found() {
    let (_guard, root) = hall();
    for n in 0..PAGES {
        std::fs::write(root.join(page(n)), format!("# Page {n}\n")).unwrap();
    }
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
    assert_eq!(status.covered, 40);
    assert!((PAGES + 2..=80).contains(&total), "{total}");
    let text = human(&first);
    let expected = format!(
        "Covered 40 of {total} canonical sources; run again to cover the remaining {}.",
        total - 40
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
