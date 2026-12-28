#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;

use tempfile::{TempDir, tempdir};

use super::*;
use crate::domain::graph::{Edge, EdgeKind, Provenance, Span, Symbol, SymbolKind};

const HALL: &[(&str, &str)] = &[
    ("helper", "fn"),
    ("Store", "struct"),
    ("paths", "mod"),
    ("limit", "const"),
    // Names that make `Vec::new` and `out.push` match on the last part alone.
    ("new", "fn"),
    ("push", "method"),
];

/// A hall where `start` calls each of `calls` and the index linked only those
/// whose name is in `linked`, all of them to `helper`.
fn hall(symbols: &[(&str, &str)], calls: &[&str], linked: &[&str]) -> (GraphDb, TempDir, i64) {
    let temp = tempdir().expect("create temp dir");
    let repo_dir = temp.path().join("api");
    fs::create_dir_all(&repo_dir).expect("create repo dir");
    let content = "fn start() {}\n";
    fs::write(repo_dir.join("lib.rs"), content).expect("write source");

    let db = GraphDb::open_in_memory().expect("open memory db");
    db.insert_repo("api", repo_dir.to_str().unwrap(), "main", None)
        .expect("insert repo");
    let file_id = db
        .upsert_file("api", "lib.rs", "h", 1, content.len() as i64)
        .expect("upsert file");
    let symbols: Vec<Symbol> = std::iter::once(&("start", "fn"))
        .chain(symbols)
        .map(|(name, kind)| Symbol {
            id: None,
            file_id: Some(file_id),
            repo: "api".to_owned(),
            name: (*name).to_owned(),
            kind: match *kind {
                "fn" => SymbolKind::Fn,
                "method" => SymbolKind::Method,
                "struct" => SymbolKind::Struct,
                "enum" => SymbolKind::Enum,
                "class" => SymbolKind::Class,
                "trait" => SymbolKind::Trait,
                "interface" => SymbolKind::Interface,
                "mod" => SymbolKind::Mod,
                "const" => SymbolKind::Const,
                other => SymbolKind::Other(other.to_owned()),
            },
            scope: None,
            signature: None,
            docstring: None,
            span: Span::new(1, 1, 1, 14),
            is_exported: true,
            complexity: None,
        })
        .collect();
    let ids = db.insert_symbols(&symbols).expect("insert symbols");
    let start = ids[0];
    let helper = symbols
        .iter()
        .position(|symbol| symbol.name == "helper")
        .map(|at| ids[at]);
    let edges: Vec<Edge> = calls
        .iter()
        .enumerate()
        .map(|(at, call)| Edge {
            id: None,
            file_id: Some(file_id),
            repo: "api".to_owned(),
            from_symbol_id: Some(start),
            to_symbol_id: helper.filter(|_| linked.contains(call)),
            to_name: Some((*call).to_owned()),
            kind: EdgeKind::Calls,
            provenance: Provenance::Extracted,
            line: at + 1,
            col: 1,
            confidence: 1.0,
        })
        .collect();
    db.insert_edges(&edges).expect("insert edges");
    (db, temp, start)
}

/// The calls `start` is shown making, in `call_flows` and `direct_relations`,
/// each in call order.
fn explored(db: &GraphDb, temp: &TempDir) -> (Vec<String>, Vec<String>) {
    let result = explore(db, temp.path(), "start", Some("api")).expect("explore");
    let mut flows = result.call_flows;
    flows.sort_by_key(|flow| flow.line);
    let mut relations = result.direct_relations;
    relations.sort_by_key(|relation| relation.line);
    (
        flows.into_iter().map(|flow| flow.callee).collect(),
        relations
            .into_iter()
            .map(|relation| relation.target.symbol_name)
            .collect(),
    )
}

#[test]
fn explore_lists_only_the_unlinked_calls_a_hall_symbol_could_be() {
    let kept = ["helper", "Store::open", "Store.open", "paths::helper"];
    let dropped = [
        "println",
        "Vec::new",
        "out.push",
        "paths::missing",
        "paths::limit",
        "limit.helper",
    ];
    let calls: Vec<&str> = kept.iter().chain(&dropped).copied().collect();
    let (db, temp, start) = hall(HALL, &calls, &[]);

    let (flows, relations) = explored(&db, &temp);

    assert_eq!(flows, kept);
    assert_eq!(relations, kept);
    let callees = query::get_callees(&db, start).expect("callees");
    assert_eq!(callees.len(), calls.len(), "callees lists every call");
}

#[test]
fn only_the_last_two_parts_of_a_name_count() {
    let calls = ["app::Store::open", "Store.inner.open"];
    let (db, temp, _) = hall(HALL, &calls, &[]);

    assert_eq!(explored(&db, &temp).0, ["app::Store::open"]);
}

#[test]
fn every_type_kind_and_a_module_method_keep_a_call() {
    let symbols = [
        ("E", "enum"),
        ("C", "class"),
        ("T", "trait"),
        ("I", "interface"),
        ("M", "impl"),
        ("paths", "mod"),
        ("join", "method"),
        ("Alias", "type_alias"),
    ];
    let calls = [
        "E::a",
        "C.a",
        "T::a",
        "I.a",
        "M::a",
        "paths::join",
        "Alias::a",
    ];
    let (db, temp, _) = hall(&symbols, &calls, &[]);

    assert_eq!(explored(&db, &temp).0, calls[..6]);
}

#[test]
fn a_linked_call_is_never_left_out() {
    let calls = ["out.push"];
    let (db, temp, _) = hall(HALL, &calls, &calls);

    let (flows, relations) = explored(&db, &temp);

    // A linked call is named after its target, not the call site.
    assert_eq!(flows, ["helper"]);
    assert_eq!(relations, ["helper"]);
}
