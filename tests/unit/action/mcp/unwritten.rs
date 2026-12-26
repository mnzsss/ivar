//! One provider's config cannot be written: the others still are, and the
//! command says which one was not.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8PathBuf;

use super::add::{AddInput, add};
use super::edit::{EditInput, edit};
use super::remove::{RemoveInput, remove};
use crate::action::Ctx;
use crate::domain::provider::Provider;
use crate::error::Warning;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers};
use crate::test_support::seeded_hall;

/// Someone's own server, under the name the hall's `docs` needs.
const TAKEN: &str = r#"{"mcpServers":{"acme-docs":{"command":"mine-server"}}}"#;

/// A hall on Claude Code, OpenCode and OMP whose `.mcp.json`, the first one
/// written, is [`TAKEN`].
fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let all = vec![Provider::ClaudeCode, Provider::OpenCode, Provider::Omp];
    let manifest = manifest
        .with_providers(Providers::new(all, Provider::ClaudeCode))
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    fs::write_text(&root.join(".mcp.json"), TAKEN).unwrap();
    (guard, root)
}

fn add_docs() -> AddInput {
    AddInput {
        name: "docs".to_owned(),
        url: None,
        command: Some("npx".to_owned()),
        args: Vec::new(),
    }
}

fn edit_docs(command: &str) -> EditInput {
    EditInput {
        name: "docs".to_owned(),
        url: None,
        command: Some(command.to_owned()),
        args: Vec::new(),
    }
}

fn has_docs(root: &Utf8PathBuf, file: &str) -> bool {
    let text = fs::read_text(&root.join(file)).unwrap().unwrap_or_default();
    text.contains("acme-docs")
}

/// The one warning names the file, the server and what to do.
fn assert_claude_code_was_not_written(root: &Utf8PathBuf, providers: &[String], got: &[Warning]) {
    assert_eq!(providers, ["opencode", "omp"]);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].code, "mcp.config_not_written");
    assert_eq!(got[0].subject, "claude-code");
    for part in [".mcp.json", "acme-docs", "Rename or remove"] {
        assert!(got[0].what.contains(part), "{part}: {}", got[0].what);
    }
    assert_eq!(
        fs::read_text(&root.join(".mcp.json")).unwrap().unwrap(),
        TAKEN
    );
}

#[test]
fn add_writes_the_other_providers_and_running_it_again_writes_the_fixed_one() {
    let (_guard, root) = hall();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_docs()).unwrap();

    assert!(report.value.changed);
    assert!(!report.is_clean());
    assert_claude_code_was_not_written(&root, &report.value.providers, &report.warnings);
    assert!(has_docs(&root, "opencode.json") && has_docs(&root, ".omp/mcp.json"));

    // The file is still taken: running it again is not a success either.
    let again = add(&ctx, &add_docs()).unwrap();
    assert!(!again.value.changed);
    assert_claude_code_was_not_written(&root, &again.value.providers, &again.warnings);

    fs::write_text(&root.join(".mcp.json"), "{}").unwrap();
    let fixed = add(&ctx, &add_docs()).unwrap();
    assert!(!fixed.value.changed);
    assert!(fixed.is_clean());
    assert_eq!(fixed.value.providers, ["claude-code", "opencode", "omp"]);
    assert!(has_docs(&root, ".mcp.json"));
}

#[test]
fn edit_writes_the_other_providers_and_running_it_again_writes_the_fixed_one() {
    let (_guard, root) = hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &add_docs()).unwrap();

    let report = edit(&ctx, &edit_docs("uvx")).unwrap();

    assert!(report.value.changed);
    assert_claude_code_was_not_written(&root, &report.value.providers, &report.warnings);

    fs::write_text(&root.join(".mcp.json"), "{}").unwrap();
    let fixed = edit(&ctx, &edit_docs("uvx")).unwrap();
    assert!(!fixed.value.changed);
    assert!(fixed.is_clean());
    assert!(has_docs(&root, ".mcp.json"));
}

#[test]
fn remove_takes_the_server_out_of_the_providers_it_can_write() {
    let (_guard, root) = hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &add_docs()).unwrap();
    // Not JSON: nothing can be taken out of it.
    fs::write_text(&root.join(".mcp.json"), "{").unwrap();
    let input = RemoveInput {
        name: "docs".to_owned(),
    };

    let report = remove(&ctx, &input).unwrap();

    assert_eq!(report.value.providers, ["opencode", "omp"]);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert_eq!(report.warnings[0].code, "mcp.config_not_written");
    assert!(!has_docs(&root, "opencode.json") && !has_docs(&root, ".omp/mcp.json"));
}
