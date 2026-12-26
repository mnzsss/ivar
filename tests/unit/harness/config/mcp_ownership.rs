//! Which entries of a provider's MCP config `ivar` owns: the user's servers
//! survive every write and removal.

use camino::Utf8Path;
use serde_json::{Value, json};

use super::*;

/// Each JSON format: the provider, its file and its servers key.
const FORMATS: [(Provider, &str, &str); 3] = [
    (Provider::ClaudeCode, ".mcp.json", "mcpServers"),
    (Provider::OpenCode, "opencode.json", "mcp"),
    (Provider::Omp, ".omp/mcp.json", "mcpServers"),
];

fn docs() -> McpServerDef {
    McpServerDef::new("docs", "local").command("npx")
}

fn read(path: &Utf8Path) -> Value {
    serde_json::from_str(&fs::read_text(path).unwrap().unwrap()).unwrap()
}

fn put(path: &Utf8Path, doc: &Value) {
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(path, &json::to_canonical_string(doc).unwrap()).unwrap();
}

/// The user's servers: one outside the hall's prefix, one inside it.
fn users_servers() -> Value {
    json!({
        "mine": { "command": "mine-server" },
        "acme-mine": { "type": "remote", "url": "https://mine.example/mcp" },
    })
}

#[test]
fn the_users_servers_survive_writes_server_changes_and_the_provider_leaving() {
    for (provider, file, key) in FORMATS {
        let (_guard, dir) = utf8_temp_dir();
        let path = dir.join(file);
        put(&path, &json!({ key: users_servers() }));
        let kept = |path: &Utf8Path| {
            let doc = read(path);
            for name in ["mine", "acme-mine"] {
                assert_eq!(doc[key][name], users_servers()[name], "{file}: {name}");
            }
        };

        materialise_mcp(&path, provider, &[docs()], &hall()).unwrap();
        kept(&path);
        assert!(read(&path)[key]["acme-docs"].is_object(), "{file}");
        assert_eq!(
            materialise_mcp(&path, provider, &[docs()], &hall()).unwrap(),
            Change::Unchanged,
            "{file}"
        );

        materialise_mcp(&path, provider, &[], &hall()).unwrap();
        kept(&path);
        assert!(read(&path)[key]["acme-docs"].is_null(), "{file}");

        materialise_mcp(&path, provider, &[docs()], &hall()).unwrap();
        assert_eq!(
            remove_mcp(&path, provider, &[docs()], &hall()).unwrap(),
            Change::Removed,
            "{file}"
        );
        kept(&path);
        assert!(read(&path)[key]["acme-docs"].is_null(), "{file}");
    }
}

#[test]
fn removing_from_a_file_with_only_the_users_servers_is_unchanged() {
    for (provider, file, key) in FORMATS {
        let (_guard, dir) = utf8_temp_dir();
        let path = dir.join(file);
        let text = json!({ key: users_servers() }).to_string();
        fs::ensure_dir(path.parent().unwrap()).unwrap();
        fs::write_text(&path, &text).unwrap();

        assert_eq!(
            remove_mcp(&path, provider, &[docs()], &hall()).unwrap(),
            Change::Unchanged,
            "{file}"
        );
        assert_eq!(fs::read_text(&path).unwrap().unwrap(), text, "{file}");
    }
}

/// What versions before the proxy wrote: the declared URL or command, and
/// `ivar graph mcp`, also under a name the hall no longer declares.
#[test]
fn entries_from_before_the_proxy_are_replaced_without_a_conflict() {
    let servers = [
        docs(),
        McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp"),
    ];
    let spellings = [
        json!({
            "acme-docs": { "type": "stdio", "command": "npx" },
            "acme-linear": { "type": "http", "url": "https://mcp.linear.app/mcp" },
            "acme-graph": { "type": "stdio", "command": "ivar", "args": ["graph", "mcp"] },
        }),
        json!({
            "acme-docs": { "type": "local", "command": ["npx"] },
            "acme-linear": { "type": "remote", "url": "https://mcp.linear.app/mcp" },
            "acme-graph": { "type": "local", "command": ["/usr/bin/ivar.exe", "graph", "mcp"] },
        }),
    ];
    for (provider, file, key) in FORMATS {
        for old in &spellings {
            let (_guard, dir) = utf8_temp_dir();
            let path = dir.join(file);
            put(&path, &json!({ key: old }));

            materialise_mcp(&path, provider, &servers, &hall()).unwrap();

            let entries = read(&path)[key].clone();
            let names: Vec<&String> = entries.as_object().unwrap().keys().collect();
            assert_eq!(names, ["acme-docs", "acme-linear"], "{file}");
            assert!(!entries.to_string().contains("npx"), "{file}: {entries}");
        }
    }
}

/// The user's own arguments, environment or token would be lost with the entry.
#[test]
fn an_entry_that_only_shares_the_program_or_the_url_is_the_users() {
    let servers = [
        docs().args(vec!["-y".to_owned(), "docs".to_owned()]),
        McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp"),
    ];
    let url = "https://mcp.linear.app/mcp";
    for (provider, file, key) in FORMATS {
        for (name, theirs) in [
            ("acme-docs", json!({ "command": "npx" })),
            ("acme-docs", json!({ "command": ["npx", "-y", "other"] })),
            (
                "acme-docs",
                json!({ "command": "npx", "args": ["-y", "docs"], "env": { "TOKEN": "t" } }),
            ),
            (
                "acme-docs",
                json!({ "command": ["npx", "-y", "docs"], "environment": { "TOKEN": "t" } }),
            ),
            (
                "acme-linear",
                json!({ "url": url, "headers": { "Authorization": "Bearer t" } }),
            ),
        ] {
            let (_guard, dir) = utf8_temp_dir();
            let path = dir.join(file);
            put(&path, &json!({ key: { name: theirs } }));
            let text = fs::read_text(&path).unwrap();

            let failure: Failure = materialise_mcp(&path, provider, &servers, &hall())
                .unwrap_err()
                .into();

            assert_eq!(failure.code, "harness.mcp_server_conflict", "{theirs}");
            assert_eq!(
                remove_mcp(&path, provider, &servers, &hall()).unwrap(),
                Change::Unchanged,
                "{theirs}"
            );
            assert_eq!(fs::read_text(&path).unwrap(), text, "{theirs}");
        }
    }
}

#[test]
fn an_old_entry_with_the_declared_arguments_and_environment_is_ivars() {
    let mut server = docs().args(vec!["-y".to_owned(), "docs".to_owned()]);
    server.env = Some([("TOKEN".to_owned(), "${DOCS}".to_owned())].into());
    let old = [
        json!({ "command": "npx", "args": ["-y", "docs"], "env": { "TOKEN": "${DOCS}" } }),
        json!({ "command": ["npx", "-y", "docs"], "environment": { "TOKEN": "${DOCS}" } }),
    ];
    for (provider, file, key) in FORMATS {
        for entry in &old {
            let (_guard, dir) = utf8_temp_dir();
            let path = dir.join(file);
            put(&path, &json!({ key: { "acme-docs": entry } }));

            materialise_mcp(&path, provider, std::slice::from_ref(&server), &hall()).unwrap();

            let written = read(&path)[key]["acme-docs"].to_string();
            assert!(written.contains("proxy"), "{file}: {written}");
        }
    }
}

/// A provider the hall does not list is stripped on every sync: a file with
/// nothing of `ivar`'s must not lose its empty key, nor be reformatted.
#[test]
fn removing_from_a_users_file_with_an_empty_servers_key_is_unchanged() {
    for (provider, file, key) in FORMATS {
        for doc in [json!({ key: {}, "model": "x" }), json!({ key: {} })] {
            let (_guard, dir) = utf8_temp_dir();
            let path = dir.join(file);
            let text = doc.to_string();
            fs::ensure_dir(path.parent().unwrap()).unwrap();
            fs::write_text(&path, &text).unwrap();

            assert_eq!(
                remove_mcp(&path, provider, &[], &hall()).unwrap(),
                Change::Unchanged,
                "{file}: {text}"
            );
            assert_eq!(fs::read_text(&path).unwrap().unwrap(), text, "{file}");
        }
    }
}

#[test]
fn a_users_server_under_a_declared_name_is_refused_byte_for_byte() {
    for (provider, file, key) in FORMATS {
        for theirs in [
            json!({ "command": "mine-server" }),
            json!({ "url": "https://mine.example/mcp" }),
            json!({}),
        ] {
            let (_guard, dir) = utf8_temp_dir();
            let path = dir.join(file);
            let text = json!({ key: { "acme-docs": theirs } }).to_string();
            fs::ensure_dir(path.parent().unwrap()).unwrap();
            fs::write_text(&path, &text).unwrap();

            let failure: Failure = materialise_mcp(&path, provider, &[docs()], &hall())
                .unwrap_err()
                .into();

            assert_eq!(failure.code, "harness.mcp_server_conflict", "{file}");
            assert!(failure.what.contains("acme-docs"), "{}", failure.what);
            assert!(failure.what.contains(path.as_str()), "{}", failure.what);
            assert_eq!(failure.fix_actions[0].code, "harness.rename_mcp_server");
            assert_eq!(fs::read_text(&path).unwrap().unwrap(), text, "{file}");
        }
    }
}

#[test]
fn a_servers_key_that_is_not_an_object_is_refused_and_left_alone() {
    for (provider, file, key) in FORMATS {
        let (_guard, dir) = utf8_temp_dir();
        let path = dir.join(file);
        let text = json!({ key: ["mine"] }).to_string();
        fs::ensure_dir(path.parent().unwrap()).unwrap();
        fs::write_text(&path, &text).unwrap();

        for result in [
            materialise_mcp(&path, provider, &[docs()], &hall()),
            remove_mcp(&path, provider, &[docs()], &hall()),
        ] {
            let failure: Failure = result.unwrap_err().into();
            assert_eq!(failure.code, "harness.mcp_not_an_object", "{file}");
        }
        assert_eq!(fs::read_text(&path).unwrap().unwrap(), text, "{file}");
    }
}
