#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;

use tempfile::{TempDir, tempdir};

use super::*;
use crate::domain::graph::{Edge, EdgeKind, Provenance, Span, Symbol, SymbolKind};
use crate::infra::graph::parser::SupportedLanguage;
use crate::store::graph::extractor::extract_file;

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
            is_exported: *kind != "const",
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

/// A hall indexed from `files` by the real extractor, so unlinked calls are
/// stored under the names indexing gives them.
fn indexed(files: &[(&str, &str)]) -> (GraphDb, TempDir) {
    let temp = tempdir().expect("create temp dir");
    let repo_dir = temp.path().join("api");
    fs::create_dir_all(&repo_dir).expect("create repo dir");
    let db = GraphDb::open_in_memory().expect("open memory db");
    db.insert_repo("api", repo_dir.to_str().unwrap(), "main", None)
        .expect("insert repo");
    for (path, content) in files {
        fs::write(repo_dir.join(path), content).expect("write source");
        let extension = path.rsplit('.').next().unwrap();
        let language = SupportedLanguage::from_extension(extension).expect("language");
        let extracted = extract_file("api", path, content, language).expect("extract");
        db.index_extracted_file(
            "api",
            path,
            "h",
            1,
            content.len() as i64,
            content,
            false,
            &extracted,
        )
        .expect("index file");
    }
    db.relink_dangling_edges("api").expect("relink");
    (db, temp)
}

#[test]
fn explore_keeps_an_unlinked_http_call() {
    let (db, temp) = indexed(&[(
        "start.ts",
        "export function start(id: string) {\n  apiRequest(`/users/${id}`);\n  \
         fetch('/v1.0/health');\n}\n",
    )]);

    let (flows, relations) = explored(&db, &temp);

    let requests = ["GET /users/:param", "GET /v1.0/health"];
    assert_eq!(flows, requests);
    assert_eq!(relations, requests);
}

#[test]
fn explore_keeps_calls_through_a_ts_module_or_object() {
    let (db, temp) = indexed(&[
        ("api.ts", "export function fetchUser() {}\n"),
        (
            "client.ts",
            "const client = { send() {} };\nexport default client;\n",
        ),
        (
            "start.ts",
            "import * as api from './api';\nimport client from './client';\n\
             export function start(out: string[]) {\n  api.fetchUser();\n  \
             client.send();\n  api.missing();\n  out.push('a');\n}\n",
        ),
    ]);

    let (flows, _) = explored(&db, &temp);

    assert_eq!(flows, ["api.fetchUser", "client.send"]);
}

// Halls have local constants called `out` and `lines`, and functions called `push`. If any
// constant counted, `out.push` and `lines.push` would be listed again.
#[test]
fn only_an_exported_constant_keeps_a_call_through_it() {
    let (db, temp) = indexed(&[
        (
            "lib.ts",
            "export const log = { warn() {} };\nexport function push() {}\n\
             const out: string[] = [];\n",
        ),
        (
            "start.ts",
            "import { log } from './lib';\nexport function start(out: string[]) {\n  \
             log.warn();\n  log.missing();\n  out.push('a');\n}\n",
        ),
    ]);

    assert_eq!(explored(&db, &temp).0, ["log.warn"]);
}

#[test]
fn a_rust_file_name_alone_does_not_keep_a_call() {
    let (db, temp) = indexed(&[
        ("path.rs", "pub fn join() {}\n"),
        ("start.rs", "fn start(path: P) {\n    path.join();\n}\n"),
    ]);

    assert!(explored(&db, &temp).0.is_empty());
}

#[test]
fn explore_keeps_a_self_call_to_a_hall_function() {
    let (db, temp) = indexed(&[
        (
            "store.rs",
            "struct Store;\nimpl Store {\n    fn open() {}\n}\n",
        ),
        (
            "start.rs",
            "impl Store {\n    fn start() {\n        Self::open();\n        \
             Self::default();\n    }\n}\n",
        ),
    ]);

    assert_eq!(explored(&db, &temp).0, ["Self.open"]);
}
