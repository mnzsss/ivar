//! Every hall MCP server runs through `ivar mcp proxy`, so no code asks
//! whether one does.

#![allow(clippy::unwrap_used)]

#[test]
fn no_code_asks_whether_an_mcp_server_runs_through_the_proxy() {
    // Spelled in two halves so this check does not match itself.
    let predicate = concat!("is_", "proxied");
    let output = std::process::Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR")])
        .args(["grep", "-n", predicate, "--", "src", "tests/unit"])
        .output()
        .unwrap();
    let found = String::from_utf8(output.stdout).unwrap();
    assert!(
        found.is_empty(),
        "every MCP server is proxied; remove these branches:\n{found}"
    );
}
